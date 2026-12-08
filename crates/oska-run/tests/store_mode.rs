// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s mode (#1102, spec #1072, ADR 0055): every record's header
//! names the store's mode, a new store is Sealed unless the program asks,
//! a mode this version does not know is refused with `S0024`, and
//! `describe` shows the mode. The programs are Oska programs; each also runs
//! natively on Linux and must print the same (`common/mod.rs`). What they
//! print is the golden file `tests/golden/store_mode.txt`.
//!
//! To regenerate it after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_mode` and review the
//! diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::path::Path;

fn program(body: &str) -> String {
    format!(
        r#"use std.ed25519
use std.json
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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("store key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;

const PUT: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("c", Item(name: "c", qty: 3))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;

fn put_in(mode: &str) -> String {
    format!(
        r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("c", Item(name: "c", qty: 3))
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }}"#
    )
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn log(host: &FakeHost) -> Option<String> {
    host.file("data/log").map(str::to_string)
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

fn world_with_mode(to: &str) -> FakeHost {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    stdout(&mut host, PUT);
    let line = log(&host).expect("the log");
    let changed = rewritten(
        line.lines().next().expect("a line"),
        "\"mode\":\"sealed\"",
        to,
    );
    host.with_file("data/log", &format!("{changed}\n"))
}

#[test]
fn a_new_store_is_sealed_and_its_header_names_the_mode() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    assert_eq!(stdout(&mut host, PUT), "done\n");
    let log = log(&host).expect("the log");
    assert!(log.contains("\"mode\":\"sealed\""), "{log}");
    assert!(!log.contains("\"qty\""), "the content is sealed: {log}");
}

#[test]
fn asking_for_plain_makes_a_plain_store() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    assert_eq!(stdout(&mut host, &put_in("Plain")), "done\n");
    assert!(log(&host).expect("the log").contains("\"mode\":\"plain\""));
}

#[test]
fn asking_for_sealed_is_the_default() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    assert_eq!(stdout(&mut host, &put_in("Sealed")), "done\n");
    assert!(log(&host).expect("the log").contains("\"mode\":\"sealed\""));
}

#[test]
fn a_mode_this_version_does_not_know_is_refused_with_a_typed_error() {
    let mut host = world_with_mode("\"mode\":\"glass\"");
    let before = log(&host);
    let out = stdout(&mut host, DESCRIBE);
    assert!(out.contains("\"code\":\"S0024\""), "{out}");
    assert!(out.contains("not one this version knows"), "{out}");
    assert!(out.contains("\"line\":1"), "{out}");
    assert!(stdout(&mut host, PUT).contains("\"code\":\"S0024\""));
    assert_eq!(log(&host), before, "nothing is written");
}

#[test]
fn a_mode_that_is_not_a_name_is_refused() {
    let mut host = world_with_mode("\"mode\":7");
    let out = stdout(&mut host, DESCRIBE);
    assert!(out.contains("\"code\":\"S0024\""), "{out}");
}

#[test]
fn plain_in_the_header_of_a_sealed_record_is_a_corrupt_log() {
    // The seal is hex, not the clear JSON a Plain record has.
    let mut host = world_with_mode("\"mode\":\"plain\"");
    let out = stdout(&mut host, DESCRIBE);
    assert!(out.contains("\"code\":\"S0002\""), "{out}");
}

#[test]
fn authenticated_in_the_header_of_a_sealed_record_is_a_corrupt_log() {
    // The seal is hex, not the clear JSON an Authenticated record has.
    let mut host = world_with_mode("\"mode\":\"authenticated\"");
    let out = stdout(&mut host, DESCRIBE);
    assert!(out.contains("\"code\":\"S0002\""), "{out}");
}

#[test]
fn a_mode_taken_out_of_a_header_makes_the_record_not_open() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    stdout(&mut host, PUT);
    let line = log(&host).expect("the log");
    let old = rewritten(
        line.lines().next().expect("a line"),
        "\"mode\":\"sealed\",",
        "",
    );
    let mut host = host.with_file("data/log", &format!("{old}\n"));
    // The header is the seal's authenticated data, so the record no longer
    // opens: the mode is part of what the seal protects.
    assert!(stdout(&mut host, DESCRIBE).contains("\"code\":\"S0003\""));
}

#[test]
fn describe_prints_as_the_golden_file_says() {
    let mut out = String::new();
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    out.push_str("== empty store\n");
    out.push_str(&stdout(&mut host, DESCRIBE));
    stdout(&mut host, PUT);
    out.push_str("\n== after a write\n");
    out.push_str(&stdout(&mut host, DESCRIBE));
    out.push_str("\n== a plain store written\n");
    out.push_str(&stdout(
        &mut FakeHost::new().with_dir("data").with_dir("cp"),
        &put_in("Plain"),
    ));
    for (name, to) in [
        ("an unknown mode", "\"mode\":\"glass\""),
        ("plain in a header", "\"mode\":\"plain\""),
    ] {
        out.push_str(&format!("\n== {name}\n"));
        out.push_str(&stdout(&mut world_with_mode(to), DESCRIBE));
    }
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_mode.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &out).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        out == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{out}",
        golden.display()
    );
}
