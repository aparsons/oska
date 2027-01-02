// SPDX-License-Identifier: Apache-2.0
//! `std.mldsa` signing and the random capability (#1367): hedged signing,
//! the default, takes `Random`, so `oskac check` and `oskac crypto`
//! list it; deterministic signing takes none. Each of the three parameter
//! sets, on the interpreter and natively.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
mod differential;

use common::portable::Scratch;
use differential::{assert_same, Case};
use std::path::Path;
use std::process::{Command, Output};

const SETS: [&str; 3] = ["44", "65", "87"];

/// A program that signs one message twice with `sign` and prints whether
/// both signatures verify, whether they are equal and whether the first is
/// the one of 32 zero bytes of randomness.
fn program(set: &str, params: &str, sign: &str, args: &str) -> String {
    format!(
        r#"use std.mldsa

fn yes(b: Bool) -> String {{
    if b {{ "true" }} else {{ "false" }}
}}

fn run({params}io: Stdout) -> Result<(), IoError> {{
    let seed: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    let zero: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    match seed {{
        Err(_) => io.println("seed")
        Ok(s) => match zero {{
            Err(_) => io.println("zero")
            Ok(z) => match mldsa.keygen_{set}(s) {{
                Err(_) => io.println("keygen")
                Ok(pair) => {{
                    let message = "message".to_bytes()
                    let context = "context".to_bytes()
                    match mldsa.{sign}_{set}{suffix}(pair.private_key, message, context{args}) {{
                        Err(_) => io.println("sign")
                        Ok(first) => match mldsa.{sign}_{set}{suffix}(pair.private_key, message, context{args}) {{
                            Err(_) => io.println("sign")
                            Ok(second) => match mldsa.sign_{set}_with_randomness(pair.private_key, message, context, z) {{
                                Err(_) => io.println("sign")
                                Ok(plain) => {{
                                    let verified = yes(mldsa.verify_{set}(pair.public_key, message, context, first) && mldsa.verify_{set}(pair.public_key, message, context, second))
                                    let same = yes(first.to_bytes() == second.to_bytes())
                                    let zeroed = yes(first.to_bytes() == plain.to_bytes())
                                    io.println("verified={{verified}} same={{same}} zeroed={{zeroed}}")
                                }}
                            }}
                        }}
                    }}
                }}
            }}
        }}
    }}
}}
"#,
        sign = "sign",
        suffix = sign.strip_prefix("sign").unwrap_or(""),
    )
}

fn hedged(set: &str) -> String {
    let body = program(set, "random: Random, ", "sign", ", random");
    format!("{body}\nfn main(io: Stdout, random: Random) -> Result<(), IoError> {{\n    run(random, io)\n}}\n")
}

fn deterministic(set: &str) -> String {
    let body = program(set, "", "sign_deterministic", "");
    format!("{body}\nfn main(io: Stdout) -> Result<(), IoError> {{\n    run(io)\n}}\n")
}

fn oskac(args: &[&str], file: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .arg(file)
        .output()
        .expect("oskac runs")
}

/// What `oskac <command>` prints for `source`, as a package under the
/// `compat` profile, which allows ML-DSA-44.
fn report(command: &[&str], name: &str, source: &str) -> String {
    let dir = Scratch::new("oska-mldsa-random", name);
    std::fs::create_dir_all(dir.join("src")).expect("a directory");
    let manifest =
        "[package]\nname = \"random_test\"\nversion = \"0.1.0\"\n\n[crypto]\npolicy = \"compat\"\n";
    std::fs::write(dir.join("oska.toml"), manifest).expect("a manifest");
    std::fs::write(dir.join("src/main.osk"), source).expect("a program");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(command)
        .current_dir(&*dir)
        .output()
        .expect("oskac runs");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn hedged_signatures_verify_and_differ_on_both_backends() {
    for set in SETS {
        let outcome = assert_same(&Case::file(&format!("mldsa_hedged_{set}"), &hedged(set)));
        assert_eq!(
            outcome.stdout, "verified=true same=false zeroed=false\n",
            "{set}: {outcome:#?}"
        );
    }
}

#[test]
fn deterministic_signatures_repeat_on_both_backends() {
    for set in SETS {
        let source = deterministic(set);
        let outcome = assert_same(&Case::file(&format!("mldsa_deterministic_{set}"), &source));
        assert_eq!(
            outcome.stdout, "verified=true same=true zeroed=true\n",
            "{set}: {outcome:#?}"
        );
    }
}

#[test]
fn hedged_signing_does_not_check_without_the_random_capability() {
    for set in SETS {
        let source = hedged(set).replace("context, random)", "context)");
        let dir = Scratch::new("oska-mldsa-random", &format!("missing_{set}"));
        let file = dir.join("main.osk");
        std::fs::write(&file, source).expect("a program");
        assert!(!oskac(&["check"], &file).status.success(), "{set}");
    }
}

#[test]
fn the_reports_list_random_for_hedged_signing_only() {
    for set in SETS {
        let authority = report(&["check"], &format!("a_h_{set}"), &hedged(set));
        assert!(authority.contains("Random"), "{set}: {authority}");
        let authority = report(&["check"], &format!("a_d_{set}"), &deterministic(set));
        assert!(!authority.contains("Random"), "{set}: {authority}");

        let random = "{\"name\": \"oska:capability\", \"value\": \"Random\"}";
        let crypto = ["crypto", "--today", "2026-12-28"];
        let listed = report(&crypto, &format!("c_h_{set}"), &hedged(set));
        assert!(listed.contains(random), "{set}: {listed}");
        let listed = report(&crypto, &format!("c_d_{set}"), &deterministic(set));
        assert!(!listed.contains(random), "{set}: {listed}");
    }
}
