// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s redaction (spec #1073, ticket #1120, ADR 0056): a redaction
//! takes one older version's body out of what the store reads. It is a record
//! in the log (the operation `redact`, the key, the target, a reason code and
//! the actor), so the chain shows it, and it needs the erasure capability. The
//! version keeps its sequence number, key and label and reads as `Redacted`
//! (`S0018`) from `get_at`, `diff` and `restore`. `verify` counts redactions
//! and does not call them damage. The version's own line is not rewritten (its
//! hash is linked to by the next record); `redact` takes the snapshot itself,
//! which drops the log's front, so the sealed body is gone from the live files
//! when it returns. Each program runs on the interpreter and natively
//! (`common/mod.rs`) and must print the same, except the crash sweeps, which
//! run on the interpreter over `oska_run::CrashHost`. The printed errors are the
//! golden file `tests/golden/store_redaction.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_redaction`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{
    assert_refused, run_differential, run_interpreted, without_checkpoint, without_signer,
};
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::path::Path;

/// The record type, its codec, the history capability `hist` over every key,
/// the erasure capability `erasure` over `/keys`, and `main` with `io`, `read`
/// and `dir` on `/data`; `body` runs inside it.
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
    Item(name: "TOPSECRETVALUE", qty: qty)
}}

fn failed(e: store.StoreError) -> Untrusted<String> {{
    let code = e.code()
    let message = e.message()
    "{{code}} {{message}}"
}}

fn show(name: String, n: Int) -> Untrusted<String> {{
    "{{name}} {{n}}"
}}

/// `seq op actor qty` or `seq op actor redacted`.
fn version(v: store.Version<Item>) -> Untrusted<String> {{
    let actor = if v.actor.len() == 0 {{ "-" }} else {{ v.actor }}
    let qty = match v.value {{
        Some(i) => "{{i.qty}}"
        None => if v.redacted {{ "redacted" }} else {{ "-" }}
    }}
    "{{v.seq}} {{v.op}} {{actor}} {{qty}}"
}}

fn page(result: Result<store.Versions<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(p) => {{
            var out: List<Untrusted<String>> = []
            for v in p.items {{
                out.push(version(v))
            }}
            let items = " | ".join(out)
            "[{{items}}]"
        }}
        Err(e) => failed(e)
    }}
}}

fn unit<T>(result: Result<T, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(_) => "ok"
        Err(e) => failed(e)
    }}
}}

fn one(result: Result<store.Version<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(v) => version(v)
        Err(e) => failed(e)
    }}
}}

fn diff(result: Result<store.Diff<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(d) => {{
            let a = version(d.from)
            let b = version(d.to)
            "{{a}} -> {{b}}"
        }}
        Err(e) => failed(e)
    }}
}}

fn redactions(list: List<store.Redaction>) -> Untrusted<String> {{
    var out: List<Untrusted<String>> = []
    for r in list {{
        let actor = if r.actor.len() == 0 {{ "-" }} else {{ r.actor }}
        out.push("{{r.seq}} {{r.key}} {{r.target}} {{r.reason}} {{actor}}")
    }}
    let items = " | ".join(out)
    "[{{items}}]"
}}

fn report(read: DirRead, key: Secret<Bytes>) -> Untrusted<String> {{
    match store.verify(read, key) {{
        Ok(r) => json.encode(r.to_json())
        Err(e) => failed(e)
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
    let key = Secret.new("redaction key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let hist = store.History.new(read, "")
    let kread = fs.read_only().restrict_to("/keys")
    let khome = fs.write_only().restrict_to("/keys")
    let erasure = store.Erasure.new(kread, khome)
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

/// Runs `body` on a store with no checkpoint (see `without_checkpoint`), on
/// the interpreter.
fn run_on(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, false)
}

/// Runs `body` on a store with no checkpoint, on the interpreter and natively.
fn run_on_both(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, true)
}

/// Runs `body` as written, on a store under a checkpoint, on the interpreter
/// and natively.
fn run_protected_both(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true, true)
}

/// `body` on a store with no checkpoint: the checkpoint calls are the
/// unprotected ones and the capability, whose signing key costs the
/// interpreter some 0.6 s on every run, is not made.
fn unprotected(body: &str) -> String {
    without_signer(&without_checkpoint(&program(body)))
}

fn run_program(host: &mut FakeHost, body: &str, protected: bool, native: bool) -> String {
    let source = if protected {
        program(body)
    } else {
        unprotected(body)
    };
    let out = if native {
        run_differential(host, &source, &[])
    } else {
        run_interpreted(host, &source, &[])
    };
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// An empty store with no checkpoint. Every open and every commit of a
/// protected store signs, which the interpreter does in some 0.3 s each, and
/// what most of these tests check (the chain, the redaction, a crash at
/// every step) does not depend on the checkpoint; an empty log is what
/// `open_unprotected` takes for an existing store. The `protected_*` test
/// runs the redaction on a store under a checkpoint.
fn world() -> FakeHost {
    protected_world().with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
}

/// `a` written by alice (1), bob (2) and carol (3); `b` by nobody (4).
const LIFE: &str = r#"        st.set_actor("alice")
        let _ = st.put("a", item(1))
        st.set_actor("bob")
        let _ = st.put("a", item(2))
        st.set_actor("carol")
        let _ = st.put("a", item(3))
        st.set_actor("")
        let _ = st.put("b", item(9))"#;

const REDACT_1: &str = r#"        st.set_actor("erin")
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.SubjectRequest)))
        st.set_actor("")"#;

