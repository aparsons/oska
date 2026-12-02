// SPDX-License-Identifier: Apache-2.0
//! Classification on both backends and every platform (#777, spec #770,
//! ADRs 0011, 0014 and 0029). A classification is erased after checking,
//! so a program that flows classified text and bytes, prints through the
//! `Public` sinks, lowers with `Declassify` or sends over a `HostConnect`
//! prints the same on the interpreter and natively, byte for byte, and
//! builds for every other target. A program the checker refuses is
//! refused by `oskac build` and `oskac run --interpret` with the same
//! code, and `oskac build` writes no executable: there is no fallback.
//! The refused fixtures are also listed in `scripts/cross-build/refused.txt`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]

mod common;
mod differential;

use common::portable::Scratch;
use differential::{assert_same, Case};
use std::process::Command;

/// A single-file program. A Windows process needs `SYSTEMROOT` to start
/// Winsock, which the harness otherwise clears from the environment.
fn case(name: &str, src: &str) -> Case {
    match std::env::var("SYSTEMROOT") {
        Ok(root) => Case::file(name, src).with_env("SYSTEMROOT", &root),
        Err(_) => Case::file(name, src),
    }
}

/// What a program prints is the same on both backends, and is `expected`.
fn prints(name: &str, src: &str, expected: &str) {
    let outcome = assert_same(&case(name, src));
    assert_eq!(outcome.exit_code, Some(0), "{name}: {outcome:#?}");
    assert_eq!(outcome.stdout, expected, "{name}: {outcome:#?}");
}

#[test]
fn classified_text_flows_and_only_its_unclassified_results_are_printed() {
    prints(
        "classification_flow",
        r#"struct Card {
    holder: Classified<String, Confidential>,
    number: Classified<String, Restricted>
}

fn longest(a: Classified<String, Internal>, b: Classified<String, Internal>) -> Classified<String, Internal> {
    if a.len() >= b.len() { a } else { b }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let plain = "ada"
    let internal: Classified<String, Internal> = "ada@example.com"
    let up: Classified<String, Confidential> = plain
    let joined = "{internal} <{plain}>"
    let slice = joined.slice(0, 3)
    let card = Card(holder: up, number: "4111")
    let names: List<Classified<String, Internal>> = [internal, "grace", plain]
    let pick = longest(internal, "x")
    let bytes: Classified<Bytes, Restricted> = "4111".to_bytes()
    let a = joined.len()
    let b = slice.len()
    let c = card.holder.len()
    let d = card.number.len()
    let e = names.len()
    let f = pick.len()
    let g = bytes.len()
    let h = if internal.contains("@") { 1 } else { 0 }
    io.println("{a} {b} {c} {d}")?
    io.println("{e} {f} {g} {h}")?
    io.println(plain)
}
"#,
        "21 3 3 4\n3 15 4 1\nada\n",
    );
}

#[test]
fn every_public_sink_prints_public_text() {
    prints(
        "classification_sinks",
        r#"fn main(io: Stdout, log: Stderr) -> Result<(), IoError> {
    let name = "ada"
    let shown = dbg(name)
    log.println(shown)?
    let n = "ada@example.com".len()
    io.println("hello {name} {n}")
}
"#,
        "hello ada 15\n",
    );
}

#[test]
fn declassify_lowers_text_and_bytes_the_same_on_both_backends() {
    prints(
        "classification_declassify_lower",
        r#"struct Account {
    email: Classified<String, Confidential>,
    key: Classified<Bytes, Restricted>
}

fn release(declass: Declassify, account: Account) -> String {
    declass.lower(account.email, Public)
}

fn release_key(declass: Declassify, account: Account) -> Bytes {
    declass.lower(account.key, Public)
}

fn step_down(declass: Declassify, text: Classified<String, Restricted>) -> Classified<String, Internal> {
    declass.lower(text, ClassLevel.Internal)
}

fn main(io: Stdout, declass: Declassify) -> Result<(), IoError> {
    let account = Account(email: "ada@example.com", key: "k3y".to_bytes())
    io.println(release(declass, account))?
    io.println(release_key(declass, account).to_hex())?
    let restricted: Classified<String, Restricted> = "4111"
    let internal = step_down(declass, restricted)
    let n = internal.len()
    io.println("{n}")?
    let lowered: List<String> = declass.lower(["a", "b"], Public)
    let m = lowered.len()
    io.println("{m}")
}
"#,
        "ada@example.com\n6b3379\n4\n2\n",
    );
}

