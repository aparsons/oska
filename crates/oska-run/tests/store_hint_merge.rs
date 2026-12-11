// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s hint files (#1098, spec #1045, ADR 0054): beside each closed
//! segment the writer keeps `hint.<first record>`, sealed under the store's
//! key, with what the segment left of each key (where its record's line is,
//! its hash and its label) and no value, so that a store opened with
//! `open_large` or `read_large` need not read the segment. The hint is a
//! cache and never decides: open uses it only when it opens under the key,
//! is the segment's size and starts and ends with the segment's first and last
//! record (which open reads in full), and links to the log around it, and it is
//! otherwise ignored and rebuilt. These tests show:
//!
//! - what a hint holds: a fixed header and a seal, and no value, key or label
//!   in the clear in any form;
//! - what open does with it: a segment that a hint stands for is not read
//!   (damage in a record no key points at is not found by open, and is by a
//!   full read), and what is read is what a full replay gives, including the
//!   order of a scan;
//! - an attack on the hint (a byte flipped, a cut, a hint of another segment,
//!   of an older or another store's, an orphan, a line made up with the right
//!   shape) never changes what a read returns: the hint is ignored and the
//!   log read in full, or the read is refused by the check each read on
//!   demand makes of the line's hash;
//! - a hint does not let a cut or a rollback pass the checkpoint;
//! - a hint is rebuilt by the next writer, byte for byte as the writer made it,
//!   a snapshot removes the hints of the segments it removes, and a crash at
//!   each step of writing one leaves a store that opens.
//!
//! The slow and crash-prone cases are built without a checkpoint
//! (`open_unprotected`, as `store_segments.rs` does), over
//! `fixtures/store_v0_log`; the protected ones are the ones that need one. The
//! sweeps run on the interpreter; the others also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: hint files and a merge (#1097), without the crash sweep.

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use hint_common::*;
use oska_run::FakeHost;
use std::collections::BTreeMap;
use std::sync::OnceLock;

// ---- hint files and a merge (#1097) -----------------------------------------------------------

const MERGE: &str = "        let _ = st.merge()\n";

fn is_skip(line: &str) -> bool {
    line.contains("\"skip\":")
}

/// `multi()` after a writer merged its closed segments.
fn merged_multi() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = multi();
        assert!(hints(&host).len() >= 4);
        assert_eq!(stdout(&mut host, &writing(MERGE)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

/// What a full replay gives for `merged_multi()`: the same values, and the
/// scan in the order of the records the merge kept.
fn merged_reference() -> String {
    static OUT: OnceLock<String> = OnceLock::new();
    OUT.get_or_init(|| {
        let mut host = merged_multi();
        stdout(&mut host, &read_full())
    })
    .clone()
}

#[test]
fn a_merge_removes_the_hints_of_the_segments_it_replaces_and_makes_none_for_the_merged_one() {
    let mut host = merged_multi();
    // One closed segment (the merged one, which holds skip lines) and the
    // active one; no hint stands for either.
    let segs = segments(&host);
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(lines(&host, &segs[0]).iter().any(|l| is_skip(l)));
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    assert_eq!(stdout(&mut host, &read_large()), merged_reference());
    // A writer's open does not make one for it either, and what it reads is
    // the same.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    assert_eq!(stdout(&mut host, &read_large()), merged_reference());
    assert_eq!(stdout(&mut host, &read_full()), merged_reference());
}

#[test]
fn a_hint_from_before_a_merge_is_ignored_and_removed_with_the_merged_segment() {
    // The hints of the segments a merge replaced, put back (a restore, or a
    // merge cut short before it removed them): the merged segment has the
    // first replaced segment's name, so its old hint sits beside it.
    let before = multi();
    let merged = merged_multi();
    let mut host = copy(&merged);
    for name in hints(&before) {
        host = replaced(&host, &name, &text(&before, &name));
    }
    assert!(!hints(&host).is_empty());
    assert_eq!(through(&host), merged_reference());
    // A writer's open removes them all: the merged segment holds skip lines
    // and has no hint, the others stand for no segment.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    assert_eq!(stdout(&mut host, &read_large()), merged_reference());
}

#[test]
fn a_hint_never_stands_for_a_segment_with_a_skip_line_whatever_its_name_or_content() {
    // Every hint of the old store planted over every name, beside a merged
    // store: none is used for the merged segment (a skip line is its first
    // or last line, or inside it), and a read is the reference.
    let before = multi();
    let merged = merged_multi();
    let any: Vec<String> = hints(&before);
    // A read goes through all the hints: in world `shift` each name holds
    // the hint `shift` places after it, so the worlds are all the pairs.
    for shift in 0..any.len() {
        let mut attacked = copy(&merged);
        for (i, to) in any.iter().enumerate() {
            let from = &any[(i + shift) % any.len()];
            attacked = replaced(&attacked, to, &text(&before, from));
        }
        assert_eq!(through(&attacked), merged_reference(), "shift {shift}");
    }
    // A merged store whose merged segment is cut or extended is refused
    // as it is without hints.
    let segs = segments(&merged);
    let mut cut = lines(&merged, &segs[0]);
    cut.pop();
    let attacked = replaced(&merged, &segs[0], &format!("{}\n", cut.join("\n")));
    let with = through(&attacked);
    let bare = through(&without(&attacked, |name| name.starts_with("hint.")));
    assert_eq!(with, bare);
    assert!(
        with.starts_with("S0002 ") || with.starts_with("S0005 "),
        "{with}"
    );
}

#[test]
fn hints_are_rebuilt_after_a_merge_for_the_segments_that_are_not_merged() {
    let mut host = merged_multi();
    // More records, closing new segments after the merge; the writer notes
    // them and keeps their hints, and a later open makes any that are
    // missing, but never one for the merged segment.
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}{}{}{}",
        limit(500),
        put("k4", 40),
        put("k5", 41),
        put("k6", 42),
        delete("k7"),
        put("k8", 43),
        put("k9", 44),
        put("k4", 45),
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    // The first segment the session closed was already there when it opened,
    // so its hint is made by the next writer's open.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    let segs = segments(&host);
    assert!(segs.len() >= 4, "{segs:?}");
    // The merged segment (the first) and the active one have no hint.
    let made = hints(&host);
    assert!(!made.is_empty());
    assert!(!made.contains(&"hint.000000000001".to_string()), "{made:?}");
    let want = stdout(&mut host, &read_full());
    assert_eq!(stdout(&mut host, &read_large()), want);
    // Every hint removed: the next writer makes the same ones again.
    let originals: BTreeMap<String, String> = made
        .iter()
        .map(|name| (name.clone(), text(&host, name)))
        .collect();
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &writing(NOTHING)), "done\n");
    let rebuilt: BTreeMap<String, String> = hints(&bare)
        .into_iter()
        .map(|name| (name.clone(), text(&bare, &name)))
        .collect();
    assert_eq!(rebuilt, originals);
    assert_eq!(stdout(&mut bare, &read_large()), want);
    // A merge again: the new segments go into the merged one, and their
    // hints go with them.
    let mut again = copy(&host);
    assert_eq!(stdout(&mut again, &writing(MERGE)), "done\n");
    assert!(hints(&again).is_empty(), "{:?}", hints(&again));
    // The values are the same; the scan is in the order of the kept records.
    let after = stdout(&mut again, &read_full());
    assert_eq!(stdout(&mut again, &read_large()), after);
    assert_eq!(
        after.lines().take(11).collect::<Vec<_>>(),
        want.lines().take(11).collect::<Vec<_>>()
    );
}
