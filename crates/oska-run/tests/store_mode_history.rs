// SPDX-License-Identifier: Apache-2.0
//! The store modes with history, retention and erasure (spec #1072 with spec
//! #1073, ADR 0055, ADR 0056, ADR 0057): a Plain or an Authenticated store
//! keeps revisions and the versions its retention policy keeps through a
//! compressed snapshot in format 6, reads them back after a reopen, takes a
//! keyring-free `redact`, and refuses a subject (`S0020`), because only a
//! Sealed store has a body that a key can erase. A format 6 snapshot of a
//! plaintext store still passes the label and size checks of ADR 0055 (the
//! attacks on them are in `store_plain_compress.rs`).
//!
//! Each program runs on the interpreter only: every commit signs, which is
//! slow there, and the round trips that run natively too are in
//! `store_plain.rs` and `store_authenticated.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{run, FakeHost};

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

fn main(io: Stdout, fs: Fs, random: Random) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("snapshot key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let hist = store.History.new(read, "")
    let erasure = store.Erasure.new(fs.read_only().restrict_to("/er"), fs.write_only().restrict_to("/er"))
{body}
    Ok(())
}}
"#
    )
}

fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("er")
}

fn output(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// One session of a store of `mode` with the default retention, or the last
/// three versions of a key, that writes `k1` twice and `k2` once, takes a
/// compressed snapshot, and writes `k1` again; it prints what it reads.
fn first_session(mode: &str, retention: &str) -> String {
    format!(
        r#"    let r = store.open_retaining_with_mode(read, dir, key, codec, cp, {retention}, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let _ = st.put("k1", Item(name: "k1", qty: 2))
        let _ = st.put("k2", Item(name: "k2", qty: 3))
        let _ = st.snapshot_compressed()
        let _ = st.put("k1", Item(name: "k1", qty: 4))
        let a = st.get_rev("k1")
        let b = st.get_rev("k2")
        let late = st.put_if("k2", Item(name: "k2", qty: 5), 1)
        let refused = match late {{
            Ok(_) => "written"
            Err(e) => e.code()
        }}
        "{{a}} {{b}} {{refused}}"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }}"#
    )
}

/// A second session, that reads what the first left: the revisions, and the
/// versions of `k1` that the policy kept, newest first.
const SECOND_SESSION: &str = r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.MODE, |s: store.Store<Item>| {
        let a = s.get_rev("k1")
        let b = s.get_rev("k2")
        var line = "{a} {b}"
        match s.history(hist, "k1", 0, 10) {
            Ok(versions) => {
                for v in versions.items {
                    line = "{line} {v.seq}"
                }
            }
            Err(e) => {
                let code = e.code()
                line = "{line} {code}"
            }
        }
        line
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;

fn second_session(mode: &str) -> String {
    SECOND_SESSION.replace("MODE", mode)
}

fn describe() -> &'static str {
    r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#
}

fn check_mode(mode: &str, lowered: &str) {
    let mut host = world();
    let first = output(
        &mut host,
        &first_session(mode, "store.Retention.last_versions(3)"),
    );
    // k1 was written at sequence numbers 1, 2 and 4, and k2 at 3: a revision
    // is the sequence number of a key's last write, and `put_if` at revision
    // 1 finds the key at 3.
    assert_eq!(first, "4 3 S0012\n", "{mode}");
    let second = output(&mut host, &second_session(mode));
    // The compressed snapshot keeps the revisions, and the policy keeps the
    // versions of `k1` it was told to, in the clear or sealed alike.
    assert_eq!(second, "4 3 4 2 1\n", "{mode}");
    let described = output(&mut host, describe());
    assert!(
        described.contains("\"format\":6")
            && described.contains(&format!("\"mode\":\"{lowered}\""))
            && described.contains("\"retention\":\"last 3 versions\""),
        "{mode}: {described}"
    );
}

#[test]
fn a_plain_store_keeps_revisions_and_versions_through_a_compressed_snapshot() {
    check_mode("Plain", "plain");
}

#[test]
fn an_authenticated_store_keeps_revisions_and_versions_through_a_compressed_snapshot() {
    check_mode("Authenticated", "authenticated");
}

#[test]
fn the_default_retention_keeps_the_revisions_of_a_plain_store() {
    let mut host = world();
    let first = output(
        &mut host,
        &first_session("Plain", "store.Retention.current()"),
    );
    assert_eq!(first, "4 3 S0012\n");
    let second = output(&mut host, &second_session("Plain"));
    // The snapshot kept only the current version of `k1` (sequence number 2),
    // and the write after it is the newest.
    assert_eq!(second, "4 3 4 2\n");
}

#[test]
fn a_store_opened_in_another_mode_than_its_own_is_s0033_whatever_its_history() {
    let mut host = world();
    let _ = output(
        &mut host,
        &first_session("Plain", "store.Retention.last_versions(3)"),
    );
    let out = output(&mut host, &second_session("Sealed"));
    assert!(out.contains("S0033"), "{out}");
}

#[test]
fn a_plaintext_store_takes_no_subject_and_says_so() {
    for mode in ["Plain", "Authenticated"] {
        let mut host = world();
        let body = format!(
            r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let put = st.put_subject(erasure, random, "alice", "k2", Item(name: "k2", qty: 2))
        let said = match put {{
            Ok(_) => "written"
            Err(e) => e.code()
        }}
        let subjects = match store.subjects_allowed(st.describe().mode) {{
            Ok(_) => "allowed"
            Err(e) => e.code()
        }}
        "{{said}} {{subjects}}"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }}"#
        );
        assert_eq!(output(&mut host, &body), "S0020 S0020\n", "{mode}");
    }
}

#[test]
fn a_redaction_in_a_plain_store_keeps_the_label_and_the_plaintext_line() {
    let mut host = world();
    let body = r#"    let r = store.open_retaining_with_mode(read, dir, key, codec, cp, store.Retention.last_versions(3), store.StoreMode.Plain, |s: store.Store<Item>| {
        var st = s
        st.set_actor("alice")
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let _ = st.put("k1", Item(name: "k1", qty: 2))
        let done = st.redact(erasure, "k1", 1, store.RedactReason.Mistake)
        let said = match done {
            Ok(_) => "redacted"
            Err(e) => e.code()
        }
        let again = match st.get_at(hist, "k1", 1) {
            Ok(_) => "read"
            Err(e) => e.code()
        }
        "{said} {again}"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;
    let first = output(&mut host, body);
    assert!(first.starts_with("redacted"), "{first}");
    // The store reads back, and its log is in the clear: no line is sealed.
    let log = host.file("data/log").expect("the log").to_string();
    assert!(
        log.lines().all(|l| l.contains("\"mode\":\"plain\"")),
        "{log}"
    );
}
