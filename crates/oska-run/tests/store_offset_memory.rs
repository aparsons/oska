// SPDX-License-Identifier: Apache-2.0
//! `std.store` reads its values on demand (#1096, spec #1045, ADR 0054): a
//! store whose live records are over the interpreter's memory limit opens and
//! serves reads under it, where the same store opened as before does not fit
//! (`--max-memory`, as `store_streaming_replay.rs` does). The records are
//! written once for the file, under the interpreter, which is slow, so these
//! are the two tests of `store_offset_index.rs` that need them. The helpers
//! are in `common/store_offset_index.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_offset_index.rs"]
mod offset_common;

use offset_common::*;

#[test]
fn a_store_larger_than_the_memory_limit_opens_and_serves_reads() {
    // 20 live records of 8,000 bytes each, over 320,000 bytes of log.
    let mut host = world_with(LIVE, LIVE, SIZE, false, 2);
    let log = host.file("data/log").expect("a log").len();
    assert!(log > LIVE * 2 * SIZE, "{log}");
    // Opened as before, the live records do not fit.
    let eager = under_limit(&mut host, &show(READ_EAGER), LIMIT);
    assert!(
        eager.panic.is_some() || eager.exit_code != 0,
        "the live records fit the limit, so the test shows nothing: {eager:#?}"
    );
    // Opened on demand, the same store opens and reads under the same limit.
    let out = under_limit(&mut host, &show(READ_LARGE), LIMIT);
    let said = fine(&out);
    assert!(said.starts_with("opened: log, 22 records\n"), "{said}");
    assert!(said.contains("k0: qty 0, 8000 bytes\n"), "{said}");
    assert!(said.contains("k19: qty 19, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.contains("tail2: -\n"), "{said}");
    assert!(said.contains("nothing: -\n"), "{said}");
    assert!(said.contains("label k1: untrusted\n"), "{said}");
    // The scan read each of the 22 records, one at a time, and kept the one it matched.
    assert!(said.ends_with("scan: 1 rows\n"), "{said}");
}

#[test]
fn a_snapshot_larger_than_the_limit_opens_on_demand_and_a_record_is_read_from_its_line() {
    let mut host = world_with(LIVE, LIVE, SIZE, true, 2);
    let file = host.file("data/snapshot").expect("a snapshot").len();
    assert!(file > LIVE * 2 * SIZE, "{file}");
    let out = under_limit(&mut host, &show(READ_LARGE), LIMIT);
    let said = fine(&out);
    assert!(said.starts_with("opened: snapshot, 22 records\n"), "{said}");
    assert!(said.contains("k19: qty 19, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.ends_with("scan: 1 rows\n"), "{said}");
}
