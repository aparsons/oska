// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s merge of closed segments (#1097, spec #1045, ADR 0054):
//! `Store.merge` replaces the closed segments by one that holds only the live
//! records, each run of dropped records left as one sealed skip line that
//! names the hash at its end, so the chain, the sequence numbers and the
//! signed checkpoint hold as before. The order is the snapshot's (write
//! `merge.tmp`, sync, rename, sync the directory, remove the other inputs
//! oldest first), and a crash at any step leaves a store that opens with
//! every live record. A merge never mixes labels in one block. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and must
//! print the same (`common/mod.rs`), and the crash sweeps run on the
//! interpreter over `oska_run::CrashHost`.
//!
//! Signing is slow in the interpreter, so the crash sweeps run on a store
//! made before checkpoints (`fixtures/store_v0_log`: five records, key
//! "hardening key"), as `store_segments.rs` does; the protected attacks share
//! one store that is built once.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = {KEY}
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let trusted = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in ["k1", "k2", "k3", "k4", "k5", "k6"] {{
                show(io, rd, name)?
            }}
            let n = rd.len()
            io.println("len {{n}}")?
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn read_old() -> String {
    show_all("store.read(read, key, codec)")
}

fn read_large() -> String {
    show_all("store.read_large(read, key, codec)")
}

fn read_protected() -> String {
    show_all("store.read_protected(read, key, codec, cp)")
}

fn writing_with(codec: &str, ops: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, {codec}, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn writing(ops: &str) -> String {
    writing_with("codec", ops)
}

fn writing_large(ops: &str) -> String {
    format!(
        r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn writing_protected(ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

fn delete(key: &str) -> String {
    format!("        let _ = st.delete(\"{key}\")\n")
}

const TINY: &str = "        st.segment_after(1)\n";
const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

/// Merge and print what the merge reports: its counts, then one line for
/// each block.
const MERGE: &str = r#"        match st.merge() {
            Ok(m) => {
                let s = m.segments
                let k = m.kept
                let d = m.dropped
                let _ = io.println("merged {s} {k} {d}")
                for b in m.blocks {
                    let f = b.first
                    let l = b.last
                    let t = if b.label.is_trusted() { "trusted" } else { "untrusted" }
                    let _ = io.println("block {f} {l} {t}")
                }
            }
            Err(e) => {
                let code = e.code()
                let _ = io.println("merge {code}")
            }
        }
"#;

const VERIFY: &str = r#"    match store.verify(read, key) {
        Ok(r) => {
            let code = r.code
            if r.ok {
                io.println("verify ok")?
            } else {
                io.println("verify {code}")?
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("verify {code}")?
        }
    }"#;

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// Five records of format 1 in one `log` file: `k1` is 3 and `k3` is 4.
fn old_world() -> FakeHost {
    world().with_file("data/log", include_str!("fixtures/store_v0_log/log"))
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

fn segments(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("log"))
        .collect()
}

fn lines(host: &FakeHost, name: &str) -> Vec<String> {
    host.file(&format!("data/{name}"))
        .unwrap_or_else(|| panic!("data/{name} is missing"))
        .lines()
        .map(str::to_string)
        .collect()
}

fn without(host: &FakeHost, gone: &[&str]) -> FakeHost {
    let mut out = world();
    for dir in ["data", "cp"] {
        for (file, text) in host.files_under(dir) {
            if !gone
                .iter()
                .any(|g| format!("{dir}/{file}") == format!("data/{g}"))
            {
                out = out.with_file(&format!("{dir}/{file}"), &text);
            }
        }
    }
    out
}

fn without_lock(host: &FakeHost) -> BTreeMap<String, String> {
    let mut files = host.files_under("data");
    files.remove(".oska-lock");
    files
}

fn is_skip(line: &str) -> bool {
    line.contains("\"skip\":")
}

const FIRST_SEGMENT: &str = "log";
const SEG_6: &str = "log.000000000006";
const SEG_7: &str = "log.000000000007";
const SEG_8: &str = "log.000000000008";
const SEG_9: &str = "log.000000000009";
const SEG_10: &str = "log.000000000010";

/// The old store (`k1=3`, `k3=4`, five records), then with a segment limit of
/// one byte: `k4=10`, `k5=11`, `k4=12`, `k4=13`, `k2=14`. Each record after
/// the fifth is a segment of its own. Built once.
fn segmented() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{TINY}{}{}{}{}{}",
            put("k4", 10),
            put("k5", 11),
            put("k4", 12),
            put("k4", 13),
            put("k2", 14)
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

const SEGMENTED_STATE: &str = "k1=3\nk2=14\nk3=4\nk4=13\nk5=11\nk6=-\nlen 5\n";

/// `segmented()` after a merge, built once: the closed segments `log` and
/// `log.6` to `log.9` are one `log`, and the active one is `log.10`.
fn merged() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = segmented();
        let out = stdout(&mut host, &writing(MERGE));
        assert!(out.starts_with("merged 5 "), "{out}");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

// ---- what a merge does -----------------------------------------------------------------

#[test]
fn a_merge_keeps_the_live_records_and_leaves_skip_lines_for_the_rest() {
    let mut host = segmented();
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8, SEG_9, SEG_10],
        "the writer closed a segment before each record after the fifth"
    );
    let out = stdout(&mut host, &writing(MERGE));
    // The run held the five closed segments.
    assert!(out.starts_with("merged 5 "), "{out}");
    assert!(out.ends_with("done\n"), "{out}");
    // One merged segment and the active one.
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_10]);
    let merged = lines(&host, FIRST_SEGMENT);
    assert!(merged.iter().any(|l| is_skip(l)), "{merged:?}");
    assert!(
        merged.len() < 5 + 4,
        "dead records are gone: {} lines",
        merged.len()
    );
    // The store reads the same, verifies, and goes on.
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    let ops = format!("{}{}", put("k1", 20), put("k6", 21));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=20\nk2=14\nk3=4\nk4=13\nk5=11\nk6=21\nlen 6\n"
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

