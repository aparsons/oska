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
//! This file: the writer of hint files, what it keeps, removes and costs.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use crate::common::run_interpreted_with_limits;
use hint_common::*;
use oska_run::{FakeHost, Limits, RunOutcome};
use std::collections::BTreeMap;

// ---- attacks on the hint ----------------------------------------------------------------------

#[test]
fn a_missing_or_damaged_hint_is_rebuilt_by_the_next_writer_as_the_writer_made_it() {
    let host = multi();
    let originals: BTreeMap<String, String> = hints(&host)
        .into_iter()
        .map(|name| (name.clone(), text(&host, &name)))
        .collect();
    // Each hint is missing, damaged and cut short, one attack to a hint: three
    // worlds in which the attacks rotate over the hints, so that every hint
    // meets every attack and a writer rebuilds them in one open.
    let names: Vec<&String> = originals.keys().collect();
    for round in 0..3 {
        let mut attacked = copy(&host);
        for (i, name) in names.iter().enumerate() {
            attacked = match (i + round) % 3 {
                0 => without(&attacked, |file| file == name.as_str()),
                1 => flipped(&attacked, name, 80),
                _ => truncated(&attacked, name, 100),
            };
        }
        assert!(hints(&attacked).len() < originals.len(), "round {round}");
        assert_eq!(stdout(&mut attacked, &writing(NOTHING)), "done\n");
        for name in &names {
            assert_eq!(
                text(&attacked, name),
                originals[*name],
                "{name} rebuilt, round {round}"
            );
        }
        assert_eq!(stdout(&mut attacked, &read_large()), reference());
    }
    // All of them missing: every one comes back.
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &writing(NOTHING)), "done\n");
    let rebuilt: BTreeMap<String, String> = hints(&bare)
        .into_iter()
        .map(|name| (name.clone(), text(&bare, &name)))
        .collect();
    assert_eq!(rebuilt, originals);
    // A reader never writes one.
    let mut reader = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut reader, &read_large()), reference());
    assert!(hints(&reader).is_empty());
    // A hint for no segment, and the leftover of a cut write, are removed.
    let mut orphans = copy(&host)
        .with_file("data/hint.000000009999", "x\n")
        .with_file("data/hint.tmp", "x\n");
    assert_eq!(stdout(&mut orphans, &writing(NOTHING)), "done\n");
    assert_eq!(hints(&orphans), hints(&host));
}

#[test]
fn a_writer_removes_only_the_hint_files_it_makes_and_no_other_file_of_the_directory() {
    let mut host = multi();
    let before = hints(&host);
    // Not ours: a user's file that starts with `hint.`, and names that are
    // near ours but not the name of a hint file.
    let theirs = [
        "hint.notes",
        "hint.1",
        "hint.0000000000001",
        "hint.00000000000a",
        "hint.",
        "hint.000000000001.bak",
    ];
    for name in theirs {
        host = host.with_file(&format!("data/{name}"), "mine\n");
    }
    // Ours and not wanted: a hint of no segment, and a left-over temporary.
    host = host
        .with_file("data/hint.000000000999", "stale\n")
        .with_file("data/hint.tmp", "half\n");
    assert_eq!(stdout(&mut host, &writing(&put("k1", 5))), "done\n");
    let after = hints(&host);
    for name in theirs {
        assert_eq!(text(&host, name), "mine\n", "{name} was changed");
    }
    assert!(
        !after.contains(&"hint.000000000999".to_string()),
        "{after:?}"
    );
    assert!(!after.contains(&"hint.tmp".to_string()), "{after:?}");
    for name in &before {
        assert!(after.contains(name), "{name} is gone: {after:?}");
    }
    // And a read still gives what it gave.
    let out = stdout(&mut host, &read_large());
    assert!(out.contains("k1=5 "), "{out}");
}

