// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot and fast open (#851, spec #842, ADR 0040): a
//! sealed snapshot of the live records lets the log's front be dropped, and
//! opening reads the snapshot and only the tail of the log. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: the fast open, and the labels a snapshot keeps. The attacks on
//! a snapshot are in `store_snapshot_tamper.rs` and the crash sweeps in
//! `store_snapshot_crash.rs`; the helpers are in `common/store_snapshot.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_snapshot.rs"]
mod snapshot_common;

use snapshot_common::*;

// ---- fast open -------------------------------------------------------------------------

#[test]
fn a_snapshot_drops_the_logs_front_and_open_reads_the_snapshot_and_the_tail() {
    let mut host = snapshotted();
    // The log keeps the record the snapshot ends at (so a deleted snapshot
    // shows) and the one after it.
    assert_eq!(log(&host).len(), 2, "{:#?}", log(&host));
    assert!(
        host.file("data/snapshot.tmp").is_none(),
        "the temporary file is renamed away"
    );
    assert_eq!(stdout_differential(&mut host, SHOW_ALL), ALL_FOUR);
    // The writer opens from it too, and goes on from the chain.
    assert_eq!(stdout(&mut host, &writing(&put("k5", 5))), "done\n");
    assert_eq!(log(&host).len(), 3);
    assert!(stdout(&mut host, SHOW_ALL).starts_with("opened: snapshot\n"));
}

#[test]
fn a_store_without_a_snapshot_opens_from_the_log() {
    let mut host = world();
    assert_eq!(stdout(&mut host, &writing(&put("k1", 1))), "done\n");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "opened: log\nk1=1 untrusted\nk2=-\nk3=-\nk4=-\n"
    );
    // An empty store has nothing to snapshot.
    let mut host = world();
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    assert!(host.file("data/snapshot").is_none());
}

#[test]
fn open_does_not_read_the_log_before_the_snapshot() {
    // A crash between the rename and the trim leaves the whole log. Its
    // first record is damaged: open goes by the snapshot and never looks.
    let host = untrimmed();
    let mut log = log(&host);
    log[0] = flip(&log[0]);
    let mut host = copy(&host).with_file("data/log", &format!("{}\n", log.join("\n")));
    assert_eq!(stdout(&mut host, SHOW_ALL), ALL_FOUR);
    // Without the snapshot the same log is an error: the test proves the
    // record is damaged, not that the snapshot was ignored.
    let mut bare = world().with_file("data/log", &format!("{}\n", log.join("\n")));
    let out = stdout(&mut bare, SHOW_ALL);
    assert!(out.starts_with("store: corrupt log: line 1:"), "{out}");
}

#[test]
fn a_snapshot_the_log_was_not_trimmed_after_opens_and_the_writer_trims() {
    let mut host = untrimmed();
    assert_eq!(log(&host).len(), 4);
    assert_eq!(stdout(&mut host, SHOW_ALL), ALL_FOUR);
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    assert_eq!(log(&host).len(), 1, "{:#?}", log(&host));
    assert_eq!(stdout(&mut host, SHOW_ALL), ALL_FOUR);
}

#[test]
fn a_snapshot_is_sealed_like_a_record() {
    let host = snapshotted();
    let snap = host.file("data/snapshot").expect("snapshot").to_string();
    assert!(!snap.contains("k1"), "no key in the clear: {snap}");
    assert!(!snap.contains("qty"), "no value in the clear: {snap}");
    // A first line that holds no record, and a line for each of the three.
    assert_eq!(snap.lines().count(), 4);
    for line in snap.lines() {
        let (hash, body) = line.split_once(' ').expect("hash and body");
        assert_eq!(hash, sha256_hex(body));
    }
    let line = snap.lines().next().expect("line");
    let (_, body) = line.split_once(' ').expect("hash and body");
    assert!(body.contains("\"format\":4"), "{body}");
    assert!(body.contains("\"lines\":4"), "{body}");
    // The header names the record it ends at and links to it.
    let log = log(&host);
    let (h3, _) = log[0].split_once(' ').expect("record 3");
    assert!(body.contains("\"seq\":3"), "{body}");
    assert!(body.contains(&format!("\"prev\":\"{h3}\"")), "{body}");
    // Taking another snapshot of the same records writes the same bytes.
    let mut again = world();
    let ops = format!(
        "{}{}{}{SNAPSHOT}{SNAPSHOT}",
        put("k1", 1),
        put("k2", 2),
        put("k3", 3)
    );
    assert_eq!(stdout(&mut again, &writing(&ops)), "done\n");
    assert_eq!(again.file("data/snapshot").expect("snapshot"), snap);
    let mut again = copy(&again);
    assert_eq!(stdout(&mut again, &writing(SNAPSHOT)), "done\n");
    assert_eq!(again.file("data/snapshot").expect("snapshot"), snap);
}

#[test]
fn deletes_and_overwrites_are_in_the_snapshot() {
    let mut host = world();
    let ops = format!(
        "{}{}{}        let _ = st.delete(\"k2\")\n{SNAPSHOT}",
        put("k1", 1),
        put("k2", 2),
        put("k1", 10)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "opened: snapshot\nk1=10 untrusted\nk2=-\nk3=-\nk4=-\n"
    );
}

// ---- labels ----------------------------------------------------------------------------

#[test]
fn a_snapshot_keeps_each_records_label() {
    let mut host = world();
    // k1 is written untrusted, k2 through the validating codec.
    assert_eq!(stdout(&mut host, &writing(&put("k1", 1))), "done\n");
    let ops = format!("{}{SNAPSHOT}", put("k2", 2));
    assert_eq!(stdout(&mut host, &writing_with("vcodec", &ops)), "done\n");
    // Read through the validating codec: the untrusted record stays so.
    let shown = stdout(
        &mut host,
        &SHOW_ALL.replace(
            "store.read_protected(read, key, codec, cp)",
            "store.read_protected(read, key, vcodec, cp)",
        ),
    );
    assert_eq!(
        shown,
        "opened: snapshot\nk1=1 untrusted\nk2=2 trusted\nk3=-\nk4=-\n"
    );
    // A snapshot taken by a writer that writes trusted records does not lift
    // the label of the old ones.
    let ops = format!("{}{SNAPSHOT}", put("k3", 3));
    assert_eq!(stdout(&mut host, &writing_with("vcodec", &ops)), "done\n");
    let shown = stdout(&mut host, SHOW_ALL);
    assert!(shown.contains("k1=1 untrusted"), "{shown}");
    assert!(shown.contains("k2=2 trusted"), "{shown}");
    assert!(shown.contains("k3=3 trusted"), "{shown}");
}