#[test]
fn a_merge_keeps_every_live_record_as_it_was_written() {
    // The live records are copied, not sealed again: their lines are in the
    // merged segment byte for byte.
    let before = segmented();
    let after = merged();
    let kept: Vec<String> = lines(&after, FIRST_SEGMENT)
        .into_iter()
        .filter(|l| !is_skip(l))
        .collect();
    let mut all = Vec::new();
    for name in [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8, SEG_9] {
        all.extend(lines(&before, name));
    }
    for line in &kept {
        assert!(
            all.contains(line),
            "a kept line that was not an input: {line}"
        );
    }
    // Dead records (the old log's, and `k4` at records 6 and 8) are not there.
    assert!(kept.len() < all.len(), "{} of {}", kept.len(), all.len());
    // The last record of the merged segment is the one before the active
    // segment's first, so the chain goes on across them.
    let active = lines(&after, SEG_10);
    assert_eq!(active.len(), 1);
}

#[test]
fn a_merge_with_nothing_to_drop_and_one_segment_changes_nothing() {
    // The active segment is never merged, and a store with no closed segment
    // has nothing to merge.
    let mut host = old_world();
    let before = without_lock(&host);
    let out = stdout(&mut host, &writing(MERGE));
    assert_eq!(out, "merged 0 0 0\ndone\n");
    assert_eq!(without_lock(&host), before);
    // After a merge, another merge finds one segment and nothing to drop.
    let mut host = merged();
    let before = without_lock(&host);
    let out = stdout(&mut host, &writing(MERGE));
    assert_eq!(out, "merged 0 0 0\ndone\n");
    assert_eq!(without_lock(&host), before);
}

#[test]
fn a_second_merge_folds_the_first_ones_skip_lines_into_the_new_run() {
    let mut host = merged();
    // New closed segments with records that replace the old ones, then merge
    // the merged segment and the new ones into one.
    let ops = format!(
        "{TINY}{}{}{}{}",
        put("k4", 30),
        put("k5", 31),
        put("k4", 32),
        put("k2", 33)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged "), "{out}");
    let names = segments(&host);
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0], FIRST_SEGMENT);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=33\nk3=4\nk4=32\nk5=31\nk6=-\nlen 5\n"
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

