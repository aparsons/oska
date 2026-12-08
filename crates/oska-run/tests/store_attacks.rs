// SPDX-License-Identifier: Apache-2.0
//! The attacks on `std.store` (#853, spec #842, ADR 0040): one test for each
//! way to tamper with the files, each rejected on open with its own error,
//! and one crash sweep over `put`, `delete` and `snapshot` that recovers to
//! a prefix of the acknowledged writes at every boundary.
//!
//! The other store tests (`store_log`, `store_sealed`, `store_labels`,
//! `store_snapshot`) test each feature and check one attack beside it. This
//! file is the matrix: an attacker who can edit the files, but has no key,
//! against every protection. The tests run on the interpreter only; the
//! feature tests already run the store natively and compare.
//!
//! The key property is that removing a protection makes its test fail. It
//! was checked by hand for each protection: break it in
//! `crates/oska-check/src/std/store.osk`, run
//! `cargo test -p oska-run --test store_attacks`, see the named test fail,
//! restore. The results:
//!
//! | Protection in `store.osk` | Mutation | Test that failed (observed) |
//! | --- | --- | --- |
//! | record hash | the `hash(body)` check in `replay` removed | `a_flipped_byte_is_rejected_by_the_record_hash` |
//! | hash chain link | the `prev` check removed | `a_record_spliced_in_from_another_history_breaks_the_chain` |
//! | sequence number | the `seq` check removed | `a_dropped_record_...`, `a_swapped_pair_...` |
//! | seal authentication | a record that does not open is taken as a no-op | `a_wrong_key_...`, `a_lowered_label_...` |
//! | key in the seal | `derive` ignores the store key | `a_wrong_key_is_rejected_on_open_and_shows_nothing` |
//! | label in the seal's authenticated data | the label cut out of the data, in `seal` and `unseal` | `a_lowered_label_in_the_file_is_rejected_by_the_seal` |
//! | snapshot link | `parts.at(0) != snap.head` removed | `a_snapshot_from_another_history_is_rejected_by_its_link` |
//! | snapshot hash | the snapshot's hash check removed | `a_damaged_snapshot_is_rejected_when_...` |
//! | log starts after the snapshot | `first > ends` check removed | `an_old_snapshot_put_back_is_rejected` |
//! | fsync before acknowledging | the log's `sync` in `commit` removed | the crash sweep |
//! | data sync before rename | the temporary snapshot's `sync` removed | the crash sweep |
//! | snapshot durable before the log is trimmed | the trim moved before the snapshot | the crash sweep |
//! | log rewrite's data sync | the `sync` in `rewrite` removed | the crash sweep |
//!
//! Not caught: removing only the directory `sync` after the snapshot's
//! rename. The trim's own directory sync then makes both renames durable,
//! and `CrashHost` keeps unsynced name changes in order, so no crash shows
//! the trim without the snapshot (`formal/tla/store-log.md`).
//!
//! A dropped and a swapped record give the same reason (the sequence number
//! is not the next one), since a log cannot tell them apart at the first
//! bad line; the two tests differ in the line. A wrong key and a changed
//! seal likewise share a reason (an AEAD cannot tell them apart).
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{run, CrashHost, FakeHost, Tears};
use std::sync::OnceLock;

const KEY: &str = "Secret.new(\"attack key\".to_bytes())";
const WRONG_KEY: &str = "Secret.new(\"another key\".to_bytes())";

const CAPABILITY: &str = r#"fn capability(fs: Fs) -> Option<store.CheckpointCapability> {
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}

"#;

const CP: &str = r#"    let cp = match capability(fs) {
        Some(c) => c
        None => {
            return Ok(())
        }
    }
"#;

/// `main` with `io`, `read` and `dir` on `/data`, `key` (the expression
/// given) and an untrusted codec; `body` runs inside it.
///
/// The checkpoint capability `cp` costs an Ed25519 key derivation in the
/// interpreter each time a program runs, so it is made only for a body that
/// uses it (a `legacy` body does not).
fn program(key: &str, body: &str) -> String {
    let uses_cp = body.contains(", cp");
    let ed25519 = if uses_cp { "use std.ed25519\n" } else { "" };
    let capability = if uses_cp { CAPABILITY } else { "" };
    let cp = if uses_cp { CP } else { "" };
    format!(
        r#"use std.json
{ed25519}use std.store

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

fn label_text(l: Option<store.Label>) -> String {{
    match l {{
        Some(label) => {{
            if label.is_trusted() {{ "trusted" }} else {{ "untrusted" }}
        }}
        None => "none"
    }}
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    let l = label_text(rd.label(key))
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}} {{l}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
}}

{capability}fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = {key}
{cp}    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Print how the store opened, then every key `k1` to `k4`, or the error.
const SHOW_ALL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
        }
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing and run `ops`, then print "done" or the error.
fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// `body` for a store with no checkpoint: the calls that need no checkpoint
/// capability.
fn legacy(body: &str) -> String {
    body.replace(
        "store.read_protected(read, key, codec, cp)",
        "store.read(read, key, codec)",
    )
    .replace(
        "store.open(read, dir, key, codec, cp, ",
        "store.open_unprotected(read, dir, key, codec, ",
    )
}

