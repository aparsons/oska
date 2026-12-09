// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s Authenticated mode (#1104, spec #1072, ADR 0055): records
//! are written in the clear, and a keyed tag (HMAC-SHA-256 under the store
//! key) over the chain head is written every `N` records (64) and when the
//! store closes. An attacker who edits the file and recomputes the hash chain
//! is caught by the next tag; the window of records that no tag covers is at
//! most `N`. A label above `Public` is refused on write and read as corrupt
//! on open, and the store key never reaches the directory. The programs are
//! Oska programs; each also runs natively on Linux and must print the same
//! (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::sync::Mutex;

const KEY: &str = "Secret.new(\"store key\".to_bytes())";
const WRONG_KEY: &str = "Secret.new(\"another key\".to_bytes())";

fn program(key: &str, body: &str) -> String {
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
    let key = {key}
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

fn describe(key: &str) -> String {
    program(
        key,
        r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#,
    )
}

/// A session that puts `Item(name: "n<i>", qty: i)` under `k<i>` for `1..=n`.
fn puts(key: &str, mode: &str, n: usize) -> String {
    program(
        key,
        &format!(
            r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
        var i = 1
        while i <= {n} {{
            let name = "k{{i}}"
            let _ = st.put(name, Item(name: name, qty: i))
            i = i + 1
        }}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }}"#
        ),
    )
}

/// A session that opens in `mode` and prints `get("k2")`'s quantity, then
/// deletes `k1`.
fn reads(key: &str, mode: &str) -> String {
    program(
        key,
        &format!(
            r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
        let seen = match st.get("k2") {{
            Some(item) => "{{item.qty}}"
            None => "none"
        }}
        let _ = st.delete("k1")
        seen
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }}"#
        ),
    )
}

fn stdout(host: &mut FakeHost, src: &str) -> String {
    let out = run_differential(host, src, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout
}

fn log(host: &FakeHost) -> String {
    host.file("data/log").expect("the log").to_string()
}

fn lines(host: &FakeHost) -> Vec<String> {
    log(host).lines().map(str::to_string).collect()
}

/// An Authenticated store of `n` records with its checkpoint. Every commit
/// signs, which is slow in the interpreter, so each size is built once and
/// the files are copied into a fresh host for every test.
fn world(n: usize) -> FakeHost {
    static BUILT: Mutex<Vec<(usize, [String; 3])>> = Mutex::new(Vec::new());
    let cached = BUILT
        .lock()
        .expect("the cache")
        .iter()
        .find(|(size, _)| *size == n)
        .map(|(_, files)| files.clone());
    let [log, marker, checkpoint] = cached.unwrap_or_else(|| {
        let mut host = FakeHost::new().with_dir("data").with_dir("cp");
        assert_eq!(stdout(&mut host, &puts(KEY, "Authenticated", n)), "done\n");
        let built = [
            host.file("data/log").expect("the log").to_string(),
            host.file("data/protected").expect("the marker").to_string(),
            host.file("cp/checkpoint")
                .expect("the checkpoint")
                .to_string(),
        ];
        BUILT.lock().expect("the cache").push((n, built.clone()));
        built
    });
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", &log)
        .with_file("data/protected", &marker)
        .with_file("cp/checkpoint", &checkpoint)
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

/// `lines` with `edit` applied to the body of line `at` (0-based), and every
/// hash from there on recomputed and relinked, so the chain is whole again:
/// an attacker needs no key for that.
fn forged(lines: &[String], at: usize, edit: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut out = lines[..at].to_vec();
    let mut old_id = String::new();
    let mut new_id = String::new();
    for (i, line) in lines[at..].iter().enumerate() {
        let (id, body) = line.split_once(' ').expect("a record");
        let body = if i == 0 {
            edit(body)
        } else {
            body.replacen(&old_id, &new_id, 1)
        };
        old_id = id.to_string();
        new_id = sha256_hex(&body);
        out.push(format!("{new_id} {body}"));
    }
    out
}

fn with_lines(host: FakeHost, lines: &[String]) -> FakeHost {
    host.with_file("data/log", &format!("{}\n", lines.join("\n")))
}

#[test]
fn records_are_in_the_clear_and_a_tag_closes_the_session() {
    let mut host = world(3);
    let lines = lines(&host);
    assert_eq!(lines.len(), 4, "three records and the tag at close");
    for (i, line) in lines.iter().take(3).enumerate() {
        assert!(line.contains("\"mode\":\"authenticated\""), "{line}");
        assert!(line.contains(&format!("\"qty\":{}", i + 1)), "{line}");
    }
    assert!(lines[3].contains("\"op\":\"tag\""), "{}", lines[3]);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"mode\":\"authenticated\""), "{out}");
    assert!(out.contains("\"records\":3"), "{out}");
}