#[test]
fn a_deleted_key_is_dropped_when_nothing_before_the_run_can_bring_it_back() {
    // The run starts at record 1 and there is no snapshot: the `delete` and
    // the `put` it ended are both dropped.
    let mut host = old_world();
    let ops = format!("{TINY}{}{}{}", put("k4", 1), delete("k4"), put("k5", 2));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged 3 "), "{out}");
    let merged = lines(&host, FIRST_SEGMENT);
    assert!(
        !merged
            .iter()
            .any(|l| !is_skip(l) && l.contains("\"seq\":7,")),
        "the delete is gone"
    );
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=-\nk5=2\nk6=-\nlen 3\n"
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

#[test]
fn a_delete_is_kept_when_a_snapshot_holds_the_key() {
    // After a snapshot the run does not start at record 1, and the snapshot
    // still holds `k1`: dropping the `delete` would bring it back.
    let mut host = old_world();
    let ops = format!(
        "{TINY}{}{SNAPSHOT}{}{}{}{}",
        put("k4", 1),
        delete("k1"),
        put("k5", 2),
        put("k5", 3),
        put("k6", 4)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged "), "{out}");
    let state = "k1=-\nk2=-\nk3=4\nk4=1\nk5=3\nk6=4\nlen 4\n";
    assert_eq!(stdout(&mut host, &read_old()), state);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // A new snapshot after the merge reads the merged segments and opens.
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    assert_eq!(stdout(&mut host, &read_old()), state);
}

#[test]
fn a_store_that_reads_on_demand_goes_on_reading_after_a_merge() {
    // The offsets of the live records change in the merged segment, and the
    // writer's index of places follows.
    let mut host = segmented();
    let ops = format!(
        "{MERGE}        match st.get(\"k4\") {{\n            Some(i) => {{\n                let n = i.qty\n                let _ = io.println(\"k4 {{n}}\")\n            }}\n            None => {{}}\n        }}\n{}",
        put("k1", 50)
    );
    let out = stdout(&mut host, &writing_large(&ops));
    assert!(out.contains("k4 13\n"), "{out}");
    assert!(out.ends_with("done\n"), "{out}");
    assert_eq!(
        stdout(&mut host, &read_large()),
        "k1=50\nk2=14\nk3=4\nk4=13\nk5=11\nk6=-\nlen 5\n"
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

// ---- labels: a block holds one label ---------------------------------------------------

#[test]
fn a_merged_block_never_holds_two_labels() {
    // Records written by an untrusted codec and by a validated one (the
    // trust flag is in each record's header) alternate; some are replaced, so
    // skip lines fall between them.
    let mut host = old_world();
    let steps = [
        ("codec", "k4", 1),
        ("trusted", "k5", 2),
        ("trusted", "k6", 3),
        ("codec", "k4", 4),
        ("codec", "k2", 5),
        ("trusted", "k5", 6),
        ("codec", "k6", 7),
    ];
    for (codec, key, qty) in steps {
        let ops = format!("{TINY}{}", put(key, qty));
        assert_eq!(stdout(&mut host, &writing_with(codec, &ops)), "done\n");
    }
    let out = stdout(&mut host, &writing(MERGE));
    let blocks: Vec<(i64, i64, String)> = out
        .lines()
        .filter_map(|l| l.strip_prefix("block "))
        .map(|rest| {
            let mut parts = rest.split(' ');
            let first = parts.next().expect("first").parse().expect("number");
            let last = parts.next().expect("last").parse().expect("number");
            (first, last, parts.next().expect("trust").to_string())
        })
        .collect();
    assert!(blocks.len() >= 3, "{out}");
    // The blocks are what the merged file says, read from its headers alone.
    let mut from_file: Vec<(i64, i64, String)> = Vec::new();
    for line in lines(&host, FIRST_SEGMENT) {
        if is_skip(&line) {
            continue;
        }
        let seq: i64 = line
            .split("\"seq\":")
            .nth(1)
            .and_then(|r| r.split(',').next())
            .and_then(|n| n.parse().ok())
            .expect("seq");
        let trust = if line.contains("\"trust\":\"trusted\"") {
            "trusted"
        } else {
            "untrusted"
        };
        // Records of the old log have no label in the clear that this reads
        // differently: they are untrusted like the first codec's.
        from_file.push((seq, seq, trust.to_string()));
    }
    for (first, last, trust) in &blocks {
        let inside: Vec<_> = from_file
            .iter()
            .filter(|(s, _, _)| s >= first && s <= last)
            .collect();
        assert!(!inside.is_empty(), "an empty block {first}-{last}");
        assert!(
            inside.iter().all(|(_, _, t)| t == trust),
            "block {first}-{last} ({trust}) holds another label: {inside:?}"
        );
    }
    // No two blocks of one label touch: a block ends only at another label or
    // at a skip line, which leaves a gap in the sequence numbers.
    for pair in blocks.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(a.2 != b.2 || a.1 + 1 < b.0, "{a:?} then {b:?}\n{out}");
    }
    // Every live record is in some block.
    let in_blocks: i64 = blocks.iter().map(|(f, l, _)| l - f + 1).sum();
    assert!(in_blocks >= from_file.len() as i64, "{out}");
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

/// The steps of a merge that the crashes of a sweep fell at, by name.
#[derive(Default)]
struct SweepSteps {
    tmp_written: bool,
    tmp_synced: bool,
    rename_not_durable: bool,
    rename_durable_unsynced: bool,
    dir_synced_after_rename: bool,
    removals: HashSet<String>,
    synced_after_removal: bool,
    removed_last: Option<String>,
}

impl SweepSteps {
    fn note(&mut self, crash: &oska_run::Crash) {
        let step = crash.last_step.clone().unwrap_or_default();
        if step.starts_with("append") && step.contains("merge.tmp") {
            self.tmp_written = true;
        }
        if step.starts_with("sync file") && step.contains("merge.tmp") {
            self.tmp_synced = true;
        }
        if step.starts_with("rename") && step.contains("merge.tmp") {
            if crash.unsynced_renames > 0 && crash.renames_kept == 0 {
                self.rename_not_durable = true;
            }
            if crash.unsynced_renames > 0 && crash.renames_kept == crash.unsynced_renames {
                self.rename_durable_unsynced = true;
            }
            self.removed_last = None;
        }
        if step.starts_with("sync dir") && self.removed_last.is_none() && self.tmp_synced {
            self.dir_synced_after_rename = true;
        }
        if step.starts_with("remove_file") && step.contains("log.0000") {
            self.removals.insert(step.clone());
            self.removed_last = Some(step);
        } else if step.starts_with("sync dir") && self.removed_last.is_some() {
            self.synced_after_removal = true;
        }
    }

    /// The sweep fell at a write of `merge.tmp`, at its sync, between the
    /// rename and the directory sync (with the rename lost and with it kept),
    /// after the directory sync, and after each removal of an input, with the
    /// directory sync after one.
    fn assert_named_steps(&self, removals: usize) {
        assert!(self.tmp_written, "no crash after writing merge.tmp");
        assert!(self.tmp_synced, "no crash after syncing merge.tmp");
        assert!(
            self.rename_not_durable,
            "no crash after the rename with it lost"
        );
        assert!(
            self.rename_durable_unsynced,
            "no crash after the rename with it kept"
        );
        assert!(
            self.dir_synced_after_rename,
            "no crash after the directory sync"
        );
        assert!(
            self.removals.len() >= removals,
            "crashes after removals: {:?}",
            self.removals
        );
        assert!(
            self.synced_after_removal,
            "no crash after a removal's directory sync"
        );
    }
}

// ---- crash -----------------------------------------------------------------------------

/// What the store holds after the first `n` puts of the crash program, over
/// the old store (`k1=3`, `k3=4`).
fn state_after(n: usize) -> String {
    let puts = [("k4", 10), ("k5", 11), ("k4", 12), ("k2", 13), ("k6", 14)];
    let mut state: BTreeMap<&str, i64> = BTreeMap::from([("k1", 3), ("k3", 4)]);
    for (key, qty) in &puts[..n] {
        state.insert(key, *qty);
    }
    let mut text = String::new();
    for key in ["k1", "k2", "k3", "k4", "k5", "k6"] {
        match state.get(key) {
            Some(qty) => text.push_str(&format!("{key}={qty}\n")),
            None => text.push_str(&format!("{key}=-\n")),
        }
    }
    format!("{text}len {}\n", state.len())
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// The old store, four puts that each close the segment before them, a
/// merge, then one more put.
fn crash_program() -> String {
    let ops = r#"        st.segment_after(1)
        let _ = st.put("k4", Item(name: "k4", qty: 10))
        let _ = io.println("ack 1")
        let _ = st.put("k5", Item(name: "k5", qty: 11))
        let _ = io.println("ack 2")
        let _ = st.put("k4", Item(name: "k4", qty: 12))
        let _ = io.println("ack 3")
        let _ = st.put("k2", Item(name: "k2", qty: 13))
        let _ = io.println("ack 4")
        let _ = st.merge()
        let _ = io.println("merged")
        let _ = st.put("k6", Item(name: "k6", qty: 14))
        let _ = io.println("ack 5")"#;
    program(&writing(ops))
}

/// The state after the crash that a reader sees, then the state after a
/// writer opens it, puts one more record (`k5=99`) and the store is read,
/// then what `verify` says.
fn recovered(fs: FakeHost) -> (String, String, String) {
    let mut host = fs;
    let seen = run(&program(&read_old()), &mut host, &["prog.osk".to_string()]);
    assert_eq!(seen.exit_code, 0, "{seen:#?}");
    let ops = format!("{TINY}{}", put("k5", 99));
    let open = run(
        &program(&writing(&ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(open.stdout, "done\n", "recovery open: {open:#?}");
    let shown = run(&program(&read_old()), &mut host, &["prog.osk".to_string()]);
    assert_eq!(shown.exit_code, 0, "{shown:#?}");
    let verified = run(&program(VERIFY), &mut host, &["prog.osk".to_string()]);
    (seen.stdout, shown.stdout, verified.stdout)
}

fn with_k5(state: &str) -> String {
    let mut out = String::new();
    let mut live = 0;
    for line in state.lines() {
        if line.starts_with("len ") {
            continue;
        }
        if line.starts_with("k5=") {
            out.push_str("k5=99\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
        if !line.ends_with('-') {
            live += 1;
        }
    }
    if state.contains("k5=-") {
        live += 1;
    }
    format!("{out}len {live}\n")
}

#[test]
fn a_crash_at_each_step_of_a_merge_leaves_a_store_that_opens_with_every_live_record() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(
        acked(&out.stdout.lines().map(str::to_string).collect::<Vec<_>>()),
        5,
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut during = 0;
    let mut stale_left = 0;
    let mut steps = SweepSteps::default();
    recording.for_each_crash(Tears::Half, |crash| {
        steps.note(crash);
        let n = acked(&crash.printed);
        let merged = crash.printed.iter().any(|l| l == "merged");
        let files = crash.fs.files_under("data");
        if !seen.insert((n, merged, files.clone())) {
            return;
        }
        crashes += 1;
        if files.contains_key("merge.tmp") {
            during += 1;
        }
        // The files a crash left: after the merge's rename, inputs that the
        // merged segment holds whole.
        let names = segments(&crash.fs);
        let output = crash
            .fs
            .file("data/log")
            .is_some_and(|text| text.lines().any(is_skip));
        if output && names.len() > 2 {
            stale_left += 1;
        }
        let (seen_state, state, verified) = recovered(copy(&crash.fs));
        let allowed: Vec<String> = (n..=5).map(state_after).collect();
        assert!(
            allowed.contains(&seen_state),
            "after {}: acknowledged {n}, a reader read\n{seen_state}\nfiles: {:?}",
            crash.describe(),
            files.keys().collect::<Vec<_>>()
        );
        let allowed: Vec<String> = (n..=5).map(|j| with_k5(&state_after(j))).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}\nfiles: {:?}",
            crash.describe(),
            files.keys().collect::<Vec<_>>()
        );
        assert_eq!(verified, "verify ok\n", "after {}", crash.describe());
    });
    assert!(crashes > 25, "{crashes}");
    assert!(during > 2, "a crash with `merge.tmp` on disk: {during}");
    assert!(stale_left > 0, "a crash that left merged-away inputs");
    steps.assert_named_steps(3);
}

#[test]
fn inputs_that_a_crash_left_beside_the_merged_segment_are_ignored_and_removed_by_a_writer() {
    // The state after the merge's rename and before the removals: the merged
    // segment and every input beside it, and a `merge.tmp`.
    let before = segmented();
    let mut host = copy(&merged());
    for name in [SEG_6, SEG_7, SEG_8, SEG_9] {
        host = host.with_file(
            &format!("data/{name}"),
            before.file(&format!("data/{name}")).expect("input"),
        );
    }
    host = host.with_file("data/merge.tmp", "garbage");
    assert_eq!(segments(&host).len(), 6);
    // A reader ignores them and reads the merged segment's records.
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    assert_eq!(segments(&host).len(), 6, "a reader removes nothing");
    // A writer removes them, durably, and goes on.
    assert_eq!(stdout(&mut host, &writing(&put("k6", 60))), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_10]);
    assert!(host.file("data/merge.tmp").is_none());
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=14\nk3=4\nk4=13\nk5=11\nk6=60\nlen 6\n"
    );
    // An input that is not inside the merged segment is not ignored: this
    // one starts before the merged segment ends and runs past it.
    let long = format!(
        "{}{}",
        before.file("data/log.000000000009").expect("input"),
        before.file("data/log.000000000010").expect("input")
    );
    let mut host = copy(&merged()).with_file("data/log.000000000009", &long);
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0002 "), "{out}");
}

// ---- the checkpoint after a merge ------------------------------------------------------

/// A protected store: four records, each in a segment of its own, the first
/// two keys replaced, not merged yet. Built once (signing is slow), and the
/// protected tests copy it.
fn protected_premerge_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!(
            "{TINY}{}{}{}{}",
            put("k1", 1),
            put("k2", 2),
            put("k1", 3),
            put("k3", 4)
        );
        assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
        both_dirs(&host)
    })
}

fn both_dirs(host: &FakeHost) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for dir in ["data", "cp"] {
        for (name, text) in host.files_under(dir) {
            files.insert(format!("{dir}/{name}"), text);
        }
    }
    files
}

fn from_files(files: &BTreeMap<String, String>) -> FakeHost {
    let mut host = world();
    for (path, text) in files {
        host = host.with_file(path, text);
    }
    host
}

/// The same store after a merge, which signs nothing: built once from the
/// pre-merge copy.
fn protected_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut host = from_files(protected_premerge_files());
        let out = stdout(&mut host, &writing_protected(MERGE));
        assert!(
            out.starts_with("merged 3 2 1\nblock 2 3 untrusted\n"),
            "{out}"
        );
        assert!(out.ends_with("done\n"), "{out}");
        both_dirs(&host)
    })
}

