// SPDX-License-Identifier: Apache-2.0
//! Four more attacks on `std.store` (spec #1043, tickets #1052 to #1055),
//! each from a different side, all on the interpreter over a `FakeHost`:
//!
//! - an I/O error injected at every file operation of a run: it ends in a
//!   typed error (`S0001`) and a store that holds every acknowledged write;
//! - a seeded model test: random puts, deletes, snapshots and reopens agree
//!   with a model of a map, and a failure prints its seed;
//! - a file fuzzer: random byte flips, cuts and splices of the log and the
//!   snapshot end in a typed error or in a store that holds a prefix of
//!   the history, never in a read that no history gives;
//! - a mutation of the directory sync: with the syncs left out, the crash
//!   sweep loses an acknowledged write, so the sweep can fail.
//!
//! Seeds: `OSKA_STORE_SEEDS=<n>` runs `n` seeds of the model and fuzz
//! tests (the defaults keep a test run short), and
//! `OSKA_STORE_SEED=<s>` runs only seed `s`, to replay a failure.
//!
//! This file: the I/O error at every file operation. The crash sweeps and the
//! model test are in `store_hardening_sweeps.rs`, the file fuzzer in
//! `store_hardening_fuzz.rs`, and the record limit and the stores of earlier
//! versions in `store_hardening_limits.rs`; the helpers are in
//! `common/store_hardening.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

#[path = "common/store_hardening.rs"]
mod hardening_common;

use hardening_common::*;
use oska_run::{run, CrashHost, FakeHost};

// ---- #1052: an I/O error at every file operation --------------------------------------

/// How many acknowledged writes a printed run shows (a snapshot is not a
/// write), and the failure it shows, if any: the step and the code.
fn outcome(stdout: &str) -> (usize, Option<String>) {
    let acked = stdout.lines().filter(|l| *l == "ack").count();
    let failure = stdout
        .lines()
        .find(|l| l.starts_with("open ") || l.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string);
    (acked, failure)
}

#[test]
fn an_io_error_at_every_file_operation_ends_in_a_typed_error_and_no_lost_write() {
    let ops = io_history();
    let history = prefixes_from(&old_model(), &ops);
    let body = legacy(&writer(&ops));

    // The run with no failure: how many file operations it makes.
    let mut clean = CrashHost::new(old_world());
    let out = run(&program(&body), &mut clean, &args());
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let total = clean.operations();
    assert!(total > 15, "the run makes many file operations: {total}");

    let mut typed = 0;
    let mut silent = 0;
    let mut shown_after = std::collections::HashMap::new();
    for n in 0..total {
        let mut host = CrashHost::new(old_world()).failing_at(n);
        let out = run(&program(&body), &mut host, &args());
        assert!(
            out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
            "failing operation {n}: {out:#?}"
        );
        let (acked, failure) = outcome(&out.stdout);
        // The error is typed: an `S0001`, never a panic or a lost message.
        // One exception, and one operation only (checked below): the
        // directory listing that housekeeping of hint files (#1098) makes
        // after open is a speed-up and its failure is ignored, so the run
        // goes on, holds every write, and the store reads as the full history.
        let Some(failure) = failure else {
            silent += 1;
            assert_eq!(acked, 4, "operation {n} failed silently:\n{}", out.stdout);
            let mut after = FakeHost::from_world(host.fs().world());
            let shown = printed(&mut after, &legacy(SHOW));
            assert_eq!(history[acked].shown(), shown, "operation {n}");
            typed += 1;
            continue;
        };
        assert!(failure.ends_with("S0001"), "operation {n}: {failure}");
        typed += 1;
        // No acknowledged write is lost, and nothing else appears: the
        // store holds what was acknowledged, or that and the write that
        // failed (it may or may not have reached the file).
        // The read depends only on the files, and many failures leave the
        // same ones: each distinct set is read once.
        let mut after = FakeHost::from_world(host.fs().world());
        let files = (after.files_under("data"), after.files_under("cp"));
        let shown = shown_after
            .entry(files)
            .or_insert_with(|| printed(&mut after, &legacy(SHOW)))
            .clone();
        // The failed write is the next one, unless the failure was in the
        // open, or in the snapshot (which writes no record).
        let step = failure
            .split_once(' ')
            .and_then(|(i, _)| i.parse::<usize>().ok());
        let may_have_landed = step.is_some_and(|i| !matches!(ops[i], Op::Snapshot));
        let allowed = if may_have_landed {
            vec![&history[acked], &history[acked + 1]]
        } else {
            vec![&history[acked]]
        };
        assert!(
            allowed.iter().any(|m| m.shown() == shown),
            "operation {n}: acknowledged {acked}, but the store holds\n{shown}\nafter:\n{}",
            out.stdout
        );
    }
    assert_eq!(typed, total);
    assert_eq!(
        silent, 1,
        "exactly one operation, the hint housekeeping's directory listing, may fail without an error"
    );
}

/// The same for reads: an error while opening a store that has a log and a
/// snapshot is a typed error, or an open that still gives the right store
/// (an unreadable snapshot falls back to a log that starts at record 1).
#[test]
fn an_io_error_at_every_file_operation_of_a_read_is_typed_or_harmless() {
    let ops = [Op::Put(1, 1), Op::Put(2, 2), Op::Snapshot, Op::Put(3, 3)];
    let mut built = world();
    assert_eq!(
        printed(&mut built, &writer(&ops)),
        "ack\nack\nsnapshot\nack\ndone\n"
    );
    let full = prefixes(&ops).last().expect("a model").shown();
    let mut clean = CrashHost::new(FakeHost::from_world(built.world()));
    run(&program(SHOW), &mut clean, &args());
    let total = clean.operations();
    assert!(total >= 3, "{total}");
    for n in 0..total {
        let mut host = CrashHost::new(FakeHost::from_world(built.world())).failing_at(n);
        let out = run(&program(SHOW), &mut host, &args());
        assert!(
            out.panic.is_none() && out.exit_code == 0,
            "failing read {n}: {out:#?}"
        );
        let typed = out.stdout.starts_with("read S000") || out.stdout.starts_with("scan S000");
        assert!(
            typed || out.stdout == full,
            "failing read {n} gave a wrong store:\n{}",
            out.stdout
        );
    }
}