#[test]
fn a_store_reads_back_and_a_second_session_writes_on() {
    let mut host = world(3);
    assert_eq!(
        stdout(&mut host, &reads(KEY, "Authenticated")),
        "2\n",
        "the first session's records are there"
    );
    let out = stdout(&mut host, &describe(KEY));
    assert!(
        out.contains("\"records\":2"),
        "a delete took one away: {out}"
    );
    // The session that deleted ended in a tag; one that writes nothing adds
    // none.
    let before = lines(&host).len();
    stdout(
        &mut host,
        &program(
            KEY,
            "    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.Authenticated, |s: store.Store<Item>| { s.len() })\n    match r {\n        Ok(n) => io.println(\"{n}\")?\n        Err(e) => io.println(json.encode(e.to_json()))?\n    }",
        ),
    );
    assert_eq!(
        lines(&host).len(),
        before,
        "a session that wrote nothing adds no tag"
    );
}

#[test]
fn a_snapshot_round_trips_and_is_sealed_under_the_store_key() {
    let mut host = world(3);
    let snapshot = program(
        KEY,
        "    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.Authenticated, |s: store.Store<Item>| {\n        var st = s\n        let _ = st.snapshot()\n        \"done\"\n    })\n    match r {\n        Ok(text) => io.println(text)?\n        Err(e) => io.println(json.encode(e.to_json()))?\n    }",
    );
    assert_eq!(stdout(&mut host, &snapshot), "done\n");
    // A snapshot is sealed under the store key in every mode: its records
    // are not in the clear and it names no mode.
    let text = host
        .file("data/snapshot")
        .expect("the snapshot")
        .to_string();
    assert!(
        !text.contains("\"k2\"") && !text.contains("\"mode\""),
        "{text}"
    );
    assert_eq!(
        stdout(&mut host, &reads(KEY, "Authenticated")),
        "2\n",
        "the store reads back through its snapshot"
    );
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"records\":2"), "{out}");
    assert!(out.contains("\"mode\":\"authenticated\""), "{out}");
}

#[test]
fn a_wrong_key_is_refused_with_a_typed_error_and_nothing_is_written() {
    let mut host = world(3);
    let before = log(&host);
    let out = stdout(&mut host, &describe(WRONG_KEY));
    assert!(out.contains("\"code\":\"S0003\""), "{out}");
    let out = stdout(&mut host, &puts(WRONG_KEY, "Authenticated", 1));
    assert!(out.contains("\"code\":\"S0003\""), "{out}");
    assert_eq!(log(&host), before);
}

#[test]
fn an_edit_with_the_chain_recomputed_is_caught_by_the_next_tag() {
    let host = world(3);
    let lines = lines(&host);
    // The attacker changes record 2's value and rebuilds every hash after it.
    let edited = forged(&lines, 1, &|b| b.replacen("\"qty\":2", "\"qty\":9", 1));
    let mut host = with_lines(host, &edited);
    let before = log(&host);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0003\""), "{out}");
    assert!(
        out.contains("\"line\":4"),
        "the tag is where it shows: {out}"
    );
    // A writer is refused the same way, and writes nothing.
    let out = stdout(&mut host, &puts(KEY, "Authenticated", 1));
    assert!(out.contains("\"code\":\"S0003\""), "{out}");
    assert_eq!(log(&host), before);
}

#[test]
fn an_edit_without_the_chain_recomputed_is_a_broken_chain() {
    let host = world(3);
    let mut lines = lines(&host);
    lines[1] = lines[1].replacen("\"qty\":2", "\"qty\":9", 1);
    let mut host = with_lines(host, &lines);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0002\""), "{out}");
    assert!(out.contains("\"line\":2"), "{out}");
}

