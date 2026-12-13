// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s write receipts (spec #1074, ticket #1128). `put`, `delete`,
//! `batch` and the calls built on them return a `Receipt`: the sequence
//! number of the record the write appended and the hash of its line, the
//! head of the log right after the write. A failed write returns a typed
//! error and no receipt, and writes nothing.
//!
//! The receipt is checked against the log by a program that recomputes the
//! head: it reads the log's line at the receipt's sequence number, hashes
//! everything after the line's leading hash with `std.sha2`, and compares.
//! Each program runs on the interpreter and natively (`common/mod.rs`) and
//! must print the same (ADR 0014). The printed receipts are the golden file
//! `tests/golden/store_receipts.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_receipts`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, without_checkpoint};
use oska_run::FakeHost;
use std::path::Path;

/// The record type, its codec, the helpers that print a receipt and check it
/// against the log, and `main`; `body` runs inside it.
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
use std.sha2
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

fn item(qty: Int) -> Item {{
    Item(name: "item", qty: qty)
}}

/// The receipt as the golden file shows it.
fn shown(r: store.Receipt) -> Untrusted<String> {{
    let seq = r.seq
    let head = r.head
    "seq={{seq}} head={{head}}"
}}

/// Recompute the head from the log: the line at the receipt's sequence
/// number must start with the receipt's head, and that head must be the
/// SHA-256 of the rest of the line.
fn matches_log(read: DirRead, r: store.Receipt) -> Untrusted<String> {{
    let text = match read.read_to_string(Path.new("log")) {{
        Ok(t) => t
        Err(_) => {{
            return "no log"
        }}
    }}
    let lines = text.split("\n")
    if r.seq < 1 || r.seq > lines.len() {{
        return "no line"
    }}
    match lines.at(r.seq - 1).split_once(" ") {{
        Some(p) => {{
            let again = sha2.sha256(p.at(1).to_bytes()).to_hex()
            if again == r.head && p.at(0) == r.head {{
                "matches the log"
            }} else {{
                "differs from the log"
            }}
        }}
        None => "bad line"
    }}
}}

/// Print `what`, the receipt and whether it matches the log; or the error.
fn report(read: DirRead, what: String, result: Result<store.Receipt, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(r) => {{
            let shown = shown(r)
            let check = matches_log(read, r)
            "{{what}}: {{shown}} {{check}}"
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{what}}: {{code}} {{message}}"
        }}
    }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("receipt key".to_bytes())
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

