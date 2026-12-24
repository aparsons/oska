// SPDX-License-Identifier: Apache-2.0
//! `std.store` reads its log and snapshot in chunks (#1089, spec #1045, ADR
//! 0054): open replays them as they come, so the memory it holds is about
//! one chunk plus the live records, never the log. These tests show that
//! under `--max-memory`: a log over the limit opens, a log twice as long
//! opens under the same limit, and so does a snapshot over it. The records
//! are written under the interpreter, which is slow, so these are the two
//! tests of `store_streaming_replay.rs` that need many of them. The helpers
//! are in `common/store_streaming_replay.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_streaming_replay.rs"]
mod streaming_common;

use oska_run::FakeHost;
use streaming_common::*;

#[test]
fn a_log_far_over_the_memory_limit_opens_and_a_longer_one_opens_under_the_same() {
    // 16 records of 8,000 bytes (sealed, in hex: twice that) over 4 keys:
    // 4 live records, a log of about 260,000 bytes, which read whole as
    // text and lines takes over one and a half times the limit.
    // The log of the first 16 records is the first 16 lines of the log of 32.
    let mut longer = world(32, 4, 8000, false, 0);
    let log = longer.file("data/log").expect("a log").to_string();
    let first_16: String = log.lines().take(16).map(|l| format!("{l}\n")).collect();
    let mut host = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &first_16);
    assert!(log_len(&host) > 250_000, "{}", log_len(&host));
    let out = under_limit(&mut host, SHOW, LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
    assert!(said.contains("k0: qty 12, 8000 bytes\n"), "{said}");
    assert!(said.contains("k1: qty 13, 8000 bytes\n"), "{said}");
    assert!(said.contains("k7: -\n"), "{said}");
    // Twice the log, the same live records, the same limit: the peak does
    // not follow the log.
    assert!(log_len(&longer) > 2 * 250_000 - 40_000);
    let out = under_limit(&mut longer, SHOW, LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
    assert!(said.contains("k0: qty 28, 8000 bytes\n"), "{said}");
}

#[test]
fn a_snapshot_over_the_limit_opens_with_the_live_records_and_a_chunk() {
    // 30 live records of 8,000 bytes, a snapshot of about 490,000 bytes, and
    // two records after it.
    let mut host = world(30, 30, 8000, true, 2);
    let file = host.file("data/snapshot").expect("a snapshot").len();
    assert!(file > 450_000, "{file}");
    let out = under_limit(&mut host, SHOW, SNAPSHOT_LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: snapshot, 32 records\n"), "{said}");
    assert!(said.contains("k7: qty 7, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.contains("tail2: -\n"), "{said}");
}
