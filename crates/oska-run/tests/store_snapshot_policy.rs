// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot policy (#1087, spec #1045, ADR 0040): a commit
//! takes a snapshot by itself once N records or M bytes of log lines were
//! written since the last one, in the order of an explicit `snapshot()`
//! (`formal/tla/store-log.md`). The ordinary tests are programs that also run
//! natively on Linux and must print the same (`common/mod.rs`); the crash
//! tests run on the interpreter over `oska_run::CrashHost`, crash the
//! sequence at every boundary of an automatic snapshot, and open what is left.
//!
//! This file: the limits (records, bytes, a delete, zero). The default policy
//! is in `store_snapshot_policy_default.rs`, the crash sweeps in
//! `store_snapshot_policy_crash.rs`, and a failed automatic snapshot in
//! `store_snapshot_policy_failing.rs`; the helpers are in
//! `common/store_snapshot_policy.rs`.

mod common;
#[path = "common/store_snapshot_policy.rs"]
mod policy_common;

use policy_common::*;

#[test]
fn the_nth_record_takes_a_snapshot_and_drops_the_logs_front() {
    let mut host = world();
    // Two puts: below the limit of three, no snapshot yet.
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &puts(2))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
    assert_eq!(log_lines(&host), 2);
    // Three: the third commit takes it. The log keeps only its last record.
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &puts(3))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_some());
    assert!(host.file("data/snapshot.tmp").is_none());
    assert_eq!(log_lines(&host), 1);
    // Five: a second snapshot is not due until the sixth.
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &puts(5))),
        "done\n"
    );
    assert_eq!(log_lines(&host), 3);
    let shown = stdout(&mut host, SHOW_ALL);
    assert_eq!(shown, format!("opened: snapshot\n{FIVE}"));
}

#[test]
fn the_bytes_limit_takes_a_snapshot_with_no_record_limit() {
    let mut host = world();
    // A record's log line is far over 10 bytes, so every put is due.
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 10)), &puts(2))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(log_lines(&host), 1);
    // A limit far over what five puts write takes none.
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 1_000_000)), &puts(5))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
}

#[test]
fn a_delete_counts_and_a_zero_limit_turns_the_policy_off() {
    let mut host = world();
    let ops = format!("{}        let _ = st.delete(\"k1\")\n", puts(2));
    assert_eq!(stdout(&mut host, &writing(Some((3, 0)), &ops)), "done\n");
    assert!(host.file("data/snapshot").is_some(), "a delete is a record");
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 0)), &puts(5))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
    assert_eq!(log_lines(&host), 5);
}

#[test]
fn the_count_starts_from_the_records_the_open_replayed() {
    let mut host = world();
    assert_eq!(
        stdout(&mut host, &writing(Some((0, 0)), &puts(2))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_none());
    // The next run opens a log of two records, so one more put reaches three.
    assert_eq!(
        stdout(&mut host, &writing(Some((3, 0)), &put("k3", 3))),
        "done\n"
    );
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(log_lines(&host), 1);
}
