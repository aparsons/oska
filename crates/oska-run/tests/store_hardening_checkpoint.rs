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
//! This file: the crash sweep on a store with a checkpoint.

#[path = "common/store_hardening.rs"]
mod hardening_common;

use hardening_common::*;

/// The same sweep on a new store with a checkpoint, over two puts: a crash
/// anywhere, creation and both commits included, recovers to a store that
/// holds every acknowledged write and, once a writer has reopened it, reads
/// under the checkpoint. A short history, because every step signs and
/// verifies.
#[test]
fn the_crash_sweep_on_a_store_with_a_checkpoint_loses_no_acknowledged_write() {
    let ops = [Op::Put(1, 1), Op::Put(2, 2)];
    let (crashes, lost) = crashes_that_lose_a_write(&ops, false, true);
    assert!(crashes > 10, "{crashes}");
    assert_eq!(lost, 0, "no crash loses an acknowledged write");
}
