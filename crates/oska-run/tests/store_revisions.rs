// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s revisions (spec #1073, ticket #1111, ADR 0056). A key's
//! revision is the sequence number of the write that last changed it;
//! `put_if` and `delete_if` name the revision they expect and fail with
//! `Conflict` (`S0011`) when the key has moved on. `get_rev` is `0` for a key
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

use common::{run_differential, without_checkpoint};
use oska_run::FakeHost;
use std::path::Path;

/// The record type, its codec, and `main` with `io`, `read` and `dir` on
/// `/data`; `body` runs inside it, and `open` runs `steps` in a writer and
/// prints what the steps return.
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("revision key".to_bytes())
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

/// Run `steps` in a reader on `/data`.
fn reader(steps: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
{steps}
            io.println("\n".join(lines))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Runs `body` on a store with no checkpoint (see `without_checkpoint`).
fn run_on(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false)
}

/// Runs `body` as written, on a store under a checkpoint.
fn run_protected(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true)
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

/// An empty store with no checkpoint. Every open and every commit of a
/// protected store signs, which the interpreter does in some 0.3 s each, and
/// what most of these tests check does not depend on the checkpoint; an
/// empty log is what `open_unprotected` takes for an existing store. The
/// `protected_*` tests run the same on a store under a checkpoint.
fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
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
S0011 store: conflict: expected revision 1, the key is at revision 2
S0011 store: conflict: expected revision 1, the key is at revision 2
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
S0011 store: conflict: expected revision 0, the key is at revision 1
ok
ok
k is at 3
S0011 store: conflict: expected revision 5, the key is at revision 0
"
    );
}

#[test]
fn a_revision_survives_a_reopen_of_the_log() {
    let mut host = world();
    run_on(&mut host, &writer(HISTORY));
    let expected = "a 3\nb 0\nc 5\nz 0\n";
    assert_eq!(run_on(&mut host, &reader(REVS)), expected);
    reopen_with_stale_write(&mut host, run_on);
}

/// The same, on a store under a checkpoint: the revisions are in the signed
/// chain too.
#[test]
fn a_revision_survives_a_reopen_of_a_protected_log() {
    let mut host = protected_world();
    run_protected(&mut host, &writer(HISTORY));
    let expected = "a 3\nb 0\nc 5\nz 0\n";
    assert_eq!(run_protected(&mut host, &reader(REVS)), expected);
    reopen_with_stale_write(&mut host, run_protected);
}

fn reopen_with_stale_write(host: &mut FakeHost, run: fn(&mut FakeHost, &str) -> String) {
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
        run(host, &writer(&steps)),
        "a 3\nb 0\nc 5\nz 0\nS0011 store: conflict: expected revision 1, the key is at revision 3\nok\na is at 6\n"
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
fn delete_if_zero_on_a_missing_key_writes_nothing_and_takes_no_sequence_number() {
    let mut host = world();
    let steps = r#"        let _ = st.put("a", item(1))
        lines.push(outcome(st.delete_if("nothing", 0)))
        lines.push(show("sequence", st.describe().sequence))
        lines.push(outcome(st.delete_if("nothing", 4)))
        lines.push(show("sequence", st.describe().sequence))
        let _ = st.delete("a")
        lines.push(outcome(st.delete_if("a", 0)))
        lines.push(show("sequence", st.describe().sequence))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
ok
sequence 1
S0011 store: conflict: expected revision 4, the key is at revision 0
sequence 1
ok
sequence 2
"
    );
    assert_eq!(host.file("data/log").expect("the log").lines().count(), 2);
}

