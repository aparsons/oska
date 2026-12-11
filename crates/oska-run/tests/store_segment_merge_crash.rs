// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s merge of closed segments (#1097, spec #1045, ADR 0054):
//! `Store.merge` replaces the closed segments by one that holds only the live
//! records, each run of dropped records left as one sealed skip line that
//! names the hash at its end, so the chain, the sequence numbers and the
//! signed checkpoint hold as before. The order is the snapshot's (write
//! `merge.tmp`, sync, rename, sync the directory, remove the other inputs
//! oldest first), and a crash at any step leaves a store that opens with
//! every live record. A merge never mixes labels in one block. The programs
//! are Oska programs; the ordinary tests also run natively on Linux and must
//! print the same (`common/mod.rs`), and the crash sweeps run on the
//! interpreter over `oska_run::CrashHost`.
//!
//! Signing is slow in the interpreter, so the crash sweeps run on a store
//! made before checkpoints (`fixtures/store_v0_log`: five records, key
//! "hardening key"), as `store_segments.rs` does; the protected attacks share
//! one store that is built once.
//!
//! This file: the crash sweeps.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segment_merge.rs"]
mod merge_common;

use common::{for_each_parallel, run_interpreted};
use merge_common::*;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

/// The files of the store's directory, by name.
type Files = BTreeMap<String, String>;

// ---- crash -----------------------------------------------------------------------------