/// Run `steps` in a writer on `/data`; each `lines.push(...)` is printed.
fn writer(steps: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        var lines: List<Untrusted<String>> = []
{steps}
        "\n".join(lines)
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn run_program(host: &mut FakeHost, body: &str, protected: bool) -> String {
    let source = program(body);
    let source = if protected {
        source
    } else {
        without_checkpoint(&source)
    };
    let out = run_differential(host, &source, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// An empty store with no checkpoint (see `without_checkpoint`).
fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", "")
}

fn run_on(host: &mut FakeHost, steps: &str) -> String {
    run_program(host, &writer(steps), false)
}

/// Every write call, in order: a put, a replacing put, a delete, a batch of
/// two puts and a delete, a conditional put, a conditional delete.
const WRITES: &str = r#"        lines.push(report(read, "put a", st.put("a", item(1))))
        lines.push(report(read, "put a again", st.put("a", item(2))))
        lines.push(report(read, "delete a", st.delete("a")))
        lines.push(report(read, "batch", st.batch([
            store.Write.put("b", item(3)),
            store.Write.put("c", item(4)),
            store.Write.delete("b"),
        ])))
        lines.push(report(read, "put_if c", st.put_if("c", item(5), 4)))
        lines.push(report(read, "delete_if c", st.delete_if("c", 5)))
        lines.push(report(read, "put_if new", st.put_if("d", item(6), 0)))"#;

#[test]
fn every_receipt_matches_the_log_when_the_head_is_recomputed() {
    let mut host = world();
    let out = run_on(&mut host, WRITES);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 7, "{out}");
    for (i, line) in lines.iter().enumerate() {
        // The i-th write appended record i + 1 (the batch is one record).
        assert!(
            line.contains(&format!("seq={} head=", i + 1)),
            "write {i}: {line}"
        );
        assert!(line.ends_with(" matches the log"), "write {i}: {line}");
    }
    assert_eq!(
        host.file("data/log").expect("the log").lines().count(),
        7,
        "one record for each write"
    );
}

#[test]
fn a_later_write_has_a_new_head_and_the_next_sequence_number() {
    let mut host = world();
    // A second write moves the head on and takes the next sequence number.
    let out = run_on(
        &mut host,
        r#"        let first = st.put("a", item(1))
        let second = st.put("a", item(2))
        match first {
            Ok(f) => match second {
                Ok(s) => {
                    lines.push(shown(f))
                    lines.push(shown(s))
                    lines.push(if f.head == s.head { "same head" } else { "new head" })
                    lines.push(if s.seq == f.seq + 1 { "next seq" } else { "wrong seq" })
                }
                Err(e) => lines.push(e.message())
            }
            Err(e) => lines.push(e.message())
        }"#,
    );
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(&rows[2..], ["new head", "next seq"], "{out}");
}

#[test]
fn a_failed_write_returns_a_typed_error_and_no_receipt() {
    let mut host = world();
    // The attack: a stale conditional write must not look like a write that
    // happened. The error is `Conflict` (`S0012`), the log keeps its length,
    // and the next write's receipt takes the next sequence number.
    let out = run_on(
        &mut host,
        r#"        lines.push(report(read, "put a", st.put("a", item(1))))
        lines.push(report(read, "put a", st.put("a", item(2))))
        lines.push(report(read, "stale put_if", st.put_if("a", item(9), 1)))
        lines.push(report(read, "stale delete_if", st.delete_if("a", 1)))
        lines.push(report(read, "put a", st.put("a", item(3))))"#,
    );
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 5, "{out}");
    assert_eq!(
        rows[2],
        "stale put_if: S0012 store: conflict: expected revision 1, the key is at revision 2"
    );
    assert_eq!(
        rows[3],
        "stale delete_if: S0012 store: conflict: expected revision 1, the key is at revision 2"
    );
    assert!(rows[4].contains("seq=3 head="), "{out}");
    assert_eq!(
        host.file("data/log").expect("the log").lines().count(),
        3,
        "a failed write appends nothing"
    );
}

#[test]
fn a_batch_that_is_refused_returns_a_typed_error_and_no_receipt() {
    let mut host = world();
    // More than 10,000 writes is `Batch` (`S0011`): nothing is written.
    let out = run_on(
        &mut host,
        r#"        var writes: List<store.Write<Item>> = []
        var i = 0
        while i < 10001 {
            writes.push(store.Write.put("k", item(i)))
            i = i + 1
        }
        lines.push(report(read, "too many", st.batch(writes)))
        lines.push(report(read, "put a", st.put("a", item(1))))"#,
    );
    let rows: Vec<&str> = out.lines().collect();
    assert!(rows[0].starts_with("too many: S0011 "), "{out}");
    assert!(rows[1].contains("seq=1 head="), "{out}");
    assert_eq!(host.file("data/log").expect("the log").lines().count(), 1);
}

#[test]
fn writes_that_write_nothing_return_the_current_head() {
    let mut host = world();
    let out = run_on(
        &mut host,
        r#"        lines.push(report(read, "put a", st.put("a", item(1))))
        lines.push(report(read, "empty batch", st.batch([])))
        lines.push(report(read, "delete_if none", st.delete_if("missing", 0)))"#,
    );
    let rows: Vec<&str> = out.lines().collect();
    let head = |row: &str| row.split_once("head=").expect("a head").1.to_string();
    assert_eq!(head(rows[0]), head(rows[1]), "{out}");
    assert_eq!(head(rows[0]), head(rows[2]), "{out}");
    assert!(rows[1].contains("seq=1 "), "{out}");
    assert_eq!(host.file("data/log").expect("the log").lines().count(), 1);
}

#[test]
fn a_receipt_of_a_store_under_a_checkpoint_matches_the_log() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    let out = run_program(
        &mut host,
        &writer(r#"        lines.push(report(read, "put a", st.put("a", item(1))))"#),
        true,
    );
    assert!(out.starts_with("put a: seq=1 head="), "{out}");
    assert!(out.ends_with(" matches the log\n"), "{out}");
}

#[test]
fn the_receipt_prints_as_the_golden_file_says() {
    let mut host = world();
    let out = run_on(&mut host, WRITES);
    let mut text = String::from("== every write\n");
    text.push_str(&out);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_receipts.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &text).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        text == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{text}",
        golden.display()
    );
}
