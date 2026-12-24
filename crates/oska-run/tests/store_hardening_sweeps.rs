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
//! This file: the crash sweeps with and without the directory syncs.

#[path = "common/store_hardening.rs"]
mod hardening_common;

use hardening_common::*;

#[test]
fn the_crash_sweep_passes_with_the_directory_syncs_and_fails_without_them() {
    let ops = io_history();
    let (crashes, lost) = crashes_that_lose_a_write(&ops, false, false);
    assert!(crashes > 20, "{crashes}");
    assert_eq!(
        lost, 0,
        "with the syncs, no crash loses an acknowledged write"
    );

    let (crashes, lost) = crashes_that_lose_a_write(&ops, true, false);
    assert!(crashes > 20, "{crashes}");
    assert!(
        lost > 0,
        "with every directory sync left out, some crash must lose an acknowledged \
         write, or the sweep cannot tell that the syncs are there ({crashes} crashes)"
    );
}
