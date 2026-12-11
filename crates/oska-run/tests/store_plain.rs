// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s Plain mode (#1103, spec #1072, ADR 0055): records are
//! written in the clear, with no key and no tags. The hash chain and the
//! signed checkpoint are the only protection: a cut or an older copy is
//! refused while the checkpoint is there, and a label raised in the file
//! reads as corrupt. An edit with the chain rebuilt is not found; the guide
//! says so. The programs are Oska programs; each also runs natively on Linux
//! and must print the same (`common/mod.rs`). What `describe` prints is the
//! golden file `tests/golden/store_plain.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_plain`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::path::Path;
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

/// The three files of a store, built once: every commit signs, which is slow
/// in the interpreter, so each store is built by one session (the lock is
/// held while it builds, so parallel tests never build the same one twice)
/// and the files are copied into a fresh host for every test.
fn copied(
    cache: &Mutex<Option<[String; 3]>>,
    build: impl FnOnce(&mut FakeHost) -> String,
) -> FakeHost {
    let mut slot = cache.lock().expect("the cache");
    let [log, marker, checkpoint] = slot
        .get_or_insert_with(|| {
            let mut host = FakeHost::new().with_dir("data").with_dir("cp");
            assert_eq!(build(&mut host), "done\n");
            [
                host.file("data/log").expect("the log").to_string(),
                host.file("data/protected").expect("the marker").to_string(),
                host.file("cp/checkpoint")
                    .expect("the checkpoint")
                    .to_string(),
            ]
        })
        .clone();
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", &log)
        .with_file("data/protected", &marker)
        .with_file("cp/checkpoint", &checkpoint)
}

/// A Plain store of three records with its checkpoint. Tests that need a
/// shorter log cut this one: its first records are the same chain.
fn world() -> FakeHost {
    static BUILT: Mutex<Option<[String; 3]>> = Mutex::new(None);
    copied(&BUILT, |host| stdout(host, &puts(KEY, "Plain", 3)))
}

/// A Sealed store of one record, for the test of a mode that is not the
/// store's.
fn sealed_world() -> FakeHost {
    static BUILT: Mutex<Option<[String; 3]>> = Mutex::new(None);
    copied(&BUILT, |host| stdout(host, &puts(KEY, "Sealed", 1)))
}

/// The log's own hash, through the Oska program that computes it. Each text
/// is hashed once: the answers are kept, as the tests forge the same lines.
fn sha256_hex(text: &str) -> String {
    static HASHED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    if let Some((_, hex)) = HASHED
        .lock()
        .expect("the cache")
        .iter()
        .find(|(t, _)| t == text)
    {
        return hex.clone();
    }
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
    let hex = out.stdout.trim().to_string();
    HASHED
        .lock()
        .expect("the cache")
        .push((text.to_string(), hex.clone()));
    hex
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
fn records_are_in_the_clear_and_no_tag_closes_the_session() {
    let mut host = world();
    let lines = lines(&host);
    assert_eq!(lines.len(), 3, "three records and no tag");
    for (i, line) in lines.iter().enumerate() {
        assert!(line.contains("\"mode\":\"plain\""), "{line}");
        assert!(line.contains(&format!("\"qty\":{}", i + 1)), "{line}");
        assert!(!line.contains("\"op\":\"tag\""), "{line}");
    }
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"mode\":\"plain\""), "{out}");
    assert!(out.contains("\"records\":3"), "{out}");
}

#[test]
fn a_store_reads_back_and_a_second_session_writes_on() {
    let mut host = world();
    assert_eq!(stdout(&mut host, &reads(KEY, "Plain")), "2\n");
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"records\":2"), "{out}");
    assert_eq!(lines(&host).len(), 4, "the delete is one record, no tag");
}

#[test]
fn a_snapshot_round_trips_and_is_sealed_under_the_store_key() {
    let mut host = world();
    let snapshot = program(
        KEY,
        "    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.Plain, |s: store.Store<Item>| {\n        var st = s\n        let _ = st.snapshot()\n        \"done\"\n    })\n    match r {\n        Ok(text) => io.println(text)?\n        Err(e) => io.println(json.encode(e.to_json()))?\n    }",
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
        stdout(&mut host, &reads(KEY, "Plain")),
        "2\n",
        "the store reads back through its snapshot"
    );
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"records\":2"), "{out}");
    assert!(out.contains("\"mode\":\"plain\""), "{out}");
}

#[test]
fn a_plain_store_has_no_key_and_the_key_never_reaches_the_directory() {
    let mut host = world();
    let log = log(&host);
    let hex: String = "store key".bytes().map(|b| format!("{b:02x}")).collect();
    assert!(!log.contains("store key") && !log.contains(&hex), "{log}");
    // Nothing is keyed, so another key reads the same store.
    let out = stdout(&mut host, &describe(WRONG_KEY));
    assert!(out.contains("\"records\":3"), "{out}");
}

#[test]
fn a_raised_label_in_the_file_reads_as_corrupt() {
    let host = world();
    let lines = lines(&host);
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
    // A label that is not a classification at all is corrupt too.
    let edited = forged(&lines, 1, &|b| {
        b.replacen("\"class\":\"public\"", "\"class\":\"nope\"", 1)
    });
    let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0002\""), "{out}");
    assert!(out.contains("\"line\":2"), "{out}");
}