#[test]
fn a_redacted_version_is_unreadable_and_the_chain_verifies() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{REDACT_1}\n{}",
        r#"        lines.push(one(st.get_at(hist, "a", 1)))
        lines.push(diff(st.diff(hist, "a", 1, 3)))
        lines.push(diff(st.diff(hist, "a", 3, 1)))
        lines.push(unit(st.restore(hist, "a", 1)))
        lines.push(unit(st.restore_if(hist, "a", 1, 3)))
        lines.push(show("revision", st.get_rev("a")))
        lines.push(page(st.history(hist, "a", 0, 10)))"#
    );
    assert_eq!(
        run_on_both(&mut host, &writer(&steps)),
        "\
ok
S0018 store: redacted: the body of the version at sequence 1 was redacted
S0018 store: redacted: the body of the version at sequence 1 was redacted
S0018 store: redacted: the body of the version at sequence 1 was redacted
S0018 store: redacted: the body of the version at sequence 1 was redacted
S0018 store: redacted: the body of the version at sequence 1 was redacted
revision 3
[3 put carol 3 | 1 put alice redacted]
"
    );
    // The redaction is the fifth record, and nothing was written for the refused restores.
    let steps = r#"        lines.push(show("sequence", st.describe().sequence))"#;
    assert_eq!(run_on(&mut host, &reader(steps)), "sequence 5\n");
    // After a reopen the version is still redacted for every reader, and the chain verifies with the redaction counted, not as damage.
    let steps = r#"            lines.push(one(st.get_at(hist, "a", 1)))
            lines.push(diff(st.diff(hist, "a", 3, 1)))
            lines.push(page(st.history(hist, "a", 0, 10)))
            lines.push(redactions(st.redactions()))
            lines.push(report(read, key))"#;
    let out = run_on(&mut host, &reader(steps));
    assert_eq!(
        out,
        "\
S0018 store: redacted: the body of the version at sequence 1 was redacted
S0018 store: redacted: the body of the version at sequence 1 was redacted
[3 put carol 3 | 1 put alice redacted]
[5 a 1 subject_request erin]
{\"ok\":true,\"lines\":1,\"torn\":false,\"snapshot\":\"good\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":1}
"
    );
    // The key's current value, its revision and the change feed are those of a store with no redaction.
    let steps = r#"            lines.push(show("a", st.get("a").unwrap_or(item(0)).qty))
            lines.push(show("revision", st.get_rev("a")))
            lines.push(show("b", st.get("b").unwrap_or(item(0)).qty))
            match st.changes_since(5, 10) {
                Ok(c) => lines.push(show("changes", c.items.len()))
                Err(e) => lines.push(failed(e))
            }"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "a 3\nrevision 3\nb 9\nchanges 0\n"
    );
}

#[test]
fn a_redaction_is_a_record_of_the_chain_with_its_actor_and_reason() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        st.set_actor("erin")
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.SubjectRequest)))
        st.set_actor("alice")
        let _ = st.put("a", item(4))
        st.set_actor("frank")
        lines.push(unit(st.redact(erasure, "a", 3, store.RedactReason.Legal)))
        lines.push(redactions(st.redactions()))
        lines.push(show("sequence", st.describe().sequence))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "ok\nok\n[5 a 1 subject_request erin | 7 a 3 legal frank]\nsequence 7\n"
    );
    // Each redaction took a snapshot: the log holds only its last record, the second redaction.
    assert_eq!(host.file("data/log").expect("log").lines().count(), 1);
    // The same list after a reopen: the snapshot kept it, and the log's record after the snapshot would add to it.
    let steps = r#"            lines.push(redactions(st.redactions()))
            lines.push(page(st.history(hist, "a", 0, 10)))
            lines.push(report(read, key))"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "\
