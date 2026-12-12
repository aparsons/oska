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
//! This file: the attacks on a hint.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use hint_common::*;
use oska_run::FakeHost;
use std::collections::BTreeMap;
use std::sync::OnceLock;

// ---- attacks on the hint ----------------------------------------------------------------------

#[test]
fn a_byte_flipped_anywhere_in_a_hint_never_changes_what_a_read_returns() {
    let host = multi();
    let want = reference();
    let mut runs = 0;
    // The positions of each hint, ten or fewer. A read goes through all the
    // hints, so a world has one position flipped in each hint at once (the
    // hint's own, by round), and ten worlds are all the positions of all.
    let mut positions: Vec<(String, Vec<usize>)> = Vec::new();
    for name in hints(&host) {
        let len = text(&host, &name).len();
        let mut at: Vec<usize> = vec![
            0,
            10,
            64,
            65,
            70,
            len / 4,
            len / 2,
            3 * len / 4,
            len - 2,
            len - 1,
        ];
        at.sort_unstable();
        at.dedup();
        positions.push((name, at));
    }
    for round in 0..10 {
        let mut attacked = copy(&host);
        for (name, at) in &positions {
            if let Some(pos) = at.get(round) {
                attacked = flipped(&attacked, name, *pos);
                runs += 1;
            }
        }
        assert_eq!(through(&attacked), want, "round {round}");
    }
    assert!(runs >= 40, "{runs}");
}

#[test]
fn a_hint_that_is_cut_short_or_added_to_is_ignored() {
    let host = multi();
    let want = reference();
    // Ten kinds of damage to a hint; a read goes through all the hints, so a
    // world has the same kind of damage in each hint at once.
    for kind in 0..10 {
        let mut attacked = copy(&host);
        for name in hints(&host) {
            let whole = text(&host, &name);
            let len = whole.len();
            let mut lines: Vec<&str> = whole.lines().collect();
            let damaged = match kind {
                0 => Some(whole[..0].to_string()),
                1 => Some(whole[..1].to_string()),
                2 => Some(whole[..64].to_string()),
                3 => Some(whole[..len / 2].to_string()),
                4 => Some(whole[..len - 1].to_string()),
                // The last line dropped whole, a line repeated, garbage after it.
                5 if lines.len() > 1 => Some(format!("{}\n", lines[..lines.len() - 1].join("\n"))),
                6 if lines.len() > 1 => {
                    lines.push(lines[lines.len() - 1]);
                    Some(format!("{}\n", lines.join("\n")))
                }
                7 => Some(format!("{whole}garbage\n")),
                8 => Some(String::new()),
                9 => Some("not a hint\n".to_string()),
                _ => None,
            };
            if let Some(damaged) = damaged {
                attacked = replaced(&attacked, &name, &damaged);
            }
        }
        assert_eq!(through(&attacked), want, "kind {kind}");
    }
}

#[test]
fn a_hint_of_another_segment_is_ignored() {
    let host = multi();
    let want = reference();
    let names = hints(&host);
    // Every hint under the name of every other: in world `shift`, the hint
    // `shift` places after each one lies under its name.
    for shift in 1..names.len() {
        let mut attacked = copy(&host);
        for (i, to) in names.iter().enumerate() {
            let from = &names[(i + shift) % names.len()];
            attacked = replaced(&attacked, to, &text(&host, from));
        }
        assert_eq!(through(&attacked), want, "shift {shift}");
    }
    // A hint for the active segment, and for a segment that is not there.
    let active = segments(&host).pop().expect("a segment");
    let first = active.trim_start_matches("log.");
    let any = text(&host, &names[0]);
    let attacked = replaced(&host, &format!("hint.{first}"), &any);
    assert_eq!(through(&attacked), want, "a hint for the active segment");
    let attacked = replaced(&host, "hint.000000009999", &any);
    assert_eq!(through(&attacked), want, "a hint for no segment");
}

/// `multi()` with a different value in every record (the same lengths), so
/// that its segments have the names, the sizes and the shape of the first
/// one's and other hashes: another store under the same key.
fn other_store() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{NO_POLICY}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}",
            limit(700),
            put("k4", 90),
            put("k5", 91),
            put("k4", 92),
            put("customer-ledger-7", 93),
            delete("k5"),
            put("k6", 94),
            put("k5", 95),
            put("k4", 96),
            put("k7", 97),
            put("k6", 98),
            put("k8", 99),
            delete("k7"),
            put("k4", 80),
            put("k9", 81),
            put("k7", 82),
            put("k8", 83),
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

#[test]
fn the_hints_of_an_older_or_another_store_are_ignored() {
    // The same key, the same segment names and sizes, other records.
    let host = multi();
    let other = other_store();
    let want = reference();
    assert_eq!(segments(&host), segments(&other));
    assert_eq!(hints(&host), hints(&other));
    let mut attacked = copy(&host);
    for name in hints(&other) {
        attacked = replaced(&attacked, &name, &text(&other, &name));
    }
    assert_eq!(through(&attacked), want);
    // Every other hint, so that each foreign hint has the right ones beside it.
    for odd in [0, 1] {
        let mut attacked = copy(&host);
        for (i, name) in hints(&other).iter().enumerate() {
            if i % 2 == odd {
                attacked = replaced(&attacked, name, &text(&other, name));
            }
        }
        assert_eq!(through(&attacked), want, "foreign hints {odd}");
    }
    // And the other way round: the other store's hints name its records.
    let mut other = other;
    let theirs = stdout(&mut copy(&other), &read_full());
    assert_eq!(through(&other), theirs);
    for odd in [0, 1] {
        let mut attacked = copy(&other);
        for (i, name) in hints(&host).iter().enumerate() {
            if i % 2 == odd {
                attacked = replaced(&attacked, name, &text(&host, name));
            }
        }
        assert_eq!(through(&attacked), theirs, "hints of the other {odd}");
    }
    assert_ne!(theirs, want);
    let _ = &mut other;
}

