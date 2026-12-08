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

use crate::common::PROGRAM_PATH;
use hint_common::*;
use oska_run::{run_with_limits, FakeHost, Limits, RunOutcome};
use std::collections::BTreeMap;

// ---- attacks on the hint ----------------------------------------------------------------------

#[test]
fn a_missing_or_damaged_hint_is_rebuilt_by_the_next_writer_as_the_writer_made_it() {
    let host = multi();
    let originals: BTreeMap<String, String> = hints(&host)
        .into_iter()
        .map(|name| (name.clone(), text(&host, &name)))
        .collect();
    for name in originals.keys() {
        // Missing.
        let mut gone = without(&host, |file| file == name);
        assert_eq!(hints(&gone).len(), originals.len() - 1);
        assert_eq!(stdout(&mut gone, &writing(NOTHING)), "done\n");
        assert_eq!(text(&gone, name), originals[name], "{name} rebuilt");
        // Damaged.
        let mut damaged = flipped(&host, name, 80);
        assert_eq!(stdout(&mut damaged, &writing(NOTHING)), "done\n");
        assert_eq!(text(&damaged, name), originals[name], "{name} rebuilt");
        // Cut short.
        let mut cut = truncated(&host, name, 100);
        assert_eq!(stdout(&mut cut, &writing(NOTHING)), "done\n");
        assert_eq!(text(&cut, name), originals[name], "{name} rebuilt");
        assert_eq!(stdout(&mut cut, &read_large()), reference());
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
    // 14 keys of 40,000 bytes, segments of about five of them. A line of a hint may not pass
    // json.MAX_LENGTH (8 MiB), and the writer groups entries by what their
    // keys can take (a line holds up to 256 KiB of that), so a segment of 256
    // such keys, whose entries are over 10 MiB, is written in lines that fit.
    // Building that segment takes the interpreter, in a debug build, over
    // twenty minutes (about six seconds a key); 14 keys show the grouping
    // (one line for all of a segment's keys before the cap) in a minute.
    let ops = format!(
        "{NO_POLICY}{}{}",
        limit(500_000),
        r#"        let pad = "k".repeat(40000)
        for i in 0..14 {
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
    // The first line and a line for each key (a key counts for 240,000 bytes
    // against the 262,144 of a line, so no two share one).
    assert!(hint.len() > 3, "{} lines", hint.len());
    let longest = hint.iter().map(String::len).max().expect("lines");
    assert!(longest < 1_000_000, "a line of {longest} bytes");
    let show = r#"    match store.read_large(read, key, codec) {
        Ok(rd) => {
            let n = rd.len()
            io.println("len {n}")?
            let pad = "k".repeat(40000)
            for i in [0, 7, 13] {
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
    let want = "len 15\n0=0\n7=7\n13=13\n";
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
    run_with_limits(&program(body), host, &[PROGRAM_PATH.to_string()], limits)
}

#[test]
fn what_a_writer_notes_for_the_hint_costs_about_a_kilobyte_for_each_key_of_the_segment() {
    // 200 keys in one segment on demand: the writer holds an entry for each
    // until the segment closes. Compared with the same puts in segments of a
    // few records, which hold a few entries at a time, the difference is what
    // the notes take. Measured by the interpreter's meter at 400 keys when
    // this was written: 1,450,000 bytes in one segment, 1,050,000 in small
    // ones, so about 1,000 bytes a key; a store read in memory notes nothing.
    let n = 200;
    let puts = format!(
        r#"        for i in 0..{n} {{
            let _ = st.put("key-{{i}}", Item(name: "v", qty: i))
        }}
        st.len()
"#
    );
    let need = |segment: &str| {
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
        // The smallest limit, to 25,000, that the puts fit (a search by
        // halving: the puts that fit one limit fit every larger one).
        let fits = |k: u64| {
            let mut host = world().with_file("data/log", "");
            let out = under_limit(&mut host, &body, k * 25_000);
            out.panic.is_none() && out.exit_code == 0 && out.stdout == format!("{n}\n")
        };
        let (mut lo, mut hi) = (1, 128);
        assert!(fits(hi), "the puts fit no limit up to {}", hi * 25_000);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if fits(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo * 25_000
    };
    let one_segment = need("");
    let many_segments = need("        st.segment_after(2000)");
    // 200 keys at about 1,000 bytes: 200,000, and a step of the search.
    assert!(
        one_segment <= many_segments + 300_000,
        "one segment {one_segment}, many {many_segments}"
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