[5 a 1 subject_request erin | 7 a 3 legal frank]
[6 put alice 4 | 3 put carol redacted | 1 put alice redacted]
{\"ok\":true,\"lines\":1,\"torn\":false,\"snapshot\":\"good\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":2}
"
    );
    // A redaction after the snapshot is a log record the snapshot does not hold, and both are counted once.
    let steps = r#"        st.set_actor("gina")
        let _ = st.put("a", item(5))
        let _ = st.put("a", item(6))
        lines.push(unit(st.redact(erasure, "a", 6, store.RedactReason.Mistake)))
        lines.push(redactions(st.redactions()))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "ok\n[5 a 1 subject_request erin | 7 a 3 legal frank | 10 a 6 mistake gina]\n"
    );
    let steps = r#"            lines.push(redactions(st.redactions()))
            lines.push(report(read, key))"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "[5 a 1 subject_request erin | 7 a 3 legal frank | 10 a 6 mistake gina]\n{\"ok\":true,\"lines\":1,\"torn\":false,\"snapshot\":\"good\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":3}\n"
    );
}

#[test]
fn what_cannot_be_redacted_is_refused_and_writes_nothing() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        st.set_actor("erin")
        let _ = st.delete("b")
        lines.push(unit(st.redact(erasure, "a", 3, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "a", 99, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "a", 4, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "zzz", 1, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "b", 5, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.Other)))
        lines.push(unit(st.redact(erasure, "b", 4, store.RedactReason.Other)))
        lines.push(page(st.history(hist, "b", 0, 10)))
        lines.push(show("sequence", st.describe().sequence))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
S0024 store: not redactable: the version at sequence 3: the key's current version cannot be redacted; delete or overwrite the key first
S0015 store: no such version: no retained version was written at sequence 99
S0015 store: no such version: no retained version was written at sequence 4
S0015 store: no such version: no retained version was written at sequence 1
S0024 store: not redactable: the version at sequence 5: a tombstone has no body
ok
S0024 store: not redactable: the version at sequence 1: the version is already redacted
S0015 store: no such version: no retained version was written at sequence 4
[]
sequence 6
"
    );
}

#[test]
fn a_redaction_names_its_actor() {
    let mut host = world();
    let steps = r#"        let _ = st.put("a", item(1))
        let _ = st.put("a", item(2))
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.Other)))
        lines.push(show("sequence", st.describe().sequence))
        lines.push(page(st.history(hist, "a", 0, 10)))
        st.set_actor("erin")
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.Other)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
S0024 store: not redactable: the version at sequence 1: a redaction names its actor: call set_actor first
sequence 2
[2 put - 2 | 1 put - 1]
ok
"
    );
}

#[test]
fn redaction_needs_the_erasure_capability_and_a_reader_cannot_redact() {
    // No capability in scope at all: the checker refuses the call.
    let src = r#"use std.json
use std.ed25519
use std.store

struct Item { qty: Int }

fn to_value(item: Item) -> json.Value {
    json.Value.Object([json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty)))])
}

fn from_value(v: json.Value) -> Option<Item> {
    Some(Item(qty: v.int("qty")?))
}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("k".to_bytes())
    let cp = match capability(fs) {
        Some(c) => c
        None => {
            return Ok(())
        }
    }
    let codec = store.Codec.new(to_value, from_value)
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        st.redact(1)
    })
    Ok(())
}
"#;
    assert_refused(src, "E0224");
    // A reader has no `redact`.
    let reader = src.replace(
        "let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {\n        var st = s\n        st.redact(1)\n    })",
        "let r = store.read_protected(read, key, codec, cp)\n    match r {\n        Ok(st) => {\n            let _ = st.redact(1)\n        }\n        Err(_) => {}\n    }",
    );
    assert_refused(&reader, "E0228");
}