/// What the store holds after the first `n` puts of the crash program, over
/// the old store (`k1=3`, `k3=4`).
fn state_after(n: usize) -> String {
    let puts = [("k4", 10), ("k5", 11), ("k4", 12), ("k2", 13), ("k6", 14)];
    let mut state: BTreeMap<&str, i64> = BTreeMap::from([("k1", 3), ("k3", 4)]);
    for (key, qty) in &puts[..n] {
        state.insert(key, *qty);
    }
    let mut text = String::new();
    for key in ["k1", "k2", "k3", "k4", "k5", "k6"] {
        match state.get(key) {
            Some(qty) => text.push_str(&format!("{key}={qty}\n")),
            None => text.push_str(&format!("{key}=-\n")),
        }
    }
    format!("{text}len {}\n", state.len())
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// The old store, four puts that each close the segment before them, a
/// merge, then one more put.
fn crash_program() -> String {
    let ops = r#"        st.segment_after(1)
        let _ = st.put("k4", Item(name: "k4", qty: 10))
        let _ = io.println("ack 1")
        let _ = st.put("k5", Item(name: "k5", qty: 11))
        let _ = io.println("ack 2")
        let _ = st.put("k4", Item(name: "k4", qty: 12))
        let _ = io.println("ack 3")
        let _ = st.put("k2", Item(name: "k2", qty: 13))
        let _ = io.println("ack 4")
        let _ = st.merge()
        let _ = io.println("merged")
        let _ = st.put("k6", Item(name: "k6", qty: 14))
        let _ = io.println("ack 5")"#;
    program(&writing(ops))
}

/// The state after the crash that a reader sees, then the state after a
/// writer opens it, puts one more record (`k5=99`) and the store is read,
/// then what `verify` says.
fn recovered(fs: FakeHost) -> (String, String, String) {
    let mut host = fs;
    let seen = run_interpreted(&mut host, &program(&read_old()), &[]);
    assert_eq!(seen.exit_code, 0, "{seen:#?}");
    let ops = format!("{TINY}{}", put("k5", 99));
    let open = run_interpreted(&mut host, &program(&writing(&ops)), &[]);
    assert_eq!(open.stdout, "done\n", "recovery open: {open:#?}");
    let shown = run_interpreted(&mut host, &program(&read_old()), &[]);
    assert_eq!(shown.exit_code, 0, "{shown:#?}");
    let verified = run_interpreted(&mut host, &program(VERIFY), &[]);
    (seen.stdout, shown.stdout, verified.stdout)
}

fn with_k5(state: &str) -> String {
    let mut out = String::new();
    let mut live = 0;
    for line in state.lines() {
        if line.starts_with("len ") {
            continue;
        }
        if line.starts_with("k5=") {
            out.push_str("k5=99\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
        if !line.ends_with('-') {
            live += 1;
        }
    }
    if state.contains("k5=-") {
        live += 1;
    }
    format!("{out}len {live}\n")
}

#[test]
fn a_crash_at_each_step_of_a_merge_leaves_a_store_that_opens_with_every_live_record() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(
        acked(&out.stdout.lines().map(str::to_string).collect::<Vec<_>>()),
        5,
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut during = 0;
    let mut stale_left = 0;
    let mut steps = SweepSteps::default();
    // The distinct states, and the distinct sets of files among them: what
    // recovery gives depends on the files and not on how many writes were
    // acknowledged, so each set recovers once, on its own thread.
    let mut states: Vec<(usize, String, Files)> = Vec::new();
    let mut to_recover: BTreeMap<Files, FakeHost> = BTreeMap::new();
    recording.for_each_crash(Tears::Half, |crash| {
        steps.note(crash);
        let n = acked(&crash.printed);
        let merged = crash.printed.iter().any(|l| l == "merged");
        let files = crash.fs.files_under("data");
        if !seen.insert((n, merged, files.clone())) {
            return;
        }
        crashes += 1;
        if files.contains_key("merge.tmp") {
            during += 1;
        }
        // The files a crash left: after the merge's rename, inputs that the
        // merged segment holds whole.
        let names = segments(&crash.fs);
        let output = crash
            .fs
            .file("data/log")
            .is_some_and(|text| text.lines().any(is_skip));
        if output && names.len() > 2 {
            stale_left += 1;
        }
        to_recover
            .entry(files.clone())
            .or_insert_with(|| copy(&crash.fs));
        states.push((n, crash.describe(), files));
    });
    let recoveries: Mutex<HashMap<Files, (String, String, String)>> = Mutex::new(HashMap::new());
    for_each_parallel(to_recover.into_iter().collect(), |(files, crashed)| {
        let recovery = recovered(crashed);
        recoveries
            .lock()
            .expect("the results")
            .insert(files, recovery);
    });
    let recoveries = recoveries.into_inner().expect("the results");
    for (n, describe, files) in states {
        let (seen_state, state, verified) = &recoveries[&files];
        let allowed: Vec<String> = (n..=5).map(state_after).collect();
        assert!(
            allowed.contains(seen_state),
            "after {describe}: acknowledged {n}, a reader read\n{seen_state}\nfiles: {:?}",
            files.keys().collect::<Vec<_>>()
        );
        let allowed: Vec<String> = (n..=5).map(|j| with_k5(&state_after(j))).collect();
        assert!(
            allowed.contains(state),
            "after {describe}: acknowledged {n}, recovered\n{state}\nfiles: {:?}",
            files.keys().collect::<Vec<_>>()
        );
        assert_eq!(verified, "verify ok\n", "after {describe}");
    }
    assert!(crashes > 25, "{crashes}");
    assert!(during > 2, "a crash with `merge.tmp` on disk: {during}");
    assert!(stale_left > 0, "a crash that left merged-away inputs");
    steps.assert_named_steps(3);
}

#[test]
fn inputs_that_a_crash_left_beside_the_merged_segment_are_ignored_and_removed_by_a_writer() {
    // The state after the merge's rename and before the removals: the merged
    // segment and every input beside it, and a `merge.tmp`.
    let before = segmented();
    let mut host = copy(&merged());
    for name in [SEG_6, SEG_7, SEG_8, SEG_9] {
        host = host.with_file(
            &format!("data/{name}"),
            before.file(&format!("data/{name}")).expect("input"),
        );
    }
    host = host.with_file("data/merge.tmp", "garbage");
    assert_eq!(segments(&host).len(), 6);
    // A reader ignores them and reads the merged segment's records.
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    assert_eq!(segments(&host).len(), 6, "a reader removes nothing");
    // A writer removes them, durably, and goes on.
    assert_eq!(stdout(&mut host, &writing(&put("k6", 60))), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_10]);
    assert!(host.file("data/merge.tmp").is_none());
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=14\nk3=4\nk4=13\nk5=11\nk6=60\nlen 6\n"
    );
    // An input that is not inside the merged segment is not ignored: this
    // one starts before the merged segment ends and runs past it.
    let long = format!(
        "{}{}",
        before.file("data/log.000000000009").expect("input"),
        before.file("data/log.000000000010").expect("input")
    );
    let mut host = copy(&merged()).with_file("data/log.000000000009", &long);
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0002 "), "{out}");
}