/// A store with one record, `k0`, and no checkpoint, as one made before
/// checkpoints is. The crash sweep runs on it: every commit of a protected
/// store signs and every open verifies, some 0.3 s each in the interpreter,
/// and the sweep opens the store after every crash. What it checks does not
/// depend on the checkpoint, which has its own tests in `store_checkpoint.rs`.
/// `k0` is not one of the keys that `SHOW_ALL` prints.
fn old_world() -> FakeHost {
    let mut built = world();
    assert_eq!(
        printed(&mut built, KEY, &writing(&put("k0", 0))),
        "done\n",
        "building the old store"
    );
    let log = built.file("data/log").expect("log").to_string();
    world().with_file("data/log", &log)
}

/// Run `body` under `key` on `host`, and what it printed.
fn printed(host: &mut FakeHost, key: &str, body: &str) -> String {
    let out = run(&program(key, body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn lines_of(host: &FakeHost, path: &str) -> Vec<String> {
    host.file(path)
        .unwrap_or_else(|| panic!("{path} is missing"))
        .lines()
        .map(str::to_string)
        .collect()
}

fn flip(text: &str) -> String {
    let (head, last) = text.split_at(text.len() - 1);
    format!("{head}{}", if last == "0" { "1" } else { "0" })
}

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

/// A line with its body changed and its hash made to match: what an
/// attacker without the key can do.
fn rehash(body: &str) -> String {
    format!("{} {body}", sha256_hex(body))
}

fn body_of(line: &str) -> &str {
    line.split_once(' ').expect("hash and body").1
}

fn join(lines: &[String]) -> String {
    format!("{}\n", lines.join("\n"))
}

// ---- the files an attacker starts from ---------------------------------------------------

/// Files that honest writers left, built once for all the tests.
struct Files {
    /// Four puts: four records.
    log: Vec<String>,
    /// The same keys with other values: another history under the same key.
    other_log: Vec<String>,
    /// Three puts, a snapshot (at 3), a fourth put: the log holds records 3
    /// and 4.
    trimmed_log: String,
    snapshot: String,
    /// A snapshot at 3 of `other_log`'s history.
    other_snapshot: String,
    /// The same, then a second snapshot (at 4): the log holds record 4.
    newer_log: String,
    /// The marker and the checkpoint (at 4) that `log`'s writer left.
    marker: String,
    checkpoint: String,
}

fn three(base: i64) -> String {
    format!(
        "{}{}{}",
        put("k1", base + 1),
        put("k2", base + 2),
        put("k3", base + 3)
    )
}

/// A fresh world after `ops`.
fn built(ops: &str) -> FakeHost {
    let mut host = world();
    assert_eq!(printed(&mut host, KEY, &writing(ops)), "done\n");
    host
}

fn files() -> &'static Files {
    static FILES: OnceLock<Files> = OnceLock::new();
    FILES.get_or_init(|| {
        let plain = built(&format!("{}{}", three(0), put("k4", 4)));
        let other = built(&format!("{}{}", three(10), put("k4", 14)));
        let other_first = built(&format!("{}{SNAPSHOT}", three(10)));
        let mut snapped = built(&format!("{}{SNAPSHOT}{}", three(0), put("k4", 4)));
        let trimmed_log = snapped.file("data/log").expect("log").to_string();
        let snapshot = snapped.file("data/snapshot").expect("snapshot").to_string();
        assert_eq!(printed(&mut snapped, KEY, &writing(SNAPSHOT)), "done\n");
        assert_eq!(lines_of(&snapped, "data/log").len(), 1);
        Files {
            log: lines_of(&plain, "data/log"),
            other_log: lines_of(&other, "data/log"),
            trimmed_log,
            snapshot,
            other_snapshot: other_first
                .file("data/snapshot")
                .expect("snapshot")
                .to_string(),
            newer_log: snapped.file("data/log").expect("log").to_string(),
            marker: plain.file("data/protected").expect("marker").to_string(),
            checkpoint: plain.file("cp/checkpoint").expect("checkpoint").to_string(),
        }
    })
}

/// What opening a store whose files are `with` prints, under `key`.
fn open_with(key: &str, with: &[(&str, &str)]) -> String {
    let f = files();
    let mut host = world()
        .with_file("data/protected", &f.marker)
        .with_file("cp/checkpoint", &f.checkpoint);
    for (path, text) in with {
        host = host.with_file(&format!("data/{path}"), text);
    }
    printed(&mut host, key, SHOW_ALL)
}

fn opens_log(key: &str, lines: &[String]) -> String {
    open_with(key, &[("log", &join(lines))])
}

// ---- one distinct message for each attack --------------------------------------------------

const FLIP: &str = "store: corrupt log: line 2: the hash does not match the record";
const DROP: &str = "store: corrupt log: line 2: the sequence number is not the next one";
const SWAP: &str = "store: corrupt log: line 3: the sequence number is not the next one";
const SPLICE: &str = "store: corrupt log: line 2: the record does not follow the one before";
const LABEL: &str = "store: corrupt log: line 4: the record does not open: the key is wrong or the seal was changed";
const KEY_WRONG: &str = "store: corrupt log: line 1: the record does not open: the key is wrong or the seal was changed";
/// The snapshot is many lines; the last of its four (a first line, then
/// one for each of three records) is the one that is damaged.
const SNAP_DAMAGED: &str = "store: corrupt snapshot: line 4: the hash does not match the snapshot";
const SNAP_OTHER: &str =
    "store: corrupt log: line 1: the record is not the one the snapshot ends at";
const SNAP_OLD: &str = "store: corrupt log: line 1: the log starts at record 4, after the record 3 that the snapshot ends at";

/// Every attack, with the message it must get.
const ATTACKS: [&str; 9] = [
    FLIP,
    DROP,
    SWAP,
    SPLICE,
    LABEL,
    KEY_WRONG,
    SNAP_DAMAGED,
    SNAP_OTHER,
    SNAP_OLD,
];

#[test]
fn every_attack_has_its_own_message() {
    let mut seen = ATTACKS.to_vec();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), ATTACKS.len(), "two attacks share a message");
}