/// A program that writes the snapshot of `HISTORY`'s live records (`a` at
/// quantity 3, `c` at 4) as of record 5 whose line hashes to `prev`, the way
/// `std.store` does but with no `rev` in the records, as a store made before
/// revisions did.
fn forged_snapshot(prev: &str) -> String {
    format!(
        r#"    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), key)
    let records = json.Value.List([
        json.Value.Object([
            json.Member(key: "key", value: json.Value.Text("a")),
            json.Member(key: "class", value: json.Value.Text("public")),
            json.Member(key: "trust", value: json.Value.Text("untrusted")),
            json.Member(key: "value", value: to_value(item(3))),
        ]),
        json.Value.Object([
            json.Member(key: "key", value: json.Value.Text("c")),
            json.Member(key: "class", value: json.Value.Text("public")),
            json.Member(key: "trust", value: json.Value.Text("untrusted")),
            json.Member(key: "value", value: to_value(item(4))),
        ]),
    ])
    let text = json.encode(json.Value.Object([json.Member(key: "records", value: records)]))
    let header = json.encode(json.Value.Object([
        json.Member(key: "seq", value: json.Value.Number(json.Number.from_int(5))),
        json.Member(key: "prev", value: json.Value.Text("{prev}")),
        json.Member(key: "kind", value: json.Value.Text("snapshot")),
    ]))
    let enc = hkdf.expand(prk, "snapshot key 5".to_bytes(), 32)
    let nonce_key = hkdf.expand(prk, "snapshot nonce 5".to_bytes(), 32)
    let k = match enc {{
        Some(k) => k
        None => {{
            return Ok(())
        }}
    }}
    let n = match nonce_key {{
        Some(n) => n
        None => {{
            return Ok(())
        }}
    }}
    let plain = Secret.new(copied(text.to_bytes()))
    var material = n
    material.append(plain)
    let nonce = material_nonce(material)
    match chacha20poly1305.seal(k, nonce, copied(header.to_bytes()), plain) {{
        Some(sealed) => {{
            let nonce_hex = nonce.to_hex()
            let sealed_hex = sealed.expose().to_hex()
            let body = "{{header}} {{nonce_hex}}{{sealed_hex}}"
            let id = sha2.sha256(body.to_bytes()).to_hex()
            let _ = dir.write(Path.new("snapshot"), "{{id}} {{body}}\n")
        }}
        None => io.println("no seal")?
    }}"#
    )
}

#[test]
fn a_snapshot_without_rev_reads_each_record_at_the_snapshots_sequence_number() {
    let mut host = world();
    let steps = format!("{HISTORY}\n        let _ = st.snapshot()");
    run_on(&mut host, &writer(&steps));
    let log = host.file("data/log").expect("the log").to_string();
    let prev = log.split(' ').next().expect("the hash").to_string();
    // Replace the snapshot with one that has no `rev`.
    let source = program(&forged_snapshot(&prev))
        .replace(
            "use std.store\n",
            "use std.store\nuse std.hkdf\nuse std.sha2\nuse std.chacha20poly1305\n\nfn copied(data: Untrusted<Bytes>) -> Bytes {\n    var out = Bytes.new()\n    for i in 0..data.len() {\n        out.push(data.at(i))\n    }\n    out\n}\n\nfn material_nonce(material: Secret<Bytes>) -> Bytes {\n    sha2.sha256_secret(material).slice(0, 12).expose()\n}\n",
        );
    let out = run_differential(&mut host, &source, &[]);
    assert!(
        out.diagnostics.is_empty()
            && out.panic.is_none()
            && out.exit_code == 0
            && out.stdout.is_empty(),
        "{out:#?}"
    );
    // It opens through the snapshot, and both records are at revision 5.
    let steps = r#"            lines.push(show("a", st.get_rev("a")))
            lines.push(show("b", st.get_rev("b")))
            lines.push(show("c", st.get_rev("c")))
            lines.push(st.opened())"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "a 5\nb 0\nc 5\nsnapshot\n"
    );
    // A conditional write names that revision, and the next snapshot keeps
    // the revision it gives.
    let steps = r#"        lines.push(outcome(st.put_if("a", item(7), 3)))
        lines.push(outcome(st.put_if("a", item(7), 5)))
        lines.push(show("a", st.get_rev("a")))
        lines.push(show("c", st.get_rev("c")))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "S0011 store: conflict: expected revision 3, the key is at revision 5\nok\na 6\nc 5\n"
    );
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