#[test]
fn a_hint_of_a_shorter_history_of_the_same_segment_is_ignored() {
    // The segment `log.<n>` as it was when it held fewer records (a stale
    // copy of the file and of its hint, as a restore would bring back), put
    // beside the longer segment: the hint is not the segment's.
    let host = multi();
    let want = reference();
    let mut early = old_world();
    let ops = format!(
        "{NO_POLICY}{}{}{}",
        limit(700),
        put("k4", 10),
        put("k5", 11)
    );
    assert_eq!(quick(&mut early, &writing(&ops)), "done\n");
    assert_eq!(quick(&mut early, &writing(NOTHING)), "done\n");
    let mut hint_files = hints(&early);
    assert!(!hint_files.is_empty());
    hint_files.retain(|name| hints(&host).contains(name));
    assert!(
        !hint_files.is_empty(),
        "{:?} {:?}",
        hints(&early),
        hints(&host)
    );
    for name in hint_files {
        let attacked = replaced(&host, &name, &text(&early, &name));
        assert_eq!(through(&attacked), want, "{name}");
    }
}

#[test]
fn a_hint_that_points_at_the_wrong_place_gives_an_error_and_never_another_value() {
    // Two lines of a hinted segment that are as long as each other are
    // swapped. The hint, which the line's own changes cannot touch, still
    // opens (the segment's first and last record are where it says) and says
    // where each key's record is, and the line there is another record's: a
    // read of the key that points at it is refused by the line's hash, and a
    // read of any other key is right. No read returns the other record's value.
    let host = multi();
    let want = reference();
    let mut swapped = 0;
    let mut refused = 0;
    for name in segments(&host) {
        let seg = lines(&host, &name);
        let n = seg.len();
        for i in 1..n.saturating_sub(1) {
            for j in i + 1..n.saturating_sub(1) {
                if seg[i].len() != seg[j].len() {
                    continue;
                }
                let mut changed = seg.clone();
                changed.swap(i, j);
                let attacked = replaced(&host, &name, &format!("{}\n", changed.join("\n")));
                let out = through(&attacked);
                swapped += 1;
                let wanted: Vec<&str> = want.lines().collect();
                let got: Vec<&str> = out.lines().collect();
                if out == want {
                    continue;
                }
                // The rows may be a scan's error instead (a swapped line is
                // read by a scan too): compare the keys and the count.
                let keys = 11;
                assert!(got.len() > keys, "{out}");
                assert!(
                    got[keys..] == wanted[keys..] || got[keys].starts_with("scan S000"),
                    "{out}"
                );
                for (line_want, line_got) in wanted.iter().zip(&got).take(keys) {
                    if line_want != line_got {
                        assert!(
                            line_got.contains("=ERR S0002") || line_got.contains("=ERR S0003"),
                            "{name} {i} {j}: wanted `{line_want}`, got `{line_got}`"
                        );
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(
        swapped >= 1,
        "no two lines of a segment are as long as each other"
    );
    assert!(
        refused >= 1,
        "{swapped} swaps and none read a swapped record"
    );
}

#[test]
fn the_first_or_last_record_of_a_hinted_segment_changed_is_found_by_open() {
    // A hint vouches for a segment only if the segment's first and last
    // record are the ones it names, read and checked in full: a change to
    // either makes the hint be ignored, so the full read finds the change.
    let host = multi();
    for name in segments(&host) {
        if name == *segments(&host).last().expect("a segment") {
            continue;
        }
        let seg = lines(&host, &name);
        for i in [0, seg.len() - 1] {
            let mut changed = seg.clone();
            let mut bytes = changed[i].clone().into_bytes();
            let at = bytes.len() - 3;
            bytes[at] = if bytes[at] == b'0' { b'1' } else { b'0' };
            changed[i] = String::from_utf8(bytes).expect("ascii");
            let attacked = replaced(&host, &name, &format!("{}\n", changed.join("\n")));
            let out = through(&attacked);
            assert!(out.starts_with("S0002 "), "{name} line {i}: {out}");
        }
    }
}

#[test]
fn a_hinted_segment_that_is_longer_or_shorter_than_its_hint_says_is_not_trusted() {
    let host = multi();
    for name in segments(&host) {
        if name == *segments(&host).last().expect("a segment") {
            continue;
        }
        let seg = text(&host, &name);
        // A line added at the end breaks the chain into the next segment; a
        // line cut at the start breaks the name. Open finds both, not the
        // hint's word.
        let longer = format!("{seg}{}\n", seg.lines().next().expect("a line"));
        let out = through(&replaced(&host, &name, &longer));
        assert!(out.starts_with("S0002 "), "{name}: {out}");
        let shorter: Vec<&str> = seg.lines().collect();
        if shorter.len() > 1 {
            let cut = format!("{}\n", shorter[1..].join("\n"));
            let out = through(&replaced(&host, &name, &cut));
            assert!(
                out.starts_with("S0002 ") || out.starts_with("S0005 "),
                "{name}: {out}"
            );
        }
    }
}