#[test]
fn redact_takes_the_body_out_of_the_live_files_and_a_backup_keeps_it() {
    let mut host = world();
    assert_eq!(run_on(&mut host, &writer(LIFE)), "\n");
    // Before the redaction the version's own line is in the log, and the next record links to it.
    let log = host.file("data/log").expect("log").to_string();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 4);
    let first = lines[0].to_string();
    let backup = FakeHost::from_world(host.world());
    assert_eq!(run_on(&mut host, &writer(REDACT_1)), "ok\n");
    // When redact returned the log has only its last record, the redaction, and no file has the old line.
    let log = host.file("data/log").expect("log").to_string();
    assert_eq!(log.lines().count(), 1);
    assert!(log.lines().all(|l| l != first));
    let snapshot = host.file("data/snapshot").expect("snapshot").to_string();
    assert!(!snapshot.contains(&first));
    assert!(!log.contains(&first));
    // The store verifies and the redaction is counted.
    let steps = "            lines.push(report(read, key))";
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "{\"ok\":true,\"lines\":1,\"torn\":false,\"snapshot\":\"good\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":1}\n"
    );
    // A backup taken before it still has the old bytes, as the guide says.
    let backup_log = backup.file("data/log").expect("backup log");
    assert!(backup_log.lines().any(|l| l == first));
}

/// A redaction on a store under a checkpoint: the redaction record is
/// signed into the checkpoint, and the store reads and verifies after it.
#[test]
fn a_redaction_on_a_protected_store_is_unreadable_and_the_chain_verifies() {
    let mut host = protected_world();
    let steps = format!("{LIFE}\n{REDACT_1}");
    assert_eq!(run_protected_both(&mut host, &writer(&steps)), "ok\n");
    let steps = r#"            lines.push(one(st.get_at(hist, "a", 1)))
            lines.push(redactions(st.redactions()))
            lines.push(report(read, key))"#;
    assert_eq!(
        run_protected_both(&mut host, &reader(steps)),
        "\
S0018 store: redacted: the body of the version at sequence 1 was redacted
[5 a 1 subject_request erin]
{\"ok\":true,\"lines\":1,\"torn\":false,\"snapshot\":\"good\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":1}
"
    );
}

#[test]
fn a_store_that_never_redacted_verifies_with_none_redacted() {
    let mut host = world();
    assert_eq!(run_on(&mut host, &writer(LIFE)), "\n");
    let steps = "            lines.push(report(read, key))";
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "{\"ok\":true,\"lines\":4,\"torn\":false,\"snapshot\":\"none\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":0}\n"
    );
}

#[test]
fn a_redacted_version_of_a_deleted_key_stays_as_a_mark() {
    let mut host = world();
    let steps = r#"        st.set_actor("alice")
        let _ = st.put("a", item(1))
        let _ = st.delete("a")
        lines.push(unit(st.redact(erasure, "a", 1, store.RedactReason.Mistake)))
        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(one(st.get_at(hist, "a", 1)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
ok
[1 put alice redacted]
S0018 store: redacted: the body of the version at sequence 1 was redacted
"
    );
}

#[test]
fn a_log_without_its_redaction_record_is_refused_not_read_as_unredacted() {
    // The redaction took a snapshot, so the log holds only the record the snapshot ends at. A log with that record removed no longer reaches the snapshot, and the open says so.
    let mut host = world();
    let steps = format!("{LIFE}\n{REDACT_1}");
    assert_eq!(run_on(&mut host, &writer(&steps)), "ok\n");
    let mut cut = FakeHost::from_world(host.world()).with_file("data/log", "");
    let steps = r#"            lines.push(one(st.get_at(hist, "a", 1)))"#;
    let out = run_on(&mut cut, &reader(steps));
    assert!(out.starts_with("store:") && !out.contains("1 put"), "{out}");
}

/// Oska source that appends a redaction record forged with the store key (what
/// a log that this store did not write could hold) to the log of a store with
/// three records: it redacts `target` of `key` as `actor` (no actor member when
/// empty). It is sealed the way the store seals a record, so only the rules of
/// replay stand in the way.
fn forged_redaction(key: &str, target: i64, actor: &str) -> String {
    let actor_member = if actor.is_empty() {
        String::new()
    } else {
        format!(
            r#"
    content.push(json.Member(key: "actor", value: json.Value.Text("{actor}")))"#
        )
    };
    format!(
        r#"    let log = match read.read_to_string(Path.new("log")) {{
        Ok(t) => t
        Err(_) => ""
    }}
    let lines = log.split("\n")
    let last = lines.at(lines.len() - 2)
    let prev = match last.split_once(" ") {{
        Some(p) => p.at(0)
        None => ""
    }}
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), key)
    let enc = match hkdf.expand(prk, "key 4".to_bytes(), 32) {{
        Some(k) => k
        None => key
    }}
    let header = json.encode(json.Value.Object([
        json.Member(key: "format", value: json.Value.Number(json.Number.from_int(2))),
        json.Member(key: "seq", value: json.Value.Number(json.Number.from_int(4))),
        json.Member(key: "prev", value: json.Value.Text(prev)),
        json.Member(key: "class", value: json.Value.Text("public")),
        json.Member(key: "trust", value: json.Value.Text("untrusted")),
    ]))
    var content = [
        json.Member(key: "op", value: json.Value.Text("redact")),
        json.Member(key: "key", value: json.Value.Text("{key}")),
        json.Member(key: "target", value: json.Value.Number(json.Number.from_int({target}))),
        json.Member(key: "reason", value: json.Value.Text("legal")),
    ]{actor_member}
    let text = json.encode(json.Value.Object(content))
    let nonce = "forgednonce1".to_bytes()
    let nonce_hex = nonce.to_hex()
    match chacha20poly1305.seal(enc, nonce, header.to_bytes(), Secret.new(copied(text.to_bytes()))) {{
        Some(sealed) => {{
            let sealed_hex = sealed.expose().to_hex()
            let body = "{{header}} {{nonce_hex}}{{sealed_hex}}"
            let id = sha2.sha256(body.to_bytes()).to_hex()
            let _ = dir.restrict_to_file(Path.new("log")).append("{{id}} {{body}}\n")
        }}
        None => {{}}
    }}"#
    )
}

