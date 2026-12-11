// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot and fast open (#851, spec #842, ADR 0040): a
//! sealed snapshot of the live records lets the log's front be dropped, and
//! opening reads the snapshot and only the tail of the log. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: the crash during the recovery after a snapshot.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_snapshot.rs"]
mod snapshot_common;

use common::{for_each_parallel, run_interpreted};
use oska_run::{run, CrashHost, FakeHost, Tears};
use snapshot_common::*;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

#[test]
fn a_crash_while_recovering_after_a_snapshot_still_recovers_to_the_prefix() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let recording = host.into_recording();
    // Many crashes leave the same files: each distinct state is recovered
    // once, which keeps the walk short.
    let mut seen_first = HashSet::new();
    let mut firsts = Vec::new();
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
        firsts.push((n, crash.describe(), copy(&crash.fs)));
    });
    // Recover each on a crash host that also takes a snapshot, and crash
    // that recovery everywhere: the second crashes, each on its own world.
    let seconds: Mutex<Vec<Second>> = Mutex::new(Vec::new());
    for_each_parallel(firsts, |(n, first, crashed)| {
        let mut again = CrashHost::new(crashed);
        let out = run_interpreted(&mut again, &program(&legacy(&writing(SNAPSHOT))), &[]);
        assert_eq!(out.stdout, "done\n", "{out:#?}");
        let mut found = Vec::new();
        again
            .into_recording()
            .for_each_crash(Tears::None, |second| {
                found.push(Second {
                    n,
                    describe: format!("{first} then {}", second.describe()),
                    files: files_of(&second.fs),
                    fs: copy(&second.fs),
                });
            });
        seconds.lock().expect("the results").append(&mut found);
    });
    let mut seen_second = HashSet::new();
    let mut states = Vec::new();
    let mut to_recover: HashMap<Files, FakeHost> = HashMap::new();
    for second in seconds.into_inner().expect("the results") {
        if !seen_second.insert((second.n, second.files.clone())) {
            continue;
        }
        // What recovery gives depends on the files and not on how many
        // writes were acknowledged, so each distinct set of files recovers
        // once.
        to_recover.entry(second.files.clone()).or_insert(second.fs);
        states.push((second.n, second.describe, second.files));
    }
    let second_crashes = states.len();
    let recoveries: Mutex<HashMap<Files, (String, String)>> = Mutex::new(HashMap::new());
    for_each_parallel(to_recover.into_iter().collect(), |(files, crashed)| {
        let recovery = recovered(crashed);
        recoveries
            .lock()
            .expect("the results")
            .insert(files, recovery);
    });
    let recoveries = recoveries.into_inner().expect("the results");
    for (n, describe, files) in states {
        let (state, opened) = &recoveries[&files];
        let allowed: Vec<String> = (n..=4).map(state_after).collect();
        assert!(
            allowed.contains(state) && !opened.contains("damaged"),
            "after {describe}: acknowledged {n}, recovered\n{opened}\n{state}"
        );
    }
    assert!(second_crashes > 20, "{second_crashes}");
}

/// The files of a crash that a recovery reads or replaces.
type Files = Vec<Option<String>>;

/// A crash of the recovery of a crash.
struct Second {
    n: usize,
    describe: String,
    files: Files,
    fs: FakeHost,
}