fn protected_without(gone: &[&str]) -> FakeHost {
    let mut host = world();
    for (path, text) in protected_files() {
        if !gone.iter().any(|name| *path == format!("data/{name}")) {
            host = host.with_file(path, text);
        }
    }
    host
}

const P_STATE: &str = "k1=3\nk2=2\nk3=4\nk4=-\nk5=-\nk6=-\nlen 3\n";
const P_ACTIVE: &str = "log.000000000004";

fn protected_with(name: &str, text: &str) -> FakeHost {
    protected_without(&[name]).with_file(&format!("data/{name}"), text)
}

#[test]
fn a_protected_store_opens_after_a_merge_and_takes_writes() {
    let mut host = protected_without(&[]);
    assert_eq!(segments(&host), [FIRST_SEGMENT, P_ACTIVE]);
    // The run is records 1 to 3: `k1=1` is dead, `k2=2` and `k1=3` are live,
    // so the segment is one skip line and two records.
    let merged = lines(&host, FIRST_SEGMENT);
    assert_eq!(merged.len(), 3, "{merged:?}");
    assert!(is_skip(&merged[0]));
    assert_eq!(stdout(&mut host, &read_protected()), P_STATE);
    assert_eq!(
        stdout(&mut host, &writing_protected(&put("k4", 9))),
        "done\n"
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

#[test]
fn a_cut_after_a_merge_is_refused_by_the_checkpoint() {
    // The last segment taken away: the chain of what is left, through the
    // skip line, is valid, and only the checkpoint knows record 4 was there.
    let mut host = protected_without(&[P_ACTIVE]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0010 "), "{out}");
    assert!(out.contains("the log was cut short"), "{out}");
    let before = host.files_under("data");
    let out = stdout(&mut host, &writing_protected(&put("k9", 9)));
    assert!(out.starts_with("S0010 "), "{out}");
    assert_eq!(host.files_under("data"), before);
    // The merged segment cut at its last line (record 3) and the active
    // segment gone, so the store is shorter than its checkpoint again.
    let merged = lines(&protected_without(&[]), FIRST_SEGMENT);
    let cut = format!("{}\n", merged[..2].join("\n"));
    let mut host = protected_with(FIRST_SEGMENT, &cut);
    host = without(&host, &[P_ACTIVE]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_missing_merged_segment_is_refused_with_a_checkpoint() {
    // The merged segment gone: the log starts at record 4 with no snapshot.
    let mut host = protected_without(&[FIRST_SEGMENT]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0005 "), "{out}");
    assert!(
        out.contains("the log starts at record 4 and the snapshot is missing"),
        "{out}"
    );
    // A writer writes nothing.
    let before = host.files_under("data");
    let out = stdout(&mut host, &writing_protected(&put("k9", 9)));
    assert!(out.starts_with("S0005 "), "{out}");
    assert_eq!(host.files_under("data"), before);
}

#[test]
fn a_merged_segment_that_lost_its_skip_line_or_a_record_is_refused() {
    let merged = lines(&protected_without(&[]), FIRST_SEGMENT);
    // The skip line removed: the log starts at record 2, with no snapshot.
    let text = format!("{}\n", merged[1..].join("\n"));
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0005 "), "{out}");
    assert_eq!(stdout(&mut host, VERIFY), "verify S0005\n");
    // A live record removed: the next line does not follow the one before.
    let text = format!("{}\n{}\n", merged[0], merged[2]);
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0002 "), "{out}");
    // The skip line edited: its hash no longer matches.
    let (head, last) = merged[0].split_at(merged[0].len() - 1);
    let flipped = format!("{head}{}", if last == "0" { "1" } else { "0" });
    let text = format!("{flipped}\n{}\n{}\n", merged[1], merged[2]);
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0002 "), "{out}");
}

#[test]
fn a_live_record_that_a_skip_line_claims_to_stand_for_does_not_open() {
    // A skip line that names a longer run than it was sealed with (its header
    // says it covers records 1 to 3 while its seal says 1): the header is the
    // seal's authenticated data, so the seal no longer opens, and without the
    // key nobody can build one that does.
    let merged = lines(&protected_without(&[]), FIRST_SEGMENT);
    assert!(merged[0].contains("\"skip\":1,"), "{}", merged[0]);
    let widened = merged[0].replace("\"skip\":1,", "\"skip\":2,");
    // Its hash covers the text, so it is refused as a changed line first.
    let text = format!("{widened}\n{}\n{}\n", merged[1], merged[2]);
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0002 "), "{out}");
}

#[test]
fn an_older_copy_of_an_input_put_back_beside_a_protected_merged_segment_changes_nothing() {
    // A segment of the history that the merge replaced, put back under its
    // name: the merged segment holds its records already, so it is ignored.
    let host = protected_without(&[]);
    let mut stale = host
        .file("data/log")
        .expect("merged")
        .lines()
        .nth(1)
        .expect("line")
        .to_string();
    stale.push('\n');
    let mut host = host.with_file("data/log.000000000002", &stale);
    assert_eq!(stdout(&mut host, &read_protected()), P_STATE);
}

#[test]
fn a_crash_at_each_step_of_a_merge_of_a_protected_store_opens_with_every_live_record() {
    // The signed store is built once and copied; the merge signs nothing (the
    // checkpoint is not at the run), so the sweep signs nothing. Each crash
    // is read with the checkpoint capability, which verifies the signature.
    let mut crashing = CrashHost::new(from_files(protected_premerge_files()));
    let out = run(
        &program(&writing_protected(MERGE)),
        &mut crashing,
        &["prog.osk".to_string()],
    );
    assert!(out.stdout.ends_with("done\n"), "{out:#?}");
    let mut seen = HashSet::new();
    let mut steps = SweepSteps::default();
    let mut checked = 0;
    crashing
        .into_recording()
        .for_each_crash(Tears::Half, |crash| {
            steps.note(crash);
            let files = both_dirs(&crash.fs);
            if !seen.insert(files) {
                return;
            }
            checked += 1;
            let mut host = copy(&crash.fs);
            let shown = run(
                &program(&read_protected()),
                &mut host,
                &["prog.osk".to_string()],
            );
            assert_eq!(shown.stdout, P_STATE, "after {}", crash.describe());
            let verified = run(&program(VERIFY), &mut host, &["prog.osk".to_string()]);
            assert_eq!(verified.stdout, "verify ok\n", "after {}", crash.describe());
        });
    assert!(checked >= 6, "{checked}");
    // Of the premerge store's closed segments `log`, `log.2` and `log.3`,
    // two are removed after the rename.
    steps.assert_named_steps(2);
}

// ---- the snapshot and the merge --------------------------------------------------------

/// The old store (`k1=3`, `k3=4`, five records) with a snapshot at record 8
/// that is in the middle of a segment: `k4` is put at record 6 in a segment
/// of its own (`log.6`), then at 7 and 8 in the same segment, and a snapshot
/// takes the segment `log` away and keeps `log.6` whole. Then (a separate
/// open, so the segment is closed by the next record) `k4=4` at 9, `k5=1` at
/// 10 and `k5=2` at 11, each in a segment of its own. Built once. At the end
/// the closed segments are `log.6` (records 6 to 8, with the snapshot's end,
/// record 8, the last), `log.9` and `log.10`.
fn snapshot_world() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        assert_eq!(
            stdout(&mut host, &writing(&format!("{TINY}{}", put("k4", 1)))),
            "done\n"
        );
        let ops = format!("{}{}{SNAPSHOT}", put("k4", 2), put("k4", 3));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        let ops = format!("{TINY}{}{}{}", put("k4", 4), put("k5", 1), put("k5", 2));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

const SNAPSHOT_STATE: &str = "k1=3\nk2=-\nk3=4\nk4=4\nk5=2\nk6=-\nlen 4\n";
const SEG_11: &str = "log.000000000011";

fn prev_hash(line: &str) -> String {
    let rest = line.split("\"prev\":\"").nth(1).expect("prev");
    rest.split('"').next().expect("hash").to_string()
}

#[test]
fn a_merge_keeps_the_record_the_snapshot_ends_at_and_the_store_opens() {
    // Records 6 and 7 are dead, and so is 8, where the snapshot ends: a skip
    // line for all three would put the snapshot's end inside a dropped run
    // and the store would not open.
    let mut host = snapshot_world();
    assert_eq!(segments(&host), [SEG_6, SEG_9, SEG_10, SEG_11]);
    assert_eq!(stdout(&mut host, &read_old()), SNAPSHOT_STATE);
    let before = lines(&host, SEG_6);
    assert_eq!(before.len(), 3);
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged 3 "), "{out}");
    assert_eq!(segments(&host), [SEG_6, SEG_11]);
    let merged = lines(&host, SEG_6);
    // A skip line for 6 and 7, the record at 8, the live record at 9, and a
    // skip line for 10.
    assert_eq!(merged.len(), 4, "{merged:?}");
    assert!(is_skip(&merged[0]) && is_skip(&merged[3]));
    assert_eq!(
        merged[1], before[2],
        "the snapshot's record is kept as it was"
    );
    // The first skip line starts after record 5, so its link is the original
    // record 6's, not 64 zeros.
    assert_eq!(prev_hash(&merged[0]), prev_hash(&before[0]));
    assert!(merged[0].contains("\"format\":5,"), "{}", merged[0]);
    assert_eq!(stdout(&mut host, &read_old()), SNAPSHOT_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // The next open of the writer, which reads the snapshot and the merged
    // segment, takes a write and describes the store.
    assert_eq!(stdout(&mut host, &writing(&put("k5", 7))), "done\n");
    let described = stdout(&mut host, DESCRIBE);
    assert!(described.starts_with("{\"format\":5,"), "{described}");
    assert!(described.contains("\"snapshot\":8"), "{described}");
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("{code}")?
        }
    }"#;

#[test]
fn a_merge_in_the_session_that_took_the_snapshot_keeps_its_end_too() {
    let mut host = old_world();
    let ops = format!(
        "{TINY}{}        st.segment_after(4194304)
{}{}{SNAPSHOT}{TINY}{}{}{}{MERGE}",
        put("k4", 1),
        put("k4", 2),
        put("k4", 3),
        put("k4", 4),
        put("k5", 1),
        put("k5", 2)
    );
    let out = stdout(&mut host, &writing(&ops));
    assert!(out.starts_with("merged 3 "), "{out}");
    assert_eq!(stdout(&mut host, &read_old()), SNAPSHOT_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

// ---- a stale segment is checked before it is removed -----------------------------------

#[test]
fn a_forged_skip_header_on_a_segment_that_is_not_stale_is_refused_and_nothing_is_removed() {
    let host = merged();
    let active = lines(&host, SEG_10).remove(0);
    let forged = active.replacen("\"seq\":10,", "\"seq\":10,\"skip\":10,", 1);
    assert_ne!(forged, active);
    let mut host = copy(&host).with_file(&format!("data/{SEG_10}"), &format!("{forged}\n"));
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0002 "), "{out}");
    let before = without_lock(&host);
    let out = stdout(&mut host, &writing(&put("k6", 1)));
    assert!(out.starts_with("S0002 "), "{out}");
    assert_eq!(
        without_lock(&host),
        before,
        "a writer removed or wrote something"
    );
}

#[test]
fn a_forged_segment_that_looks_stale_is_refused_and_not_removed() {
    // A segment named like a merged-away input, with a header that says it
    // skips and a hash and seal that were not made with the key: it lies
    // inside the merged segment, and is neither read nor removed.
    let before = segmented();
    let input = lines(&before, SEG_7).remove(0);
    let forged = input.replacen("\"seq\":7,", "\"seq\":7,\"skip\":7,", 1);
    assert_ne!(forged, input);
    let mut host = copy(&merged()).with_file(&format!("data/{SEG_7}"), &format!("{forged}\n"));
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0002 "), "{out}");
    let files = without_lock(&host);
    let out = stdout(&mut host, &writing(&put("k6", 1)));
    assert!(out.starts_with("S0002 "), "{out}");
    assert_eq!(without_lock(&host), files);
    assert!(host.file(&format!("data/{SEG_7}")).is_some());
    // The same input unchanged is genuine, and is removed.
    let mut host = copy(&merged()).with_file(
        &format!("data/{SEG_7}"),
        before.file(&format!("data/{SEG_7}")).expect("input"),
    );
    assert_eq!(stdout(&mut host, &writing(&put("k6", 1))), "done\n");
    assert!(host.file(&format!("data/{SEG_7}")).is_none());
}

#[test]
fn an_empty_file_where_a_merged_away_segment_was_is_refused_like_an_empty_closed_segment() {
    let mut host = copy(&merged()).with_file(&format!("data/{SEG_7}"), "");
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0002 "), "{out}");
    assert!(out.contains("holds no record"), "{out}");
    let before = without_lock(&host);
    let out = stdout(&mut host, &writing(&put("k6", 1)));
    assert!(out.starts_with("S0002 "), "{out}");
    assert_eq!(without_lock(&host), before);
}