#[test]
fn a_log_that_redacts_what_redact_would_refuse_is_content_not_a_redaction() {
    // The forged record is sealed with the right key and chains correctly, so only the rules of replay stand in the way: the target is a version of another key, the key's current version, a version that is not there, or the record names no actor.
    let cases = [
        ("b", 1, "erin", "a version of another key"),
        ("a", 3, "erin", "the key's current version"),
        ("a", 9, "erin", "a version that is not there"),
        ("a", 2, "", "no actor"),
        ("a", 1, "erin", "a redaction that is allowed"),
    ];
    for (key, target, actor, what) in cases {
        let mut host = world();
        let steps = r#"        let _ = st.put("a", item(1))
        let _ = st.put("b", item(2))
        let _ = st.put("a", item(3))"#;
        run_on(&mut host, &writer(steps));
        // The record is the fourth; the forging program imports what it needs.
        let body = forged_redaction(key, target, actor);
        let src = without_signer(&program(&body)).replace(
            "use std.store\n",
            "use std.store\nuse std.hkdf\nuse std.chacha20poly1305\nuse std.sha2\n\nfn copied(data: Untrusted<Bytes>) -> Bytes {\n    var out = Bytes.new()\n    for i in 0..data.len() {\n        out.push(data.at(i))\n    }\n    out\n}\n",
        );
        let out = run_interpreted(&mut host, &src, &[]);
        assert!(
            out.diagnostics.is_empty() && out.panic.is_none(),
            "{what}: {out:#?}"
        );
        assert_eq!(
            host.file("data/log").expect("log").lines().count(),
            4,
            "{what}: the forged record was appended"
        );
        let steps = r#"            lines.push(one(st.get_at(hist, "a", 1)))"#;
        let out = run_on(&mut host, &reader(steps));
        if what == "a redaction that is allowed" {
            // The same forged record, when `redact` would accept it, reads as a redaction.
            assert!(out.starts_with("S0018"), "{what}: {out}");
        } else {
            assert!(
                out.starts_with("store: ") && out.contains("line 4"),
                "{what}: {out}"
            );
        }
    }
}

#[test]
fn the_redaction_errors_print_as_the_golden_file_says() {
    let mut host = world();
    let printed = run_on_both(
        &mut host,
        r#"    let errors = [
        store.StoreError.Redacted(5),
        store.StoreError.NotRedactable(7, "a tombstone has no body"),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.title())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }
    let reasons = [
        store.RedactReason.SubjectRequest,
        store.RedactReason.Legal,
        store.RedactReason.Mistake,
        store.RedactReason.Other,
    ]
    for r in reasons {
        io.println(r.code())?
    }"#,
    );
    let out = format!("== the redaction errors and reason codes\n{printed}");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_redaction.txt");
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

// ---- crashes ---------------------------------------------------------------------------