#[test]
fn a_cut_with_the_checkpoint_in_place_is_refused_and_nothing_is_written() {
    let mut host = world();
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"rollback_protection\":true"), "{out}");
    assert!(host.file("cp/checkpoint").is_some());
    let all = lines(&host);
    // Cut at a record boundary: the chain is whole and no tag exists to miss.
    let mut cut = with_lines(host, &all[..2]);
    let before = log(&cut);
    let out = stdout(&mut cut, &puts(KEY, "Plain", 1));
    assert!(out.contains("\"code\":\"S0010\""), "{out}");
    assert_eq!(log(&cut), before, "nothing is written");
}

#[test]
fn a_rolled_back_copy_is_refused_while_the_checkpoint_is_newer() {
    // The log of a store of 1 record is put under the checkpoint of one of 3.
    let old = lines(&world())[..1].to_vec();
    let mut host = with_lines(world(), &old);
    let before = log(&host);
    let out = stdout(&mut host, &puts(KEY, "Plain", 1));
    assert!(out.contains("\"code\":\"S0010\""), "{out}");
    assert_eq!(log(&host), before, "nothing is written");
}

#[test]
fn a_cut_without_its_checkpoint_is_refused_too() {
    let host = world();
    let all = lines(&host);
    let cut = format!("{}\n", all[..2].join("\n"));
    // The checkpoint file is deleted along with the cut.
    let mut no_checkpoint = FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", &cut)
        .with_file(
            "data/protected",
            host.file("data/protected").expect("marker"),
        );
    let before = log(&no_checkpoint);
    let out = stdout(&mut no_checkpoint, &puts(KEY, "Plain", 1));
    assert!(out.contains("\"code\":\"S0010\""), "{out}");
    assert_eq!(log(&no_checkpoint), before, "nothing is written");
    // The marker is deleted too: a store with no checkpoint is an older
    // store, which `open` refuses to write on.
    let mut no_marker = FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", &cut);
    let before = log(&no_marker);
    let out = stdout(&mut no_marker, &puts(KEY, "Plain", 1));
    assert!(out.contains("\"code\":\"S0010\""), "{out}");
    assert_eq!(log(&no_marker), before, "nothing is written");
}

#[test]
fn an_edit_with_the_chain_rebuilt_is_read_and_only_the_checkpoint_refuses_it() {
    // Plain protects against accidents, and against rollback only up to the
    // last checkpoint: a read does not consult the checkpoint, so an edit
    // with its chain rebuilt is read as written. A store opened with its
    // checkpoint capability finds that the head differs.
    let host = world();
    let lines = lines(&host);
    let edited = forged(&lines, 1, &|b| b.replacen("\"qty\":2", "\"qty\":9", 1));
    let mut host = with_lines(host, &edited);
    let out = stdout(&mut host, &describe(KEY));
    assert!(
        out.contains("\"records\":3"),
        "read without a checkpoint: {out}"
    );
    let before = log(&host);
    let out = stdout(&mut host, &puts(KEY, "Plain", 1));
    assert!(out.contains("\"code\":\"S0010\""), "{out}");
    assert_eq!(log(&host), before, "nothing is written");
    let guide = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guide/store.md"),
    )
    .expect("the guide");
    assert!(
        guide.contains(
            "protects against accidents, and against rollback only up to the last checkpoint"
        ),
        "the guide states what Plain protects"
    );
}

#[test]
fn an_edit_without_the_chain_recomputed_is_a_broken_chain() {
    let host = world();
    let mut lines = lines(&host);
    lines[1] = lines[1].replacen("\"qty\":2", "\"qty\":9", 1);
    let mut host = with_lines(host, &lines);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0002\""), "{out}");
    assert!(out.contains("\"line\":2"), "{out}");
}

#[test]
fn the_mode_asked_for_must_be_the_mode_the_store_has() {
    let mut sealed = sealed_world();
    let before = log(&sealed);
    let out = stdout(&mut sealed, &puts(KEY, "Plain", 1));
    assert!(out.contains("\"code\":\"S0033\""), "{out}");
    assert_eq!(log(&sealed), before);

    let mut plain = world();
    let before = log(&plain);
    for mode in ["Sealed", "Authenticated"] {
        let out = stdout(&mut plain, &puts(KEY, mode, 1));
        assert!(out.contains("\"code\":\"S0033\""), "{mode}: {out}");
    }
    assert_eq!(log(&plain), before);
}

#[test]
fn a_record_that_changes_the_mode_inside_the_log_is_refused() {
    let host = world();
    let lines = lines(&host);
    let edited = forged(&lines, 1, &|b| {
        b.replacen("\"mode\":\"plain\"", "\"mode\":\"authenticated\"", 1)
    });
    let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
    let out = stdout(&mut host, &describe(KEY));
    assert!(out.contains("\"code\":\"S0033\""), "{out}");
    assert!(out.contains("\"line\":2"), "{out}");
}

#[test]
fn describe_prints_as_the_golden_file_says() {
    let mut out = String::new();
    out.push_str("== a plain store\n");
    out.push_str(&stdout(&mut world(), &describe(KEY)));
    out.push_str("\n== a cut store\n");
    let host = world();
    let all = lines(&host);
    out.push_str(&stdout(
        &mut with_lines(host, &all[..2]),
        &puts(KEY, "Plain", 1),
    ));
    out.push_str("\n== a raised label\n");
    let edited = forged(&all, 0, &|b| {
        b.replacen("\"class\":\"public\"", "\"class\":\"secret\"", 1)
    });
    let mut host = with_lines(FakeHost::new().with_dir("data").with_dir("cp"), &edited);
    out.push_str(&stdout(&mut host, &describe(KEY)));
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_plain.txt");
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
