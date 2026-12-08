// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot and fast open (#851, spec #842, ADR 0040): a
//! sealed snapshot of the live records lets the log's front be dropped, and
//! opening reads the snapshot and only the tail of the log. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: a damaged, missing, foreign or older snapshot, each refused or
//! read around as the guide says.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_snapshot.rs"]
mod snapshot_common;

use oska_run::FakeHost;
use snapshot_common::*;

// ---- tamper ----------------------------------------------------------------------------

/// The snapshot's text, many lines since format 3.
fn snapshot_text(host: &FakeHost) -> String {
    host.file("data/snapshot").expect("snapshot").to_string()
}

fn with_snapshot(host: &FakeHost, text: &str) -> FakeHost {
    copy(host).with_file("data/snapshot", text)
}

/// The snapshot with its line `n` (from 0) changed by `f`.
fn edited(text: &str, n: usize, f: impl Fn(&str) -> String) -> String {
    let lines: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(i, l)| if i == n { f(l) } else { l.to_string() })
        .collect();
    format!("{}\n", lines.join("\n"))
}

#[test]
fn a_damaged_snapshot_falls_back_to_a_complete_log_and_says_so() {
    let host = untrimmed();
    let snap = snapshot_text(&host);
    // A changed byte in a record's line, hash left alone: the line is named.
    let mut bad = with_snapshot(&host, &edited(&snap, 1, flip));
    let out = stdout(&mut bad, SHOW_ALL);
    assert!(
        out.starts_with("opened: log (the snapshot is damaged: line 2:"),
        "{out}"
    );
    assert!(out.contains("the hash does not match"), "{out}");
    assert!(
        out.ends_with("k1=1 untrusted\nk2=2 untrusted\nk3=3 untrusted\nk4=4 untrusted\n"),
        "{out}"
    );
    // Changed and re-hashed: the seal no longer opens.
    let forged = edited(&snap, 2, |l| rehash(&flip(body_of(l))));
    let mut bad = with_snapshot(&host, &forged);
    let out = stdout(&mut bad, SHOW_ALL);
    assert!(
        out.starts_with("opened: log (the snapshot is damaged:"),
        "{out}"
    );
    assert!(out.contains("line 3:"), "{out}");
    assert!(out.contains("does not open"), "{out}");
    assert!(out.ends_with("k4=4 untrusted\n"), "{out}");
    // Not JSON at all, and empty.
    for junk in ["junk", ""] {
        let mut bad = with_snapshot(&host, junk);
        let out = stdout(&mut bad, SHOW_ALL);
        assert!(
            out.starts_with("opened: log (the snapshot is damaged:"),
            "{junk}: {out}"
        );
    }
    // A writer that falls back writes a new, good snapshot on request.
    let mut bad = with_snapshot(&host, &edited(&snap, 1, flip));
    assert_eq!(stdout(&mut bad, &writing(SNAPSHOT)), "done\n");
    assert_eq!(stdout(&mut bad, SHOW_ALL), ALL_FOUR);
}

#[test]
fn a_damaged_snapshot_with_a_trimmed_log_is_an_error_with_no_data() {
    let host = snapshotted();
    let snap = snapshot_text(&host);
    for bad_text in [
        edited(&snap, 1, flip),
        edited(&snap, 1, |l| rehash(&flip(body_of(l)))),
    ] {
        let mut bad = with_snapshot(&host, &bad_text);
        let out = stdout(&mut bad, SHOW_ALL);
        // The error is S0013, and it names the snapshot's line.
        assert!(out.starts_with("store: corrupt snapshot: line 2:"), "{out}");
        assert!(!out.contains("k1="), "no partial data: {out}");
        // A writer refuses it too, and leaves the files alone.
        let before = (
            bad.file("data/log").map(str::to_string),
            bad.file("data/snapshot").map(str::to_string),
        );
        let out = stdout(&mut bad, &writing(&put("k5", 5)));
        assert!(out.starts_with("store: corrupt snapshot:"), "{out}");
        assert_eq!(
            before,
            (
                bad.file("data/log").map(str::to_string),
                bad.file("data/snapshot").map(str::to_string)
            )
        );
    }
}

#[test]
fn a_missing_snapshot_with_a_trimmed_log_is_an_error_not_an_empty_store() {
    let host = snapshotted();
    let mut bare = world().with_file("data/log", host.file("data/log").expect("log"));
    let out = stdout(&mut bare, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log: line 1:"), "{out}");
    assert!(out.contains("snapshot is missing"), "{out}");
    assert!(!out.contains("k4="), "{out}");
}

#[test]
fn a_snapshot_that_the_log_does_not_reach_is_an_error_not_a_fallback() {
    // The log's tail cut off at a line break: the snapshot shows records
    // the log no longer has, which a log alone could not.
    let host = untrimmed();
    let log = log(&host);
    let cut = format!("{}\n", log[..2].join("\n"));
    let mut cut = copy(&host).with_file("data/log", &cut);
    let out = stdout(&mut cut, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log:"), "{out}");
    assert!(out.contains("snapshot"), "{out}");
    assert!(!out.contains("k1="), "{out}");
    // An empty log likewise.
    let mut empty = copy(&host).with_file("data/log", "");
    let out = stdout(&mut empty, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log:"), "{out}");
}

#[test]
fn a_snapshot_that_does_not_match_the_log_is_an_error() {
    // The record the snapshot ends at was changed in the log, with its hash
    // made to match: the snapshot's link to it fails.
    let host = untrimmed();
    let mut log = log(&host);
    log[2] = rehash(&flip(body_of(&log[2])));
    let mut bad = copy(&host).with_file("data/log", &format!("{}\n", log.join("\n")));
    let out = stdout(&mut bad, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log:"), "{out}");
    assert!(out.contains("snapshot"), "{out}");
}

#[test]
fn an_older_snapshot_put_back_is_an_error_when_the_log_no_longer_has_its_end() {
    // Snapshot at 3, trim, put k4, snapshot at 4, trim: the log starts at
    // 4. The first snapshot, put back, ends before the log's start.
    let mut host = snapshotted();
    let old = snapshot_text(&host);
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    assert_eq!(log(&host).len(), 1);
    let mut replaced = with_snapshot(&host, &old);
    let out = stdout(&mut replaced, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log:"), "{out}");
    assert!(!out.contains("k1="), "{out}");
}

#[test]
fn the_wrong_key_shows_nothing_through_a_snapshot() {
    let mut host = snapshotted();
    let wrong = SHOW_ALL.replace(
        "store.read_protected(read, key, codec, cp)",
        "store.read_protected(read, Secret.new(\"nope\".to_bytes()), codec, cp)",
    );
    let out = stdout(&mut host, &wrong);
    assert!(out.starts_with("store: corrupt snapshot: line 1:"), "{out}");
    assert!(!out.contains("k1="), "{out}");
}

#[test]
fn a_records_seal_cannot_stand_in_for_the_snapshot() {
    // The sealed body of a log record put where the snapshot goes does not
    // open as a snapshot: the snapshot has its own keys.
    let host = snapshotted();
    let record = log(&host)[0].clone();
    let mut bad = with_snapshot(&host, &format!("{record}\n"));
    let out = stdout(&mut bad, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log:"), "{out}");
}
