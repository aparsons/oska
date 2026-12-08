// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot and fast open (#851, spec #842, ADR 0040): a
//! sealed snapshot of the live records lets the log's front be dropped, and
//! opening reads the snapshot and only the tail of the log. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: the crash during the recovery after a snapshot.

mod common;
#[path = "common/store_snapshot.rs"]
mod snapshot_common;

use oska_run::{run, CrashHost, Tears};
use snapshot_common::*;

#[test]
fn a_crash_while_recovering_after_a_snapshot_still_recovers_to_the_prefix() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let recording = host.into_recording();
    let mut second_crashes = 0;
    // Many crashes leave the same files: each distinct state is recovered
    // once, which keeps the walk short.
    let mut seen_first = std::collections::HashSet::new();
    let mut seen_second = std::collections::HashSet::new();
    recording.for_each_crash(Tears::None, |crash| {
        // The crashes after the first snapshot's first step are the ones
        // whose recovery has a snapshot to read or to replace.
        if crash.fs.file("data/snapshot").is_none() && crash.fs.file("data/snapshot.tmp").is_none()
        {
            return;
        }
        let n = acked(&crash.printed);
        if !seen_first.insert((n, files_of(&crash.fs))) {
            return;
        }
        // Recover on a crash host that also takes a snapshot, and crash
        // that recovery everywhere.
        let mut again = CrashHost::new(copy(&crash.fs));
        let out = run(
            &program(&legacy(&writing(SNAPSHOT))),
            &mut again,
            &["prog.osk".to_string()],
        );
        assert_eq!(out.stdout, "done\n", "{out:#?}");
        again
            .into_recording()
            .for_each_crash(Tears::None, |second| {
                if !seen_second.insert((n, files_of(&second.fs))) {
                    return;
                }
                second_crashes += 1;
                let (state, opened) = recovered(copy(&second.fs));
                let allowed: Vec<String> = (n..=4).map(state_after).collect();
                assert!(
                    allowed.contains(&state) && !opened.contains("damaged"),
                    "after {} then {}: acknowledged {n}, recovered\n{opened}\n{state}",
                    crash.describe(),
                    second.describe()
                );
            });
    });
    assert!(second_crashes > 20, "{second_crashes}");
}