#[test]
fn the_untouched_files_open_and_read_back() {
    let f = files();
    let out = opens_log(KEY, &f.log);
    assert_eq!(
        out,
        "opened: log\nk1=1 untrusted\nk2=2 untrusted\nk3=3 untrusted\nk4=4 untrusted\n"
    );
    let out = open_with(KEY, &[("log", &f.trimmed_log), ("snapshot", &f.snapshot)]);
    assert_eq!(
        out,
        "opened: snapshot\nk1=1 untrusted\nk2=2 untrusted\nk3=3 untrusted\nk4=4 untrusted\n"
    );
}

/// The open failed with exactly `message` and showed no record.
fn assert_rejected(out: &str, message: &str) {
    assert_eq!(out, format!("{message}\n"), "{out}");
    assert!(!out.contains("k1=") && !out.contains("opened:"), "{out}");
}

#[test]
fn a_flipped_byte_is_rejected_by_the_record_hash() {
    let mut lines = files().log.clone();
    lines[1] = flip(&lines[1]);
    assert_rejected(&opens_log(KEY, &lines), FLIP);
}

#[test]
fn a_dropped_record_is_rejected_by_the_sequence_number() {
    let mut lines = files().log.clone();
    lines.remove(1);
    assert_rejected(&opens_log(KEY, &lines), DROP);
}

#[test]
fn a_swapped_pair_of_records_is_rejected_by_the_sequence_number() {
    let mut lines = files().log.clone();
    lines.swap(2, 3);
    assert_rejected(&opens_log(KEY, &lines), SWAP);
}

#[test]
fn a_record_spliced_in_from_another_history_breaks_the_chain() {
    // Record 2 of a log that the same key sealed, with a right hash, a right
    // sequence number and a seal that opens on its own header: only its link
    // to the record before is wrong.
    let f = files();
    let mut lines = f.log.clone();
    lines[1] = f.other_log[1].clone();
    assert_rejected(&opens_log(KEY, &lines), SPLICE);
}

#[test]
fn a_lowered_label_in_the_file_is_rejected_by_the_seal() {
    // Trust `untrusted` made `trusted` in the clear header, with the line's
    // hash made to match. Only the seal's authenticated data holds it.
    let mut lines = files().log.clone();
    let body = body_of(&lines[3]).to_string();
    assert!(body.contains("\"trust\":\"untrusted\""), "{body}");
    lines[3] = rehash(&body.replace("\"trust\":\"untrusted\"", "\"trust\":\"trusted\""));
    assert_rejected(&opens_log(KEY, &lines), LABEL);
}

#[test]
fn a_wrong_key_is_rejected_on_open_and_shows_nothing() {
    assert_rejected(&opens_log(WRONG_KEY, &files().log), KEY_WRONG);
}

