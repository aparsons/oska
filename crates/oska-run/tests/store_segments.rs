// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s log in segments (#1095, spec #1045, ADR 0054): a new store
//! writes the log in files, closes the active one when it passes a size
//! limit and starts the next, and open reads the segments in order as one
//! log and checks the signed checkpoint across all of them. A segment that
//! is missing, out of order, renamed or cut is refused with a typed error, a
//! cut at a segment boundary is refused by the checkpoint, a crash at each
//! step of closing a segment leaves a store that opens, and no format
//! version marks the segmented shape (a store of one `log` file opens as
//! one segment). The programs are Oska programs; the ordinary tests also run
//! natively on Linux and must print the same (`common/mod.rs`), and the
//! crash sweep runs on the interpreter over `oska_run::CrashHost`.
//!
//! Signing is slow in the interpreter, so the crash sweep and most attacks
//! run on a store made before checkpoints (`fixtures/store_v0_log`: five
//! records of format 1, key "hardening key"), as `store_hardening.rs` does;
//! the protected attacks share one store that is built once.
//!
//! This file: writing and reading segments, and the attacks on an
//! unprotected store. The checkpoint across segments, the crash sweeps and
//! what an older build sees are in `store_segments_crash.rs`; the helpers
//! are in `common/store_segments.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segments.rs"]
mod segments_common;

use oska_run::FakeHost;
use segments_common::*;

// ---- writing and reading segments --------------------------------------------------------

#[test]
fn a_store_that_passes_the_limit_goes_on_in_a_new_segment_and_reads_back_as_one_log() {
    let host = segmented();
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8],
        "one file for each record after the fifth"
    );
    // The first file still holds the five old records, and the new ones are
    // one record each, named by the number of the record they start at.
    assert_eq!(lines(&host, FIRST_SEGMENT).len(), 5);
    for name in [SEG_6, SEG_7, SEG_8] {
        let seg = lines(&host, name);
        assert_eq!(seg.len(), 1, "{name}");
        assert!(seg[0].contains("\"format\":2,"), "{name}: {}", seg[0]);
    }
    assert!(!lines(&host, FIRST_SEGMENT)[0].contains("\"format\""));
    let mut host = host;
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    // The chain runs unbroken from one segment to the next, which `verify`
    // checks over all of them.
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // A writer goes on from the last segment's chain, and a reopened store
    // keeps appending to the active segment until the limit.
    let ops = format!("{}{}", put("k1", 20), put("k2", 21));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8],
        "the default limit is 4 MiB, so a small store does not roll"
    );
    assert_eq!(lines(&host, SEG_8).len(), 3);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=20\nk2=21\nk3=4\nk4=12\nk5=11\nlen 5\n"
    );
}

#[test]
fn the_format_version_does_not_mark_segments_and_an_old_store_still_opens() {
    // A store of one `log` file with records of format 1: opened, read,
    // described as version 1, and it takes a write.
    let mut host = old_world();
    assert_eq!(stdout(&mut host, &read_old()), OLD_STATE);
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":1,"));
    assert_eq!(stdout(&mut host, &writing(&put("k4", 9))), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT]);
    // The record written now is format 2, as on a store that is one file:
    // only a batch, a many-line snapshot and a skip line name a higher version.
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":2,"));
    // Once a segment is closed, nothing in a version marks it: the first
    // record of the second segment is format 2 too.
    let ops = format!("{TINY}{}", put("k5", 8));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host).len(), 2);
    let second = segments(&host).remove(1);
    assert!(lines(&host, &second)[0].contains("\"format\":2,"));
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":2,"));
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=9\nk5=8\nlen 4\n"
    );
}

#[test]
fn a_snapshot_drops_the_closed_segments_and_open_reads_the_snapshot_and_the_active_one() {
    let mut host = segmented();
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    // The closed segments are gone; the active one stays whole, and its name
    // is still its first record.
    assert_eq!(segments(&host), [SEG_8]);
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    // The store goes on from the snapshot, in segments, and snapshots again.
    let ops = format!(
        "{TINY}{}{}{SNAPSHOT}{}",
        put("k1", 30),
        put("k2", 31),
        put("k3", 32)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=30\nk2=31\nk3=32\nk4=12\nk5=11\nlen 5\n"
    );
    // With the snapshot gone the log starts after record 1 and is refused:
    // the dropped segments are not recoverable from what is left.
    let mut fresh = world_without_snapshot(&host);
    let out = stdout(&mut fresh, &read_old());
    assert!(out.starts_with("S0005 "), "{out}");
}

fn world_without_snapshot(host: &FakeHost) -> FakeHost {
    let mut fresh = world();
    for (name, text) in host.files_under("data") {
        if name.starts_with("log") {
            fresh = fresh.with_file(&format!("data/{name}"), &text);
        }
    }
    fresh
}