/// Three puts of `a`, a redaction of the first by erin, and a snapshot, each
/// acknowledged by a printed line.
fn crash_program() -> String {
    let steps = r#"        let _ = st.put("a", item(1))
        let _ = st.put("a", item(2))
        let _ = st.put("a", item(3))
        let _ = io.println("ack puts")
        st.set_actor("erin")
        let _ = st.redact(erasure, "a", 1, store.RedactReason.SubjectRequest)
        let _ = io.println("ack redaction")
        let _ = st.snapshot()
        let _ = io.println("ack snapshot")"#;
    unprotected(&format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{steps}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    ))
}

/// What a recovery shows: it opens for writing, reads the key, version 1 and
/// the report, and tries the redaction again.
const RECOVER: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let again = unit(st.redact(erasure, "a", 1, store.RedactReason.SubjectRequest))
        let _ = io.println(again)
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    match store.read_protected(read, key, codec, cp) {
        Ok(st) => {
            match st.get("a") {
                Some(i) => io.println("current {i.qty}")?
                None => io.println("current none")?
            }
            io.println(one(st.get_at(hist, "a", 1)))?
        }
        Err(e) => io.println(e.message())?
    }
    io.println(report(read, key))?"#;

fn recovered(fs: &FakeHost) -> Vec<String> {
    let mut host = FakeHost::from_world(fs.world());
    let out = run_interpreted(&mut host, &unprotected(RECOVER), &[]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout.lines().map(str::to_string).collect()
}

#[test]
fn a_crash_at_every_step_of_a_redaction_leaves_a_store_that_opens() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout.lines().count(), 4, "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut redacted_seen = 0;
    let mut dropped_seen = 0;
    let mut plain_seen = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let shown = recovered(&crash.fs);
        let at = crash.describe();
        let acked_puts = crash.printed.iter().any(|l| l == "ack puts");
        let acked_redaction = crash.printed.iter().any(|l| l == "ack redaction");
        // The recovery opens, and the store verifies: a redaction is never damage.
        assert!(shown.contains(&"done".to_string()), "after {at}: {shown:?}");
        let report = shown.last().expect("report");
        assert!(report.starts_with("{\"ok\":true"), "after {at}: {report}");
        // The retried redaction is allowed, or finds it done or the version gone.
        let again = &shown[0];
        assert!(
            again == "ok"
                || again.starts_with("S0024")
                || again.starts_with("S0015")
                || again.starts_with("S0024"),
            "after {at}: {again}"
        );
        if acked_puts {
            assert!(
                shown.contains(&"current 3".to_string()),
                "after {at}: {shown:?}"
            );
        }
        // After the first part of a record's write the version may still be readable, but an acknowledged redaction is never undone.
        let version = &shown[shown.len() - 2];
        if acked_redaction {
            assert!(
                version.starts_with("S0018") || version.starts_with("S0015"),
                "after {at}: an acknowledged redaction came back: {version}"
            );
        }
        if version.starts_with("S0018") {
            redacted_seen += 1;
        } else if version.starts_with("S0015") {
            dropped_seen += 1;
        } else if version.starts_with("1 put") {
            plain_seen += 1;
            // Readable only when the redaction was not acknowledged.
            assert!(!acked_redaction, "after {at}");
        }
    });
    assert!(crashes > 20, "every step has crashes: {crashes}");
    assert!(redacted_seen > 0, "some crash shows the version redacted");
    assert!(dropped_seen > 0, "some crash falls after the snapshot");
    assert!(plain_seen > 0, "some crash falls before the redaction");
}

#[test]
fn a_crash_while_recovering_a_redaction_still_leaves_a_store_that_opens() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let recording = host.into_recording();
    let mut second_crashes = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        if !crash.printed.iter().any(|l| l == "ack puts") {
            return;
        }
        // Recover on a crash host that redacts again, and crash that everywhere.
        let mut again = CrashHost::new(FakeHost::from_world(crash.fs.world()));
        let out = run_interpreted(&mut again, &unprotected(RECOVER), &[]);
        assert_eq!(out.exit_code, 0, "{out:#?}");
        again
            .into_recording()
            .for_each_crash(Tears::Half, |second| {
                second_crashes += 1;
                let shown = recovered(&second.fs);
                let report = shown.last().expect("report");
                assert!(
                    report.starts_with("{\"ok\":true"),
                    "after {} then {}: {report}",
                    crash.describe(),
                    second.describe()
                );
                assert!(
                    shown.contains(&"current 3".to_string()),
                    "after {} then {}: {shown:?}",
                    crash.describe(),
                    second.describe()
                );
            });
    });
    assert!(second_crashes > 0, "some crash left a store to recover");
}