#[test]
fn a_damaged_snapshot_is_rejected_when_the_log_no_longer_has_the_front() {
    let f = files();
    let bad = flip(f.snapshot.trim_end());
    let out = open_with(
        KEY,
        &[("log", &f.trimmed_log), ("snapshot", &format!("{bad}\n"))],
    );
    assert_rejected(&out, SNAP_DAMAGED);
}

#[test]
fn a_snapshot_from_another_history_is_rejected_by_its_link() {
    // It is sealed under the same key and its own header, and it ends at
    // record 3: only its link to the log's record 3 is wrong.
    let f = files();
    let out = open_with(
        KEY,
        &[("log", &f.trimmed_log), ("snapshot", &f.other_snapshot)],
    );
    assert_rejected(&out, SNAP_OTHER);
}

#[test]
fn an_old_snapshot_put_back_is_rejected() {
    let f = files();
    let out = open_with(KEY, &[("log", &f.newer_log), ("snapshot", &f.snapshot)]);
    assert_rejected(&out, SNAP_OLD);
}

// ---- crash: put, delete and snapshot -----------------------------------------------------

/// What the store holds after the first `n` acknowledged writes of the
/// crash program.
fn state_after(n: usize) -> String {
    let states = [
        "k1=-\nk2=-\nk3=-\nk4=-\n",
        "k1=1\nk2=-\nk3=-\nk4=-\n",
        "k1=1\nk2=2\nk3=-\nk4=-\n",
        "k1=-\nk2=2\nk3=-\nk4=-\n",
        "k1=-\nk2=2\nk3=3\nk4=-\n",
    ];
    states[n].to_string()
}

/// Two puts, a delete, a snapshot and a put, each write acknowledged by a
/// printed line once it returned.
fn crash_program() -> String {
    let ops = r#"        let _ = st.put("k1", Item(name: "a", qty: 1))
        let _ = io.println("ack 1")
        let _ = st.put("k2", Item(name: "b", qty: 2))
        let _ = io.println("ack 2")
        let _ = st.delete("k1")
        let _ = io.println("ack 3")
        let _ = st.snapshot()
        let _ = io.println("snapshot")
        let _ = st.put("k3", Item(name: "c", qty: 3))
        let _ = io.println("ack 4")"#;
    program(KEY, &legacy(&writing(ops)))
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// Recover from `fs`: open for writing, then read. What the read printed,
/// without the `opened` line and the labels, and that line.
fn recovered(fs: FakeHost) -> (String, String) {
    let mut host = fs;
    // The open and the read are one program: it is checked once.
    let both = run(
        &program(KEY, &legacy(&format!("{}\n{SHOW_ALL}", writing("")))),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(both.exit_code, 0, "{both:#?}");
    let (open, shown) = both.stdout.split_once('\n').expect("the open's line");
    assert_eq!(open, "done", "recovery open: {both:#?}");
    let (opened, rest) = shown.split_once('\n').expect("opened line");
    let rest = rest
        .lines()
        .map(|l| l.trim_end_matches(" untrusted"))
        .map(|l| format!("{l}\n"))
        .collect();
    (rest, opened.to_string())
}

#[test]
fn a_crash_sweep_over_put_delete_and_snapshot_recovers_to_a_prefix() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout.lines().count(), 6, "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut from_snapshot = 0;
    let mut trimmed = 0;
    // Recovery depends only on the files: crash points that leave the same
    // ones are recovered once.
    let mut recoveries = std::collections::HashMap::new();
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let n = acked(&crash.printed);
        let fs = FakeHost::from_world(crash.fs.world());
        let files = (fs.files_under("data"), fs.files_under("cp"));
        let (state, opened) = recoveries
            .entry(files)
            .or_insert_with(|| recovered(fs))
            .clone();
        let allowed: Vec<String> = (n..=4).map(state_after).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}",
            crash.describe()
        );
        // A crash never leaves a bad snapshot: its rename waits for the sync
        // of its data, so the fallback never has to run.
        assert!(
            !opened.contains("damaged"),
            "after {}: {opened}",
            crash.describe()
        );
        if opened == "opened: snapshot" {
            from_snapshot += 1;
        }
        // The log's front is dropped only once a snapshot is there to take
        // over.
        let log = crash.fs.file("data/log").unwrap_or("");
        let first_line = log.split_once('\n').map(|(line, _)| line);
        if first_line.is_some_and(|line| !line.contains("\"seq\":1,")) {
            trimmed += 1;
            assert!(
                crash.fs.file("data/snapshot").is_some(),
                "after {}: the log's front is gone and no snapshot is",
                crash.describe()
            );
        }
    });
    assert!(crashes > 20, "every step has crashes: {crashes}");
    assert!(
        from_snapshot > 0,
        "some crash recovers through the snapshot"
    );
    assert!(trimmed > 0, "some crash falls after the log was trimmed");
}
