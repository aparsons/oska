// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot and fast open (#851, spec #842, ADR 0040): a
//! sealed snapshot of the live records lets the log's front be dropped, and
//! opening reads the snapshot and only the tail of the log. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: the crash tests, run on the interpreter over
//! `oska_run::CrashHost`, which walk every crash of the sequence in
//! `formal/tla/store-log.md`: write the temporary snapshot, sync it, rename
//! it, sync the directory, then drop the log's front.

mod common;
#[path = "common/store_snapshot.rs"]
mod snapshot_common;

use oska_run::{run, CrashHost, Tears};
use snapshot_common::*;

#[test]
fn a_crash_at_every_write_boundary_of_a_snapshot_recovers_to_a_prefix_of_the_acknowledged_writes() {
    let mut host = CrashHost::new(old_world());
    let src = crash_program();
    let out = run(&src, &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout.lines().count(), 6, "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut from_snapshot = 0;
    let mut from_log = 0;
    let mut trimmed = 0;
    // Crash points that leave the same files recover the same, so each set
    // of files is recovered once.
    let mut recoveries = std::collections::HashMap::new();
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let n = acked(&crash.printed);
        let (state, opened) = recoveries
            .entry(files_of(&crash.fs))
            .or_insert_with(|| recovered(copy(&crash.fs)))
            .clone();
        let allowed: Vec<String> = (n..=4).map(state_after).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}",
            crash.describe()
        );
        // A crash never leaves a bad snapshot: a rename waits for the sync
        // of its data, so the fallback never has to run.
        assert!(
            !opened.contains("damaged"),
            "after {}: {opened}",
            crash.describe()
        );
        if opened == "opened: snapshot" {
            from_snapshot += 1;
        } else {
            from_log += 1;
        }
        // The log's front is dropped only once a snapshot is there to take
        // over: a log that starts after record 1 has its snapshot.
        let log = crash.fs.file("data/log").unwrap_or("");
        let first_line = log.split_once('\n').map(|(line, _)| line);
        if first_line.is_some_and(|line| !line.contains("\"seq\":1,")) {
            trimmed += 1;
            assert!(
                crash.fs.file("data/snapshot").is_some(),
                "after {}: the log's front is gone and no snapshot is",
                crash.describe()
            );
        }
    });
    assert!(crashes > 40, "every step has crashes: {crashes}");
    assert!(
        from_snapshot > 0 && from_log > 0,
        "{from_snapshot} {from_log}"
    );
    assert!(trimmed > 0, "some crash falls after the log was trimmed");
}

#[test]
fn renaming_a_snapshot_before_syncing_its_data_would_be_caught_by_the_same_test() {
    // The same walk over a program that skips the sync of the temporary
    // file (the broken model `StoreLogRenameFirst`): some crash leaves a
    // snapshot name with torn data.
    let src = program(
        r#"    let tmp = Path.new("snapshot.tmp")
    dir.write(tmp, "0123456789")?
    dir.rename(tmp, Path.new("snapshot"))?
    dir.sync()?"#,
    );
    let mut host = CrashHost::new(world());
    let out = run(&src, &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut torn = 0;
    host.into_recording().for_each_crash(Tears::Every, |crash| {
        if crash
            .fs
            .file("data/snapshot")
            .is_some_and(|t| t != "0123456789")
        {
            torn += 1;
        }
    });
    assert!(torn > 0);
}
