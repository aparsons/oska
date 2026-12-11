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
//! This file: the crash sweep of writing a hint.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;
use crate::common::{for_each_parallel, run_interpreted};
use hint_common::*;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

/// What recovering from one set of files gave.
struct Recovery {
    open: String,
    opened: String,
    large: String,
    full: String,
    again: String,
    unchanged: bool,
}

// ---- a crash ----------------------------------------------------------------------------------

/// What the store holds after the first `n` of the crash program's puts,
/// over the old store (`k1=3`, `k3=4`).
fn state_after(n: usize) -> String {
    let puts = [("k4", 10), ("k5", 11), ("k4", 12), ("k2", 13)];
    let mut state: BTreeMap<&str, i64> = BTreeMap::from([("k1", 3), ("k3", 4)]);
    for (key, qty) in &puts[..n] {
        state.insert(key, *qty);
    }
    let mut keys: Vec<&str> = Vec::new();
    for key in ["k1", "k2", "k3", "k4", "k5"] {
        if state.contains_key(key) {
            keys.push(key);
        }
    }
    let mut out = String::new();
    for key in [
        "k1",
        "k2",
        "k3",
        "k4",
        "k5",
        "k6",
        "k7",
        "k8",
        "k9",
        "customer-ledger-7",
    ] {
        match state.get(key) {
            Some(qty) => {
                let name = if key == "k1" || key == "k3" {
                    // The old records' own names.
                    format!(" {key}")
                } else {
                    format!(" SECRET-VALUE-{key}")
                };
                out.push_str(&format!("{key}={qty}{name}\n"));
            }
            None => out.push_str(&format!("{key}=-\n")),
        }
    }
    out.push_str(&format!("len {}\n", state.len()));
    out
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

#[test]
fn a_crash_at_each_step_of_writing_a_hint_leaves_a_store_that_opens() {
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}{}",
        limit(1),
        "        let _ = st.put(\"k4\", Item(name: \"SECRET-VALUE-k4\", qty: 10))\n        let _ = io.println(\"ack 1\")\n",
        "        let _ = st.put(\"k5\", Item(name: \"SECRET-VALUE-k5\", qty: 11))\n        let _ = io.println(\"ack 2\")\n",
        "        let _ = st.put(\"k4\", Item(name: \"SECRET-VALUE-k4\", qty: 12))\n        let _ = io.println(\"ack 3\")\n",
        "        let _ = st.put(\"k2\", Item(name: \"SECRET-VALUE-k2\", qty: 13))\n        let _ = io.println(\"ack 4\")\n",
        NOTHING,
    );
    let mut host = CrashHost::new(old_world());
    let out = run(
        &program(&writing(&ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(
        acked(&out.stdout.lines().map(str::to_string).collect::<Vec<_>>()),
        4,
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut with_hint_tmp = 0;
    // The distinct states, and the distinct sets of files among them: what
    // recovery gives depends on the files and not on how many writes were
    // acknowledged, so each set recovers once, on its own thread.
    let mut states: Vec<(usize, String, BTreeMap<String, String>)> = Vec::new();
    let mut to_recover: BTreeMap<BTreeMap<String, String>, FakeHost> = BTreeMap::new();
    recording.for_each_crash(Tears::Half, |crash| {
        let n = acked(&crash.printed);
        let files = crash.fs.files_under("data");
        if !seen.insert((n, files.clone())) {
            return;
        }
        crashes += 1;
        if files.contains_key("hint.tmp") {
            with_hint_tmp += 1;
        }
        to_recover
            .entry(files.clone())
            .or_insert_with(|| copy(&crash.fs));
        states.push((n, crash.describe(), files));
    });
    let recoveries: Mutex<HashMap<BTreeMap<String, String>, Recovery>> = Mutex::new(HashMap::new());
    for_each_parallel(to_recover.into_iter().collect(), |(files, crashed)| {
        // Recover: a writer on demand opens (making the hints that are
        // missing), then the store is read on demand and the old way.
        let mut fs = crashed;
        let open = run_interpreted(&mut fs, &program(&writing(NOTHING)), &[]);
        let large = run_interpreted(&mut fs, &program(&read_large()), &[]);
        let full = run_interpreted(&mut fs, &program(&read_full()), &[]);
        // And what it left is a store whose hints check: a second open
        // rebuilds nothing and leaves every file as it was.
        let before = fs.files_under("data");
        let again = run_interpreted(&mut fs, &program(&writing(NOTHING)), &[]);
        let recovery = Recovery {
            open: format!("{open:#?}"),
            opened: open.stdout,
            large: large.stdout,
            full: full.stdout,
            again: again.stdout,
            unchanged: fs.files_under("data") == before,
        };
        recoveries
            .lock()
            .expect("the results")
            .insert(files, recovery);
    });
    let recoveries = recoveries.into_inner().expect("the results");
    for (n, describe, files) in states {
        let recovery = &recoveries[&files];
        assert_eq!(recovery.opened, "done\n", "{describe}: {}", recovery.open);
        assert_eq!(recovery.large, recovery.full, "{describe}");
        let large = &recovery.large;
        let allowed: Vec<String> = (n..=4).map(state_after_scan).collect();
        assert!(
            allowed.contains(large),
            "after {describe}: acknowledged {n}, recovered\n{large}\nfiles: {:?}",
            files.keys().collect::<Vec<_>>()
        );
        assert_eq!(recovery.again, "done\n");
        assert!(recovery.unchanged, "{describe}");
    }
    assert!(crashes > 20, "{crashes}");
    assert!(with_hint_tmp >= 1, "no crash fell inside a hint's writing");
}

/// `state_after` with the rows of a scan: the keys in the order of their
/// first write.
fn state_after_scan(n: usize) -> String {
    let base = state_after(n);
    let mut order: Vec<&str> = vec!["k1", "k3"];
    for key in ["k4", "k5", "k4", "k2"].iter().take(n) {
        if !order.contains(key) {
            order.push(key);
        }
    }
    let mut out = base;
    for key in order {
        out.push_str(&format!("row {key}\n"));
    }
    out
}
