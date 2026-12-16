// SPDX-License-Identifier: Apache-2.0
//! A write-only inbox of a store (#1132, spec #1074, ADR 0008, ADR 0081): the
//! handle appends records and cannot read any record, so an agent reports
//! without reading others' reports. A read through it is refused before the
//! program starts (`E0228`, no such method), it cannot be widened back into a
//! store or a reader, and an append that meets an existing key neither
//! replaces it nor says what it holds. Each program runs on the interpreter;
//! the append also runs natively (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_differential};
use oska_run::{run, FakeHost};

/// `main` with `io`, `read` and `dir` on `/data`, `key`, an untrusted
/// codec `codec` and a validating one `vcodec`; `body` runs inside it.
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

fn show(io: Stdout, result: Result<List<store.Row<Item>>, store.StoreError>) -> Result<(), IoError> {{
    match result {{
        Ok(rows) => {{
            let n = rows.len()
            io.println("{{n}} rows")?
            for row in rows {{
                let trust = if row.label.is_trusted() {{ "trusted" }} else {{ "untrusted" }}
                let class = row.label.classification_name()
                io.println("{{row.key}} {{row.value.name}} {{row.value.qty}} {{class}} {{trust}}")?
            }}
        }}
        Err(e) => io.println(e.message())?
    }}
    Ok(())
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("readonly key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let vcodec = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Open the store, narrow it to an inbox and run `inside` on `ib`.
fn through_inbox(inside: &str) -> String {
    program(&format!(
        "    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{\n        var ib = s.inbox()\n{inside}\n        \"done\"\n    }})\n    match r {{\n        Ok(text) => io.println(text)?\n        Err(e) => io.println(e.message())?\n    }}"
    ))
}

const DUMP: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let n = rd.len()
            io.println("{n} records")?
            for k in ["a", "b", "c"] {
                match rd.get(k) {
                    Some(i) => io.println("{k} {i.name} {i.qty}")?
                    None => io.println("{k} none")?
                }
            }
        }
        Err(e) => io.println(e.message())?
    }"#;

#[test]
fn an_inbox_appends_records_the_writer_then_reads() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    let write = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var ib = s.inbox()
        let _ = ib.append("a", Item(name: "pen", qty: 3))
        let _ = ib.append("b", Item(name: "pad", qty: 4))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    let out = run_differential(&mut host, &program(&format!("{write}\n{DUMP}")), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    assert_eq!(out.stdout, "done\n2 records\na pen 3\nb pad 4\nc none\n");
}

/// An append returns a per-handle receipt: the count of this handle's
/// appends, with no sequence number or head of the log. A failed append
/// returns no receipt and does not count.
#[test]
fn an_append_returns_the_count_of_the_handles_own_appends() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var w = s
        let _ = w.put("a", Item(name: "pen", qty: 3))
        var ib = w.inbox()
        let first: Result<store.HandleReceipt, store.StoreError> = ib.append("b", Item(name: "pad", qty: 4))
        let second: Result<store.HandleReceipt, store.StoreError> = ib.append("c", Item(name: "cap", qty: 5))
        let taken: Result<store.HandleReceipt, store.StoreError> = ib.append("b", Item(name: "x", qty: 6))
        let third: Result<store.HandleReceipt, store.StoreError> = ib.append("d", Item(name: "cup", qty: 7))
        match first {
            Ok(r1) => match second {
                Ok(r2) => match taken {
                    Ok(_) => "taken key got a receipt"
                    Err(_) => match third {
                        Ok(r3) => {
                            let a = r1.writes
                            let b = r2.writes
                            let c = r3.writes
                            "{a} {b} {c}"
                        }
                        Err(_) => "third failed"
                    }
                }
                Err(_) => "second failed"
            }
            Err(_) => "first failed"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    let out = run_differential(&mut host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    assert_eq!(out.stdout, "1 2 3\n");
}

/// Attack: a receipt must not show what other handles write. Two inboxes
/// append in turn, with the writer's own puts between; each inbox's receipts
/// count only its own appends, so neither learns how many records the log
/// holds. (Before per-handle receipts, `seq` was the log's.)
#[test]
fn attack_writes_by_another_handle_do_not_change_an_inboxes_receipts() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var w = s
        var one = w.inbox()
        var two = w.inbox()
        let a = one.append("a", Item(name: "x", qty: 1))
        let _ = w.put("w1", Item(name: "w", qty: 1))
        let _ = w.put("w2", Item(name: "w", qty: 2))
        let b = two.append("b", Item(name: "x", qty: 2))
        let _ = w.put("w3", Item(name: "w", qty: 3))
        let c = one.append("c", Item(name: "x", qty: 3))
        let d = two.append("d", Item(name: "x", qty: 4))
        match a {
            Ok(ra) => match b {
                Ok(rb) => match c {
                    Ok(rc) => match d {
                        Ok(rd) => {
                            let na = ra.writes
                            let nb = rb.writes
                            let nc = rc.writes
                            let nd = rd.writes
                            "{na} {nb} {nc} {nd}"
                        }
                        Err(_) => "d failed"
                    }
                    Err(_) => "c failed"
                }
                Err(_) => "b failed"
            }
            Err(_) => "a failed"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    let out = run_differential(&mut host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    assert_eq!(out.stdout, "1 1 2 2\n");
}

/// An append under a key that has a record does not replace it, and the
/// error says nothing of the record: not its revision, not its value.
#[test]
fn an_append_never_replaces_and_its_error_does_not_leak() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var w = s
        let _ = w.put("a", Item(name: "secret", qty: 41))
        let _ = w.put("z", Item(name: "other", qty: 1))
        var ib = w.inbox()
        match ib.append("a", Item(name: "mine", qty: 1)) {
            Ok(_) => "replaced"
            Err(e) => {
                let c = e.code()
                let m = e.message()
                "{c} {m}"
            }
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => match rd.get("a") {
            Some(i) => io.println("{i.name} {i.qty}")?
            None => io.println("a none")?
        }
        Err(e) => io.println(e.message())?
    }"#;
    let out = run_differential(&mut host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    let first = out.stdout.lines().next().expect("a line");
    assert!(first.starts_with("S0012"), "a typed conflict: {first}");
    for leak in ["secret", "41", "revision 1", "revision 2", "revision 3"] {
        assert!(!first.contains(leak), "{leak} leaked: {first}");
    }
    assert!(out.stdout.ends_with("secret 41\n"), "{}", out.stdout);
}

#[test]
fn attack_a_read_through_an_inbox_is_refused() {
    for call in [
        "ib.get(\"a\")",
        "ib.try_get(\"a\")",
        "ib.get_subject(\"a\")",
        "ib.len()",
        "ib.label(\"a\")",
        "ib.get_rev(\"a\")",
        "ib.scan(store.Query.all(), 10)",
        "ib.scan_page(store.Query.all(), 10, 2, None)",
        "ib.changes_since(0, 10)",
        "ib.describe()",
        "ib.opened()",
        "ib.redactions()",
        "ib.migrations()",
        "ib.keyring_events()",
        "ib.scan_int(\"qty\", 1, store.Query.all(), 10)",
    ] {
        let src = through_inbox(&format!("        let _ = {call}"));
        assert_refused(&src, "E0228");
    }
}

#[test]
fn attack_an_inbox_cannot_delete_replace_or_run_other_writes() {
    for call in [
        "ib.put(\"a\", Item(name: \"x\", qty: 1))",
        "ib.delete(\"a\")",
        "ib.put_if(\"a\", Item(name: \"x\", qty: 1), 1)",
        "ib.delete_if(\"a\", 1)",
        "ib.batch([store.Write.delete(\"a\")])",
        "ib.snapshot()",
        "ib.merge()",
        "ib.set_actor(\"mallory\")",
    ] {
        let src = through_inbox(&format!("        let _ = {call}"));
        assert_refused(&src, "E0228");
    }
}

#[test]
fn attack_an_inbox_cannot_be_widened() {
    // Each is refused for its own reason: no such method on an inbox
    // (`E0228`), a private field (`E0360`), or a field it does not have (`E0227`).
    for (call, code) in [
        ("ib.read_only()", "E0228"),
        ("ib.inbox().get(\"a\")", "E0228"),
        ("ib.writer()", "E0228"),
        ("ib.store", "E0360"),
        ("ib.state", "E0227"),
        ("ib.dir", "E0227"),
        ("ib.read", "E0227"),
        ("ib.codec", "E0227"),
    ] {
        let src = through_inbox(&format!("        let _ = {call}"));
        let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
        let codes: Vec<&str> = out.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [code], "{call} should be refused: {out:#?}");
        assert!(
            out.exit_code == 1 && out.stdout.is_empty(),
            "{call}: {out:#?}"
        );
    }
    for (name, widen, want) in [
        (
            "a store",
            "fn widen(i: store.Inbox<Item>) -> store.Store<Item> {\n    i\n}\n",
            vec!["E0220"],
        ),
        (
            "a reader",
            "fn widen(i: store.Inbox<Item>) -> store.Reader<Item> {\n    i\n}\n",
            vec!["E0220"],
        ),
        (
            "a forged store",
            "fn widen(i: store.Inbox<Item>, w: DirWrite, k: Secret<Bytes>, c: store.Codec<Item>) -> store.Store<Item> {\n    store.Store(cp: None, read: w, dir: w, prk: k, codec: c, state: i.state, actor: \"x\", ring: None)\n}\n",
            vec!["E0360", "E0227"],
        ),
        (
            "a forged inbox",
            "fn widen(s: store.Store<Item>) -> store.Inbox<Item> {\n    store.Inbox(store: s)\n}\n",
            vec!["E0360"],
        ),
    ] {
        let src = program("").replace("fn capability", &format!("{widen}\nfn capability"));
        let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
        let codes: Vec<&str> = out.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, want, "an inbox is not {name}: {out:#?}");
        assert_eq!(out.exit_code, 1);
    }
}
