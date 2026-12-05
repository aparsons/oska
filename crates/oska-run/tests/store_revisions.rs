// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s revisions (spec #1073, ticket #1111, ADR 0056). A key's
//! revision is the sequence number of the write that last changed it;
//! `put_if` and `delete_if` name the revision they expect and fail with
//! `Conflict` (`S0009`) when the key has moved on. `get_rev` is `0` for a key
//! with no record, never written or deleted. A revision survives a snapshot
//! and a reopen, with no change to the files' format. Each program runs on
//! the interpreter and natively (`common/mod.rs`) and must print the same.
//! The printed error is the golden file `tests/golden/store_revisions.txt`;
//! regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_revisions`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::FakeHost;
use std::path::Path;

/// The record type, its codec, and `main` with `io`, `read` and `dir` on
/// `/data`; `body` runs inside it, and `open` runs `steps` in a writer and
/// prints what the steps return.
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

fn item(qty: Int) -> Item {{
    Item(name: "item", qty: qty)
}}

fn outcome(result: Result<(), store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(()) => "ok"
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{code}} {{message}}"
        }}
    }}
}}

fn show(name: String, n: Int) -> Untrusted<String> {{
    "{{name}} {{n}}"
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("revision key".to_bytes())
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
        r#"    let r = store.open(read, dir, key, codec, |s: store.Store<Item>| {{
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

/// Run `steps` in a reader on `/data`.
fn reader(steps: &str) -> String {
    format!(
        r#"    match store.read(read, key, codec) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
{steps}
            io.println("\n".join(lines))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn run_on(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data")
}

/// Writes a (seq 1), b (seq 2), a again (seq 3), deletes b (seq 4), and
/// writes c (seq 5).
const HISTORY: &str = r#"        let _ = st.put("a", item(1))
        let _ = st.put("b", item(2))
        let _ = st.put("a", item(3))
        let _ = st.delete("b")
        let _ = st.put("c", item(4))"#;

const REVS: &str = r#"        lines.push(show("a", st.get_rev("a")))
        lines.push(show("b", st.get_rev("b")))
        lines.push(show("c", st.get_rev("c")))
        lines.push(show("z", st.get_rev("z")))"#;

#[test]
fn a_revision_is_the_sequence_number_of_the_write_that_last_changed_the_key() {
    let mut host = world();
    let steps = format!("{HISTORY}\n{REVS}");
    // `b` was deleted and `z` never written: both are 0.
    assert_eq!(run_on(&mut host, &writer(&steps)), "a 3\nb 0\nc 5\nz 0\n");
}

#[test]
fn get_rev_of_a_missing_and_of_a_deleted_key_is_zero_and_a_new_write_is_a_new_revision() {
    let mut host = world();
    let steps = r#"        lines.push(show("missing", st.get_rev("k")))
        let _ = st.put("k", item(1))
        lines.push(show("written", st.get_rev("k")))
        let _ = st.delete("k")
        lines.push(show("deleted", st.get_rev("k")))
        let _ = st.put("k", item(2))
        lines.push(show("again", st.get_rev("k")))
        let _ = st.delete("never")
        lines.push(show("deleted never", st.get_rev("never")))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "missing 0\nwritten 1\ndeleted 0\nagain 3\ndeleted never 0\n"
    );
}

#[test]
fn a_stale_put_if_and_delete_if_are_a_conflict_that_writes_nothing() {
    let mut host = world();
    // The attack: a caller read `a` at revision 1, someone else wrote it,
    // and the caller's write must not overwrite the newer one.
    let steps = r#"        let _ = st.put("a", item(1))
        let seen = st.get_rev("a")
        let _ = st.put("a", item(2))
        lines.push(outcome(st.put_if("a", item(99), seen)))
        lines.push(outcome(st.delete_if("a", seen)))
        match st.get("a") {
            Some(i) => lines.push(show("a is {i.qty} at", st.get_rev("a")))
            None => lines.push("a is gone")
        }
        lines.push(show("sequence", st.describe().sequence))
        lines.push(outcome(st.put_if("a", item(3), 2)))
        lines.push(show("a is at", st.get_rev("a")))
        lines.push(outcome(st.delete_if("a", 3)))
        lines.push(show("a is at", st.get_rev("a")))"#;
    let out = run_on(&mut host, &writer(steps));
    assert_eq!(
        out,
        "\
S0009 store: conflict: expected revision 1, the key is at revision 2
S0009 store: conflict: expected revision 1, the key is at revision 2
a is 2 at 2
sequence 2
ok
a is at 3
ok
a is at 0
"
    );
}

#[test]
fn a_conditional_write_with_revision_zero_creates_and_never_replaces() {
    let mut host = world();
    let steps = r#"        lines.push(outcome(st.put_if("k", item(1), 0)))
        lines.push(outcome(st.put_if("k", item(2), 0)))
        lines.push(outcome(st.delete_if("k", 1)))
        lines.push(outcome(st.put_if("k", item(3), 0)))
        lines.push(show("k is at", st.get_rev("k")))
        lines.push(outcome(st.put_if("other", item(1), 5)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
ok
S0009 store: conflict: expected revision 0, the key is at revision 1
ok
ok
k is at 3
S0009 store: conflict: expected revision 5, the key is at revision 0
"
    );
}

#[test]
fn a_revision_survives_a_reopen_of_the_log() {
    let mut host = world();
    run_on(&mut host, &writer(HISTORY));
    let expected = "a 3\nb 0\nc 5\nz 0\n";
    assert_eq!(run_on(&mut host, &reader(REVS)), expected);
    // A writer that opens it again sees the same, and a stale write still
    // conflicts with the revision from before the reopen.
    let steps = format!(
        "{}\n{}",
        REVS,
        r#"        lines.push(outcome(st.put_if("a", item(9), 1)))
        lines.push(outcome(st.put_if("a", item(9), 3)))
        lines.push(show("a is at", st.get_rev("a")))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "a 3\nb 0\nc 5\nz 0\nS0009 store: conflict: expected revision 1, the key is at revision 3\nok\na is at 6\n"
    );
}

#[test]
fn a_revision_survives_a_snapshot_and_a_reopen_through_it() {
    let mut host = world();
    let steps =
        format!("{HISTORY}\n        let _ = st.snapshot()\n        lines.push(\"snapshotted\")");
    run_on(&mut host, &writer(&steps));
    assert!(
        host.file("data/snapshot").is_some(),
        "a snapshot was written"
    );
    // The snapshot ends at record 5, but `a` is still at the revision of
    // its own last write.
    let expected = "a 3\nb 0\nc 5\nz 0\n";
    assert_eq!(run_on(&mut host, &reader(REVS)), expected);
    // Records written after the snapshot take their own sequence numbers,
    // and a second snapshot keeps the revisions of both kinds.
    let more = format!(
        "{}\n{}",
        r#"        let _ = st.put("c", item(5))
        let _ = st.put("d", item(6))
        let _ = st.snapshot()"#,
        REVS
    );
    run_on(&mut host, &writer(&more));
    let after = reader(
        r#"            lines.push(show("a", st.get_rev("a")))
            lines.push(show("c", st.get_rev("c")))
            lines.push(show("d", st.get_rev("d")))
            lines.push(st.opened())"#,
    );
    assert_eq!(run_on(&mut host, &after), "a 3\nc 6\nd 7\nsnapshot\n");
}

#[test]
fn the_conflict_error_prints_as_the_golden_file_says() {
    let mut out = String::new();
    let mut host = world();
    let printed = run_on(
        &mut host,
        r#"    let errors = [
        store.StoreError.Conflict(3, 7),
        store.StoreError.Conflict(1, 0),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#,
    );
    out.push_str("== every conflict\n");
    out.push_str(&printed);
    let mut host = world();
    let stale = run_on(
        &mut host,
        &writer(
            r#"        let _ = st.put("a", item(1))
        let _ = st.put("a", item(2))
        match st.put_if("a", item(3), 1) {
            Ok(()) => lines.push("written")
            Err(e) => lines.push(json.encode(e.to_json()))
        }
        match st.delete_if("a", 1) {
            Ok(()) => lines.push("deleted")
            Err(e) => lines.push(json.encode(e.to_json()))
        }"#,
        ),
    );
    out.push_str("== a stale put_if and delete_if\n");
    out.push_str(&stale);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_revisions.txt");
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
