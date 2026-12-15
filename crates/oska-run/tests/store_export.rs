// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s canonical export (spec #1074, ticket #1137): a store or one
//! scope of it as canonical JSON in the style of RFC 8785, stamped with the
//! SHA-256 of its content. Two exports of one state are byte-equal, a scope
//! export holds only that scope's records with their labels, and the stamp
//! matches a hash of the content. Each program runs on the interpreter and
//! natively (`common/mod.rs`) and must print the same. The export of a store
//! of three records is the golden file `tests/golden/store_export.txt`;
//! regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_export`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::FakeHost;
use std::path::Path;

/// The record type, two codecs (the validated one writes trusted records),
/// and `main` with `io`, `read` and `dir` on `/data`; `body` runs inside it.
/// The codec writes `qty` before `name`, so only the export puts them in the
/// order of their keys.
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.sha2
use std.store

struct Item {{ name: Untrusted<String>, qty: Int }}

fn to_value(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
        json.Member(key: "name", value: json.Value.Text(item.name)),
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
    let key = Secret.new("export key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    let trusted = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_file("data/log", "")
}

fn run(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Three records: `a/1` and `a/2` written untrusted, `b/1` trusted, in the
/// order the arguments say (the sequence numbers differ, the state does not).
fn writing(order: &[&str]) -> String {
    let steps: String = order
        .iter()
        .map(|k| {
            let (codec, name, qty) = match *k {
                "a/1" => ("codec", "one", 1),
                "a/2" => ("codec", "two \"q\"", 2),
                _ => ("trusted", "three", 3),
            };
            format!(
                "    let _ = store.open_unprotected(read, dir, key, {codec}, |s: store.Store<Item>| {{\n        var st = s\n        let _ = st.put(\"{k}\", Item(name: \"{}\", qty: {qty}))\n        0\n    }})\n",
                name.replace('"', "\\\"")
            )
        })
        .collect();
    steps
}

const EXPORT_ALL: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            match rd.export(codec) {
                Ok(e) => {
                    io.println(e.content)?
                    io.println(e.hash)?
                    io.println("{e.records}")?
                }
                Err(e) => io.println(e.message())?
            }
        }
        Err(e) => io.println(e.message())?
    }"#;

#[test]
fn two_exports_of_one_state_are_byte_equal() {
    // Written in two orders, so the sequence numbers differ; the export
    // holds the state, not the log.
    let mut one = world();
    let first = run(
        &mut one,
        &format!("{}{EXPORT_ALL}", writing(&["a/1", "a/2", "b/1"])),
    );
    let mut other = world();
    let second = run(
        &mut other,
        &format!("{}{EXPORT_ALL}", writing(&["b/1", "a/2", "a/1"])),
    );
    assert_eq!(first, second);
    // And twice from one store, a store and its reader.
    let mut host = world();
    let body = format!(
        "{}{}",
        writing(&["a/1", "a/2", "b/1"]),
        r#"    let both = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        let x = s.export()
        let y = s.read_only().export(codec)
        match x {
            Ok(a) => {
                match y {
                    Ok(b) => a.content == b.content && a.hash == b.hash
                    Err(_) => false
                }
            }
            Err(_) => false
        }
    })
    match both {
        Ok(same) => {
            if same {
                io.println("true")?
            } else {
                io.println("false")?
            }
        }
        Err(e) => io.println(e.message())?
    }"#
    );
    assert_eq!(run(&mut host, &body), "true\n");
}

#[test]
fn a_scope_export_holds_only_that_scopes_records_with_their_labels() {
    let mut host = world();
    let body = format!(
        "{}{}",
        writing(&["a/1", "a/2", "b/1"]),
        r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            match rd.export_scope(codec, "a/") {
                Ok(e) => {
                    io.println(e.content)?
                    io.println("{e.records}")?
                }
                Err(e) => io.println(e.message())?
            }
            match rd.export_scope(codec, "b/") {
                Ok(e) => {
                    io.println(e.content)?
                    io.println("{e.records}")?
                }
                Err(e) => io.println(e.message())?
            }
            match rd.export_scope(codec, "c/") {
                Ok(e) => {
                    io.println(e.content)?
                    io.println("{e.records}")?
                }
                Err(e) => io.println(e.message())?
            }
        }
        Err(e) => io.println(e.message())?
    }"#
    );
    assert_eq!(
        run(&mut host, &body),
        concat!(
            r#"{"format":"oska.store.export.v1","records":[{"key":"a/1","label":{"classification":"public","trust":"untrusted"},"value":{"name":"one","qty":1}},{"key":"a/2","label":{"classification":"public","trust":"untrusted"},"value":{"name":"two \"q\"","qty":2}}],"scope":"a/"}"#,
            "\n2\n",
            r#"{"format":"oska.store.export.v1","records":[{"key":"b/1","label":{"classification":"public","trust":"trusted"},"value":{"name":"three","qty":3}}],"scope":"b/"}"#,
            "\n1\n",
            r#"{"format":"oska.store.export.v1","records":[],"scope":"c/"}"#,
            "\n0\n",
        )
    );
}

#[test]
fn the_stamp_is_the_sha256_of_the_content() {
    let mut host = world();
    let body = format!(
        "{}{}",
        writing(&["a/1", "b/1"]),
        r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            match rd.export(codec) {
                Ok(e) => {
                    let again = sha2.sha256(e.content.to_bytes()).to_hex()
                    if again == e.hash {
                        io.println("true")?
                    } else {
                        io.println("false")?
                    }
                    io.println(e.hash)?
                }
                Err(e) => io.println(e.message())?
            }
        }
        Err(e) => io.println(e.message())?
    }"#
    );
    let out = run(&mut host, &body);
    let (same, hash) = out.split_once('\n').expect("two lines");
    assert_eq!(same, "true");
    assert_eq!(hash.trim().len(), 64, "{hash}");
    // A change of the state changes the stamp.
    let mut changed = world();
    let body = format!(
        "{}{}",
        writing(&["a/1", "b/1", "a/2"]),
        r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            match rd.export(codec) {
                Ok(e) => io.println(e.hash)?
                Err(e) => io.println(e.message())?
            }
        }
        Err(e) => io.println(e.message())?
    }"#
    );
    assert_ne!(run(&mut changed, &body).trim(), hash.trim());
}

#[test]
fn the_export_of_a_store_prints_as_the_golden_file_says() {
    let mut host = world();
    let out = run(
        &mut host,
        &format!("{}{EXPORT_ALL}", writing(&["a/1", "a/2", "b/1"])),
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_export.txt");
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