#[test]
fn the_window_after_the_last_tag_is_at_most_n_records() {
    // 66 records: a tag after the 64th (line 65), then two more (lines 66
    // and 67), then the tag at close (line 68).
    let host = world(66);
    let lines = lines(&host);
    assert_eq!(lines.len(), 68);
    assert!(lines[64].contains("\"op\":\"tag\""), "{}", lines[64]);
    assert!(lines[67].contains("\"op\":\"tag\""), "{}", lines[67]);

    // A crash before the close tag leaves two records no tag covers. An edit
    // there, with its hash recomputed, is not detected: that is the window.
    let open_tail = lines[..67].to_vec();
    let edited = forged(&open_tail, 66, &|b| {
        b.replacen("\"qty\":66", "\"qty\":99", 1)
    });
    let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"records\":66"), "the tail is read: {out}");

    // An edit before the tag at line 65 is caught there, wherever the log is
    // cut after it.
    let cut = lines[..65].to_vec();
    let edited = forged(&cut, 63, &|b| b.replacen("\"qty\":64", "\"qty\":99", 1));
    let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0003\""), "{out}");
    assert!(out.contains("\"line\":65"), "{out}");
}

#[test]
fn a_raised_label_in_the_file_reads_as_corrupt() {
    let host = world(3);
    let lines = lines(&host);
    // The class is raised and the chain rebuilt: the label check comes first,
    // so the file is corrupt at record 1, not a tag mismatch at the end.
    for class in ["secret", "confidential"] {
        let edited = forged(&lines, 0, &|b| {
            b.replacen("\"class\":\"public\"", &format!("\"class\":\"{class}\""), 1)
        });
        let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
        let out = stdout(&mut host, &describe(KEY));
        assert!(out.contains("\"code\":\"S0002\""), "{class}: {out}");
        assert!(out.contains("\"line\":1"), "{class}: {out}");
        assert!(out.contains("above public"), "{class}: {out}");
    }
}

#[test]
fn the_store_key_never_reaches_the_directory() {
    let host = world(3);
    let log = log(&host);
    let hex: String = "store key".bytes().map(|b| format!("{b:02x}")).collect();
    assert!(!log.contains("store key"), "{log}");
    assert!(!log.contains(&hex), "{log}");
    let tag = log.lines().last().expect("a tag");
    assert!(tag.contains("\"op\":\"tag\""), "{tag}");
}

#[test]
fn the_mode_asked_for_must_be_the_mode_the_store_has() {
    // Authenticated asked of a Sealed store, and Sealed (the default of
    // `open`) of an Authenticated one, are `S0033`, and write nothing.
    let mut sealed = FakeHost::new().with_dir("data").with_dir("cp");
    assert_eq!(stdout(&mut sealed, &puts(KEY, "Sealed", 2)), "done\n");
    let before = log(&sealed);
    let out = stdout(&mut sealed, &puts(KEY, "Authenticated", 1));
    assert!(out.contains("\"code\":\"S0033\""), "{out}");
    assert_eq!(log(&sealed), before);

    let mut auth = world(2);
    let before = log(&auth);
    let out = stdout(&mut auth, &puts(KEY, "Sealed", 1));
    assert!(out.contains("\"code\":\"S0033\""), "{out}");
    assert_eq!(log(&auth), before);
}

#[test]
fn a_record_that_changes_the_mode_inside_the_log_is_refused() {
    let host = world(3);
    let lines = lines(&host);
    let edited = forged(&lines, 1, &|b| {
        b.replacen("\"mode\":\"authenticated\"", "\"mode\":\"sealed\"", 1)
    });
    let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0033\""), "{out}");
    assert!(out.contains("\"line\":2"), "{out}");
}

#[test]
fn an_authenticated_store_is_protected_by_a_checkpoint_like_any_new_store() {
    // ADR 0053, ADR 0055: a plaintext store has a signed checkpoint too, so
    // cutting the log at a record boundary (which no tag can show) is refused
    // with `S0010`, and nothing is written.
    let mut host = world(2);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"rollback_protection\":true"), "{out}");
    assert!(out.contains("\"mode\":\"authenticated\""), "{out}");
    assert!(
        host.file("cp/checkpoint").is_some(),
        "the checkpoint is kept"
    );

    let all = lines(&host);
    assert_eq!(all.len(), 3, "two records and the closing tag");
    let mut cut = with_lines(host, &all[..2]);
    let before = log(&cut);
    let out = stdout(&mut cut, &puts(KEY, "Authenticated", 1));
    assert!(out.contains("\"code\":\"S0010\""), "{out}");
    assert_eq!(log(&cut), before, "nothing is written");
}
