// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s format version (#1077, spec #1044, ADR 0053): a record's
//! header names its format version, open refuses a version it does not know
//! with `S0009`, a store written before the version existed still opens,
//! and `describe` shows the version. The programs are Oska programs; each
//! also runs natively on Linux and must print the same (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};

/// A log written by `std.store` before ADR 0053 (no `format` in the
/// headers): `put a`, `put b`, `delete a`, under the key "store key".
const OLD_LOG: [&str; 3] = [
    r#"68c1e4f98f068b9abb7d8b66d6360bc8a6bd6ef6f55f6e3a826f32df5d6529c9 {"seq":1,"prev":"0000000000000000000000000000000000000000000000000000000000000000","class":"public","trust":"untrusted"} eb44a2de5138a594200213e6363320e33d690589fa2ed539ae3e37026e16b524b3db8d47110652e8cfe84b42011e7310ec40675bd904296b92267490096b552c28994f8655f5560495da010c32d306"#,
    r#"7133330b446b635e6b97ddfdff67793e20f4793fde09335c95a611c8c1f5d38d {"seq":2,"prev":"68c1e4f98f068b9abb7d8b66d6360bc8a6bd6ef6f55f6e3a826f32df5d6529c9","class":"public","trust":"untrusted"} 72ad7880ba12e6f7bf608a5405659fe2829be4f060ff77b67f35c38db021183eeb34307f7b76e76faa0c7f002166d63ee609740e8d578f8e2210179aec5d8eaeaa3d0af0d6436fe695d45b34b1ae10"#,
    r#"542d8c314bc6ad6f183882baaf48040a4d7f8f0de774bc5452e9876d82e8e283 {"seq":3,"prev":"7133330b446b635e6b97ddfdff67793e20f4793fde09335c95a611c8c1f5d38d","class":"public","trust":"untrusted"} 74e7fd93ac0bc753235bb753f81cf6021a432374d6e7c15a9785fa54dda04a8809eed9165124e0600d4f2c7ed6a424d6f428df9a10"#,
];

fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.store

struct Item {{ name: Untrusted<String>, qty: Int }}

fn to_value(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
    ])
}}

fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    Some(Item(name: name, qty: qty))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("store key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

const PUT: &str = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("c", Item(name: "c", qty: 3))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

/// A new store needs the checkpoint capability: wrap `body` in the program
/// that builds it.
fn with_capability(body: &str) -> String {
    program(body).replace(
        "fn main(",
        "fn capability(fs: Fs) -> Option<store.CheckpointCapability> {\n    let signer = ed25519.SigningKey.from_seed(Secret.new(Bytes.from_hex(\"0101010101010101010101010101010101010101010101010101010101010101\").unwrap_or(Bytes.new())))?\n    Some(store.CheckpointCapability.new(fs.read_only().restrict_to(\"/cp\"), fs.write_only().restrict_to(\"/cp\"), signer))\n}\n\nfn main(",
    )
    .replace("use std.json", "use std.ed25519\nuse std.json")
}

const PUT_NEW: &str = r#"    match capability(fs) {
        Some(cp) => {
            let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
                var st = s
                let _ = st.put("c", Item(name: "c", qty: 3))
                "done"
            })
            match r {
                Ok(text) => io.println(text)?
                Err(e) => {
                    let code = e.code()
                    let message = e.message()
                    io.println("{code} {message}")?
                }
            }
        }
        None => io.println("no key")?
    }"#;

fn source_stdout(host: &mut FakeHost, source: &str) -> String {
    let out = run(source, host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout
}

/// The program on the interpreter alone: a native build of each distinct
/// program is slow, so only the first test below also builds natively.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn old_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &format!("{}\n", OLD_LOG.join("\n")))
}

fn lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .expect("the log")
        .lines()
        .map(str::to_string)
        .collect()
}

/// The log's own hash, through the Oska program that computes it.
fn sha256_hex(text: &str) -> String {
    let src = format!(
        "use std.sha2\nfn main(io: Stdout) -> Result<(), IoError> {{\n    \
         io.println(sha2.sha256(\"{}\".to_bytes()).to_hex())?\n    Ok(())\n}}\n",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('{', "\\{")
            .replace('}', "\\}")
    );
    let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout.trim().to_string()
}

/// `line` with `from` in its header replaced by `to`, and hashed again, so
/// only the header's text differs: the seal and the key are not involved.
fn rewritten(line: &str, from: &str, to: &str) -> String {
    let (_, body) = line.split_once(' ').expect("record");
    assert!(body.contains(from), "{body}");
    let body = body.replacen(from, to, 1);
    format!("{} {body}", sha256_hex(&body))
}

#[test]
fn a_new_store_writes_its_format_version_and_describe_shows_it() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    assert_eq!(
        source_stdout(&mut host, &with_capability(PUT_NEW)),
        "done\n"
    );
    assert!(lines(&host)[0].contains("\"format\":2,"));
    assert_eq!(
        stdout_differential(&mut host, DESCRIBE),
        "{\"format\":2,\"sequence\":1,\"records\":1,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":true,\"retention\":\"current\",\"held\":0}\n"
    );
}

#[test]
fn a_store_made_before_the_version_still_opens_and_then_grows_in_version_2() {
    let mut host = old_world();
    assert_eq!(
        stdout(&mut host, DESCRIBE),
        "{\"format\":1,\"sequence\":3,\"records\":1,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"current\",\"held\":0}\n"
    );
    assert_eq!(stdout(&mut host, PUT), "done\n");
    assert_eq!(
        stdout(&mut host, DESCRIBE),
        "{\"format\":2,\"sequence\":4,\"records\":2,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"current\",\"held\":0}\n"
    );
}

#[test]
fn an_unknown_version_is_refused_with_a_typed_error_that_names_it() {
    let host = old_world();
    let changed = rewritten(&lines(&host)[0], "\"class\"", "\"format\":9,\"class\"");
    let mut host = host.with_file("data/log", &format!("{changed}\n"));
    assert_eq!(
        stdout(&mut host, DESCRIBE),
        "S0009 store: corrupt log: line 1: format version 9, this version reads 1 to 6\n"
    );
    // Open for writing is refused the same way, and nothing is written.
    let before = host.file("data/log").map(str::to_string);
    assert_eq!(
        stdout(&mut host, PUT),
        "S0009 store: corrupt log: line 1: format version 9, this version reads 1 to 6\n"
    );
    assert_eq!(host.file("data/log").map(str::to_string), before);
}

#[test]
fn a_version_that_is_not_a_whole_number_is_refused_too() {
    let host = old_world();
    let changed = rewritten(
        &lines(&host)[0],
        "\"class\"",
        "\"format\":\"two\",\"class\"",
    );
    let mut host = host.with_file("data/log", &format!("{changed}\n"));
    assert_eq!(
        stdout(&mut host, DESCRIBE),
        "S0009 store: corrupt log: line 1: format version 0, this version reads 1 to 6\n"
    );
}
