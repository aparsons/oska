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
//! This file: the seeded model test.

#[path = "common/store_hardening.rs"]
mod hardening_common;

use hardening_common::*;

#[test]
fn random_puts_deletes_snapshots_and_reopens_agree_with_a_model() {
    for seed in seeds(8) {
        let mut rng = Rng(seed);
        let mut host = old_world();
        let mut model = old_model();
        let mut history: Vec<Op> = Vec::new();
        for session in 0..4 {
            let ops: Vec<Op> = (0..rng.below(8) + 2).map(|_| random_op(&mut rng)).collect();
            // The session and the reopen's read are one program: the files
            // the session leaves are what the read starts from.
            let both = printed(&mut host, &legacy(&format!("{}\n{SHOW}", writer(&ops))));
            let expected: String = ops
                .iter()
                .map(|op| match op {
                    Op::Snapshot => "snapshot\n",
                    _ => "ack\n",
                })
                .collect::<String>()
                + "done\n";
            history.extend(ops.iter().cloned());
            let (out, shown) = both.split_at(expected.len().min(both.len()));
            assert_eq!(out, expected, "seed {seed}, session {session}: {history:?}");
            for op in &ops {
                model.apply(op);
            }
            assert_eq!(
                shown,
                model.shown(),
                "seed {seed}, session {session}: the store differs from the model after {history:?} \
                 (replay with OSKA_STORE_SEED={seed})"
            );
        }
    }
}
