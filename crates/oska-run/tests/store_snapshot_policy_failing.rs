// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot policy (#1087, spec #1045, ADR 0040): a commit
//! takes a snapshot by itself once N records or M bytes of log lines were
//! written since the last one, in the order of an explicit `snapshot()`
//! (`formal/tla/store-log.md`). The ordinary tests are programs that also run
//! natively on Linux and must print the same (`common/mod.rs`); the crash
//! tests run on the interpreter over `oska_run::CrashHost`, crash the
//! sequence at every boundary of an automatic snapshot, and open what is left.
//!
//! This file: a snapshot that fails after the write it follows was
//! acknowledged.

mod common;
#[path = "common/store_snapshot_policy.rs"]
mod policy_common;

use oska_run::{run, CrashHost};
use policy_common::*;

/// Two puts with a snapshot after every two records; each put prints `ack`
/// when it returns `Ok`, and `err` with the error code when it does not.
fn failing_program() -> String {
    let ops: String = (1..=2)
        .map(|i| {
            format!(
                "        match st.put(\"k{i}\", Item(name: \"k{i}\", qty: {i})) {{\n            Ok(_) => {{ let _ = io.println(\"ack {i}\") }}\n            Err(e) => {{ let c = e.code()\n                let _ = io.println(\"err {i} {{c}}\") }}\n        }}\n"
            )
        })
        .collect();
    program(&writing(Some((2, 0)), &ops))
}

#[test]
fn a_failed_automatic_snapshot_leaves_the_acknowledged_write_and_a_valid_store() {
    let mut clean = CrashHost::new(world());
    let out = run(&failing_program(), &mut clean, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "ack 1\nack 2\ndone\n", "{out:#?}");
    let total = clean.operations();
    let mut failed_snapshots = 0;
    for n in 0..total {
        let mut host = CrashHost::new(world()).failing_at(n);
        let out = run(&failing_program(), &mut host, &["prog.osk".to_string()]);
        assert!(
            out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
            "failing operation {n}: {out:#?}"
        );
        let acked = |i: usize| out.stdout.contains(&format!("ack {i}\n"));
        // A failure before the first put is acknowledged is the I/O-error
        // test's (store_hardening.rs), which stops at the first error.
        if !acked(1) {
            continue;
        }
        let (state, opened) = recovered(copy(host.fs()));
        assert!(
            !opened.contains("damaged"),
            "operation {n}: {opened}\n{}",
            out.stdout
        );
        // Every acknowledged put is there; a put that failed may or may
        // not be; nothing else is.
        for (line, i) in state.lines().zip(1..) {
            let here = format!("k{i}={i}");
            let ok = if i > 2 {
                line == format!("k{i}=-")
            } else if acked(i) {
                line == here
            } else {
                line == here || line == format!("k{i}=-")
            };
            assert!(
                ok,
                "operation {n}: recovered\n{state}\nprinted:\n{}",
                out.stdout
            );
        }
        // The failure that the policy swallows: the second put is
        // acknowledged, and no snapshot exists.
        if acked(1) && acked(2) && host.fs().file("data/snapshot").is_none() {
            failed_snapshots += 1;
            assert_eq!(state, state_after(2), "operation {n}");
        }
    }
    assert!(
        failed_snapshots > 0,
        "some failing operation is in the snapshot, after the acknowledged put"
    );
}