#[test]
fn files_that_are_not_segments_are_left_alone() {
    // `log.tmp` is the temporary file of a rewrite and is never read, and a
    // name that is not a segment's exact name is not a segment.
    let mut host = copy(&segmented())
        .with_file("data/log.tmp", "garbage")
        .with_file("data/log.7", "garbage\n")
        .with_file("data/log.0000000000012", "garbage\n")
        .with_file("data/log.", "garbage\n");
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
}

// ---- attacks on an unprotected store -----------------------------------------------------

#[test]
fn a_missing_middle_segment_is_refused() {
    let mut host = without(&segmented(), SEG_7);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a missing segment");
    assert!(out.contains("line 7:"), "{out}");
    assert!(
        out.contains("a segment is missing or out of order"),
        "{out}"
    );
    // A writer refuses it too, and writes nothing.
    let before = host.files_under("data");
    let out = stdout(&mut host, &writing(&put("k1", 1)));
    assert_chain_error(&out, "a writer");
    assert_eq!(host.files_under("data"), before);
    // `verify` finds it, too, with the code of the chain.
    assert_eq!(stdout(&mut host, VERIFY), "verify S0002\n");
}

#[test]
fn a_missing_first_segment_is_refused() {
    // The log would start at record 6 with no snapshot to cover the front.
    let mut host = without(&segmented(), FIRST_SEGMENT);
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0005 "), "{out}");
    assert!(
        out.contains("the log starts at record 6 and the snapshot is missing"),
        "{out}"
    );
}

#[test]
fn segments_swapped_or_renamed_are_refused() {
    let base = segmented();
    let six = base
        .file(&format!("data/{SEG_6}"))
        .expect("segment")
        .to_string();
    let seven = base
        .file(&format!("data/{SEG_7}"))
        .expect("segment")
        .to_string();
    // Two segments with their contents exchanged: each name is a lie.
    let mut host = replaced(&replaced(&base, SEG_6, &seven), SEG_7, &six);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "swapped");
    assert!(out.contains("renamed or moved"), "{out}");
    // A segment copied under another name.
    let mut host = replaced(&without(&base, SEG_7), "log.000000000009", &seven);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "renamed");
    // A record moved from one segment to the next: the second no longer
    // starts where its name says.
    let moved = format!("{seven}{}\n", lines(&base, SEG_8)[0]);
    let mut host = replaced(&without(&base, SEG_8), SEG_7, &moved);
    assert_eq!(
        stdout(&mut host, &read_old()),
        SEGMENTED_STATE,
        "a longer segment 7 holds what segment 8 held, and reads the same"
    );
    // The same record put in segment 6 instead is out of its chain.
    let moved = format!("{six}{}\n", lines(&base, SEG_8)[0]);
    let mut host = replaced(&without(&base, SEG_8), SEG_6, &moved);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a record moved to the wrong segment");
}

#[test]
fn a_closed_segment_that_is_empty_or_cut_is_refused() {
    let base = segmented();
    // Emptied.
    let mut host = replaced(&base, SEG_7, "");
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "an empty closed segment");
    assert!(out.contains("holds no record"), "{out}");
    // Cut in the middle of its last line: a torn tail is a crash's mark on
    // the active segment only.
    let seven = base.file(&format!("data/{SEG_7}")).expect("segment");
    let cut = &seven[..seven.len() - 20];
    let mut host = replaced(&base, SEG_7, cut);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a cut closed segment");
    assert!(out.contains("ends in a cut line"), "{out}");
    // A record of the first segment cut off: the next segment no longer
    // follows it.
    let first = lines(&base, FIRST_SEGMENT);
    let text = format!("{}\n", first[..4].join("\n"));
    let mut host = replaced(&base, FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a record cut from a closed segment");
}

#[test]
fn a_segment_edited_inside_is_refused() {
    let base = segmented();
    let seven = base
        .file(&format!("data/{SEG_7}"))
        .expect("segment")
        .to_string();
    // Flip the last hex digit of the record's seal.
    let (head, last) = seven.trim_end().split_at(seven.trim_end().len() - 1);
    let flipped = format!("{head}{}\n", if last == "0" { "1" } else { "0" });
    let mut host = replaced(&base, SEG_7, &flipped);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "an edited record");
}

#[test]
fn without_a_checkpoint_a_cut_at_a_segment_boundary_reads_as_a_shorter_history() {
    // The gap that a signed checkpoint closes, as for a log cut at a record
    // boundary (`store_hardening.rs`): the store without one has no way to
    // know the later segments were there.
    let mut host = without(&without(&segmented(), SEG_8), SEG_7);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=10\nk5=-\nlen 3\n",
        "records 1 to 6 are what is left"
    );
}