#[test]
fn a_lowered_value_is_sent_over_a_connection() {
    prints(
        "classification_connect",
        r#"fn main(io: Stdout, net: Net, declass: Declassify) -> Result<(), IoError> {
    let listener = net.listen_only().restrict_to_loopback(0)
    let host = net.restrict_to("127.0.0.1", listener.port()).restrict_classification(Public)
    let client = host.connect()?
    let server = listener.accept()?
    let email: Classified<String, Confidential> = "ada@example.com"
    let size = email.len()
    let digest = "{size}"
    client.send(digest)?
    io.println(server.receive()?)?
    client.send(declass.lower(email, Public))?
    io.println(server.receive()?)?
    client.send_bytes("raw".to_bytes())?
    io.println(server.receive_bytes()?.assume_trusted().to_hex())
}
"#,
        "15\nada@example.com\n726177\n",
    );
}

/// `oskac build` and `oskac run --interpret` both refuse `src` with
/// `code`, and the build leaves no executable behind.
fn refused_by_both(name: &str, src: &str, code: &str) {
    let dir = Scratch::new("classification_parity", name);
    std::fs::write(dir.join("main.osk"), src).expect("program");
    let exe = dir.join(format!("out{}", differential::host_target().suffix()));
    let oskac = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .current_dir(&dir)
            .output()
            .expect("oskac should run")
    };
    let built = oskac(&["build", "main.osk", "-o", exe.to_str().expect("UTF-8 path")]);
    let run = oskac(&["run", "--interpret", "main.osk"]);
    for (how, output) in [("build", &built), ("run --interpret", &run)] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}: {how} should fail");
        assert!(
            stderr.contains(code),
            "{name}: {how} refuses with {code}: {stderr}"
        );
    }
    assert!(
        !exe.exists(),
        "{name}: a refused build writes no executable"
    );
}

#[test]
fn a_program_the_checker_refuses_is_refused_by_the_build_too() {
    let sinks = |body: &str| {
        format!(
            "fn main(io: Stdout, log: Stderr) -> Result<(), IoError> {{\n    \
             let email: Classified<String, Internal> = \"ada@example.com\"\n{body}\n    Ok(())\n}}\n"
        )
    };
    refused_by_both("print", &sinks("    io.println(email)?"), "E0323");
    refused_by_both("log", &sinks("    log.println(\"hi {email}\")?"), "E0323");
    refused_by_both("dbg", &sinks("    let shown = dbg(email)"), "E0323");
    refused_by_both(
        "flow",
        "fn show(s: String) -> Int {\n    s.len()\n}\n\
         fn main(io: Stdout) -> Result<(), IoError> {\n    \
         let email: Classified<String, Internal> = \"ada\"\n    let n = show(email)\n    io.println(\"{n}\")\n}\n",
        "E0321",
    );
    refused_by_both(
        "no_capability",
        "fn leak(email: Classified<String, Internal>) -> String {\n    declass.lower(email, Public)\n}\n\
         fn main(io: Stdout) -> Result<(), IoError> {\n    \
         let email: Classified<String, Internal> = \"ada\"\n    io.println(leak(email))\n}\n",
        "E0221",
    );
    refused_by_both(
        "level_not_written",
        "fn main(io: Stdout, declass: Declassify, level: ClassLevel) -> Result<(), IoError> {\n    \
         let email: Classified<String, Internal> = \"ada\"\n    io.println(declass.lower(email, level))\n}\n",
        "E0325",
    );
    refused_by_both(
        "lower_an_int",
        "fn main(io: Stdout, declass: Declassify) -> Result<(), IoError> {\n    \
         let n = declass.lower(1, Public)\n    io.println(\"{n}\")\n}\n",
        "E0326",
    );
    let connect = |body: &str| {
        format!(
            "fn main(io: Stdout, net: Net) -> Result<(), IoError> {{\n    \
             let email: Classified<String, Internal> = \"ada@example.com\"\n    \
             match net.restrict_to(\"host.example\", 443).connect() {{\n        \
             Ok(c) => {{\n{body}\n        }}\n        Err(e) => io.println(e.message)\n    }}\n}}\n"
        )
    };
    refused_by_both("send", &connect("            c.send(email)"), "E0328");
    refused_by_both(
        "datagram",
        "fn main(io: Stdout, net: Net) -> Result<(), IoError> {\n    \
         let message: Classified<Bytes, Internal> = \"q\".to_bytes()\n    \
         let _ = net.restrict_to(\"127.0.0.1\", 53).exchange_datagram(message)\n    \
         io.println(\"no\")\n}\n",
        "E0328",
    );
    refused_by_both(
        "raise_ceiling",
        "fn main(io: Stdout, net: Net) -> Result<(), IoError> {\n    \
         let up = net.restrict_to(\"host.example\", 443).restrict_classification(Restricted)\n    \
         io.println(\"no\")\n}\n",
        "E0329",
    );
}