#[test]
fn a_hint_of_a_segment_of_keys_too_long_for_one_line_is_written_in_lines_that_fit() {
    // 4 keys of 22,000 bytes, a segment of three of them. A line of a hint may not pass
    // json.MAX_LENGTH (8 MiB), and the writer groups entries by what their
    // keys can take (a line holds up to 256 KiB of that, and a key takes six
    // bytes for each of its own and 512 over, so two of these do not fit one
    // line), so a segment of 256 such keys, whose entries are over 10 MiB, is
    // written in lines that fit. Building that segment takes the interpreter,
    // in a debug build, over twenty minutes (about six seconds a key of
    // 40,000 bytes); 4 keys show the grouping (one line for all of a
    // segment's keys before the cap) in under a minute.
    let ops = format!(
        "{NO_POLICY}{}{}",
        limit(100_000),
        r#"        let pad = "k".repeat(22000)
        for i in 0..4 {
            let _ = st.put("{pad}{i}", Item(name: "v", qty: i))
        }
        let _ = st.put("after", Item(name: "v", qty: 1))
"#
    );
    let mut host = world().with_file("data/log", "");
    assert_eq!(quick(&mut host, &writing(&ops)), "done\n");
    let names = hints(&host);
    assert!(!names.is_empty(), "{:?}", segments(&host));
    let hint = lines(&host, &names[0]);
    // The first line and a line for each key (a key counts for 132,512 bytes
    // against the 262,144 of a line, so no two share one).
    assert!(hint.len() > 3, "{} lines", hint.len());
    let longest = hint.iter().map(String::len).max().expect("lines");
    assert!(longest < 1_000_000, "a line of {longest} bytes");
    let show = r#"    match store.read_large(read, key, codec) {
        Ok(rd) => {
            let n = rd.len()
            io.println("len {n}")?
            let pad = "k".repeat(22000)
            for i in [0, 2, 3] {
                match rd.try_get("{pad}{i}") {
                    Ok(Some(item)) => {
                        let q = item.qty
                        io.println("{i}={q}")?
                    }
                    _ => io.println("{i}=-")?
                }
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("ERR {code}")?
        }
    }"#;
    let want = "len 5\n0=0\n2=2\n3=3\n";
    assert_eq!(quick(&mut copy(&host), show), want);
    // It is used: with its first line made unreadable the store still opens
    // the same, by reading the log in full.
    let mut damaged = flipped(&host, &names[0], 20);
    assert_eq!(quick(&mut damaged, show), want);
}

/// Run `body` under `--max-memory=limit`, on the interpreter, the one with
/// the meter.
fn under_limit(host: &mut FakeHost, body: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_interpreted_with_limits(host, &program(body), &[], limits)
}

#[test]
fn what_a_writer_notes_for_the_hint_costs_about_a_kilobyte_for_each_key_of_the_segment() {
    // 60 keys in one segment on demand: the writer holds an entry for each
    // until the segment closes. Compared with the same puts in segments of a
    // few records, which hold a few entries at a time, the difference is what
    // the notes take. Measured by the interpreter's meter at 400 keys when
    // this was written: 1,450,000 bytes in one segment, 1,050,000 in small
    // ones, so about 1,000 bytes a key; a store read in memory notes nothing.
    let n = 60;
    let puts = format!(
        r#"        for i in 0..{n} {{
            let _ = st.put("key-{{i}}", Item(name: "v", qty: i))
        }}
        st.len()
"#
    );
    let fits = |segment: &str, limit: u64| {
        let body = format!(
            r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        st.snapshot_after(0, 0)
{segment}
{puts}
    }})
    match r {{
        Ok(n) => io.println("{{n}}")?
        Err(e) => io.println(e.message())?
    }}"#
        );
        let mut host = world().with_file("data/log", "");
        let out = under_limit(&mut host, &body, limit);
        out.panic.is_none() && out.exit_code == 0 && out.stdout == format!("{n}\n")
    };
    // The smallest limit, to 25,000, that the puts in small segments fit (a
    // search by halving: the puts that fit one limit fit every larger one).
    let many = "        st.segment_after(2000)";
    let (mut lo, mut hi) = (1, 32);
    assert!(
        fits(many, hi * 25_000),
        "the puts fit no limit up to {}",
        hi * 25_000
    );
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits(many, mid * 25_000) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let many_segments = lo * 25_000;
    // The puts in one segment fit the limit of the small ones and the notes
    // of 60 keys at about 1,000 bytes: 60,000, and a step of the search.
    // (They fit it exactly when the smallest limit they fit is not above it.)
    assert!(
        fits("", many_segments + 90_000),
        "one segment needs more than {} (many segments fit {many_segments})",
        many_segments + 90_000
    );
}

#[test]
fn a_writer_that_made_the_store_makes_the_hints_of_the_segments_it_closes() {
    // No file at all: open_large makes the store, and its first
    // segments close in the same session, with a hint each and no later open.
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}",
        limit(300),
        put("a", 1),
        put("b", 2),
        put("a", 3),
        put("c", 4)
    );
    let mut host = world();
    assert_eq!(quick(&mut host, &writing_protected(&ops)), "done\n");
    assert!(segments(&host).len() >= 3, "{:?}", segments(&host));
    assert_eq!(
        hints(&host).len(),
        segments(&host).len() - 1,
        "{:?}",
        hints(&host)
    );
}

#[test]
fn a_store_whose_hint_files_are_all_garbage_still_takes_writes() {
    let host = multi();
    let mut attacked = host;
    for name in hints(&attacked) {
        attacked = replaced(&attacked, &name, "garbage\n");
    }
    let ops = put("k1", 77);
    assert_eq!(stdout(&mut attacked, &writing(&ops)), "done\n");
    let out = stdout(&mut attacked, &read_large());
    assert!(out.contains("k1=77 "), "{out}");
    assert_eq!(out, stdout(&mut attacked, &read_full()));
}
