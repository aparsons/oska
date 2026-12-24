// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot policy (#1087, spec #1045, ADR 0040): a commit
//! takes a snapshot by itself once N records or M bytes of log lines were
//! written since the last one, in the order of an explicit `snapshot()`
//! (`formal/tla/store-log.md`). The ordinary tests are programs that also run
//! natively on Linux and must print the same (`common/mod.rs`); the crash
//! tests run on the interpreter over `oska_run::CrashHost`, crash the
//! sequence at every boundary of an automatic snapshot, and open what is left.
//!
//! This file: the crash sweeps.

mod common;
#[path = "common/store_snapshot_policy.rs"]
mod policy_common;

use common::run_interpreted;
use oska_run::{run, CrashHost, FakeHost, Tears};
use policy_common::*;

/// The files a crash leaves that a recovery reads or replaces. Crash points
/// that leave the same ones recover the same, so a sweep recovers each set
/// once.
fn files_of(fs: &FakeHost) -> Vec<Option<String>> {
    [
        "data/log",
        "data/log.tmp",
        "data/snapshot",
        "data/snapshot.tmp",
    ]
    .into_iter()
    .map(|name| fs.file(name).map(str::to_string))
    .collect()
}

#[test]
fn a_crash_at_every_step_of_an_automatic_snapshot_leaves_a_store_that_opens() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout.lines().count(), 6, "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut after_tmp = 0;
    let mut after_rename = 0;
    let mut trimmed = 0;
    let mut recoveries = std::collections::HashMap::new();
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let n = acked(&crash.printed);
        let (state, opened) = recoveries
            .entry(files_of(&crash.fs))
            .or_insert_with(|| recovered(copy(&crash.fs)))
            .clone();
        let allowed: Vec<String> = (n..=5).map(state_after).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}",
            crash.describe()
        );
        assert!(
            !opened.contains("damaged"),
            "after {}: {opened}",
            crash.describe()
        );
        // Every step of the order was reached: the temporary file, the
        // renamed snapshot with the log not yet trimmed, and the trim.
        if crash.fs.file("data/snapshot.tmp").is_some() {
            after_tmp += 1;
        }
        let log = crash.fs.file("data/log").unwrap_or("");
        let first = log.split_once('\n').map(|(line, _)| line);
        let front_dropped = first.is_some_and(|line| !line.contains("\"seq\":1,"));
        if crash.fs.file("data/snapshot").is_some() && !front_dropped {
            after_rename += 1;
        }
        if front_dropped {
            trimmed += 1;
            assert!(
                crash.fs.file("data/snapshot").is_some(),
                "after {}: the log's front is gone and no snapshot is",
                crash.describe()
            );
        }
    });
    assert!(crashes > 40, "every step has crashes: {crashes}");
    assert!(after_tmp > 0, "some crash leaves the temporary snapshot");
    assert!(after_rename > 0, "some crash falls before the trim");
    assert!(trimmed > 0, "some crash falls after the trim");
}

#[test]
fn a_crash_while_recovering_a_store_that_the_policy_snapshotted_still_recovers() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let recording = host.into_recording();
    let mut second_crashes = 0;
    // Each recovery is walked at every boundary, which takes minutes, so a
    // set of files that an earlier crash left (with as many writes
    // acknowledged) is not walked again, and nor is one the walk left twice.
    let mut seen = std::collections::HashSet::new();
    let mut seen_second = std::collections::HashSet::new();
    let mut recoveries = std::collections::HashMap::new();
    recording.for_each_crash(Tears::None, |crash| {
        let n = acked(&crash.printed);
        if !seen.insert((n, files_of(&crash.fs))) {
            return;
        }
        // Recover on a crash host that puts one more record, which may
        // be the one that makes the policy snapshot, and crash that too.
        let mut again = CrashHost::new(copy(&crash.fs));
        let out = run_interpreted(
            &mut again,
            &program(&writing(Some((2, 0)), &put("k5", 5))),
            &[],
        );
        assert_eq!(out.stdout, "done\n", "{out:#?}");
        again
            .into_recording()
            .for_each_crash(Tears::None, |second| {
                second_crashes += 1;
                let files = files_of(&second.fs);
                if !seen_second.insert((n, files.clone())) {
                    return;
                }
                // What recovery gives depends on the files and not on how
                // many writes were acknowledged, so each distinct set of
                // files recovers once.
                let (state, opened) = recoveries
                    .entry(files)
                    .or_insert_with(|| recovered(copy(&second.fs)))
                    .clone();
                let allowed: Vec<String> = (n..=5).map(state_after).collect();
                // The extra put is `k5`, whether or not the first run got that far.
                let with_k5 = |s: &String| s.replace("k5=-\n", "k5=5\n");
                assert!(
                    (allowed.contains(&state) || allowed.iter().map(with_k5).any(|s| s == state))
                        && !opened.contains("damaged"),
                    "after {} then {}: acknowledged {n}, recovered\n{opened}\n{state}",
                    crash.describe(),
                    second.describe()
                );
            });
    });
    assert!(second_crashes > 20, "{second_crashes}");
}
