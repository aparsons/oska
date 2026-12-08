// SPDX-License-Identifier: Apache-2.0
//! `std.store` reads a line of a log, a segment or a snapshot a chunk at a
//! time, and stops at the longest line a store writes (`MAX_LINE`, 16,781,312
//! bytes: a record of at most `json.MAX_LENGTH`, 8 MiB, as hex, and its
//! header). A person who can write the directory and has no key could
//! otherwise plant a file of any size with no line break and make an open
//! allocate it before any seal is checked. A longer line, or a torn tail
//! longer than a line can be, in the log is `S0002`; in the snapshot it makes
//! the snapshot damaged (the log stands in for it when it starts at record 1);
//! a hint file with one is ignored (`store_hint_attacks.rs`). Each program also
//! runs natively on Linux and must print the same (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segment_merge.rs"]
mod merge_common;

use merge_common::*;

/// More bytes than `MAX_LINE`, and few more.
const HUGE: usize = 16_800_000;

#[test]
fn a_tail_longer_than_any_line_is_refused_and_not_dropped_as_torn() {
    let old = old_world();
    let log = old.file("data/log").expect("a log").to_string();
    let mut host = copy(&old).with_file("data/log", &format!("{log}{}", "a".repeat(HUGE)));
    let files = without_lock(&host);
    // A reader and a writer refuse the store, and the file is as it was (a
    // torn tail shorter than a line is cut back by a writer, not this one).
    let both = format!("{}\n{}", read_old(), writing(&put("k6", 1)));
    let out = stdout(&mut host, &both);
    let refused: Vec<&str> = out.lines().collect();
    assert_eq!(refused.len(), 2, "{out}");
    for line in refused {
        assert!(
            line.starts_with("S0002 ") && line.contains("is longer than the 16781312 bytes"),
            "{out}"
        );
    }
    assert_eq!(without_lock(&host), files);
}

#[test]
fn a_closed_segment_with_a_line_longer_than_any_is_refused() {
    let big = format!("{}\n", "a".repeat(HUGE));
    let mut host = copy(&segmented()).with_file(&format!("data/{SEG_7}"), &big);
    let out = stdout(&mut host, &format!("{}\n{VERIFY}", read_old()));
    assert!(
        out.starts_with("S0002 ") && out.contains("is longer than the 16781312 bytes"),
        "{out}"
    );
    assert!(out.ends_with("verify S0002\n"), "{out}");
}

const OPENED: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("{how}")?
        }
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

#[test]
fn a_snapshot_with_a_line_longer_than_any_is_damaged_and_the_log_stands_in() {
    // A snapshot of one huge line with no break: the old store starts at
    // record 1, so it is read from its log, and the open says why the
    // snapshot was not used. `verify` says the same.
    let mut host = copy(&old_world()).with_file("data/snapshot", &"a".repeat(HUGE));
    let out = stdout(&mut host, &format!("{OPENED}\n{REPORT}"));
    let mut said = out.lines();
    let opened = said.next().expect("opened");
    assert!(
        opened.starts_with("log (the snapshot is damaged: line 1: a line is longer than"),
        "{out}"
    );
    let report = said.next().expect("report");
    assert!(
        report.starts_with("{\"ok\":false,") && report.contains("\"code\":\"S0013\""),
        "{out}"
    );
}

const REPORT: &str = r#"    match store.verify(read, key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("verify {code}")?
        }
    }"#;
