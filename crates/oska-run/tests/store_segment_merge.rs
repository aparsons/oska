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
//!
//! This file: what a merge does, the labels of a block, a merge and a snapshot,
//! and the stale segments a crash left. The crash sweeps are in
//! `store_segment_merge_crash.rs`, the checkpoint after a merge in
//! `store_segment_merge_checkpoint.rs`; the helpers are in
//! `common/store_segment_merge.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segment_merge.rs"]
mod merge_common;

use merge_common::*;
use oska_run::FakeHost;
use std::collections::BTreeMap;
use std::sync::OnceLock;

// ---- what a merge does -----------------------------------------------------------------

#[test]
fn a_merge_keeps_the_live_records_and_leaves_skip_lines_for_the_rest() {
    let mut host = segmented();
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8, SEG_9, SEG_10],
        "the writer closed a segment before each record after the fifth"
    );
    // The one test that also builds natively: the merge and the read after it.
    let out = stdout_differential(&mut host, &writing(MERGE));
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
    assert_eq!(stdout_differential(&mut host, &read_old()), SEGMENTED_STATE);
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
