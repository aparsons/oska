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
//! This file: the file fuzzer.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

#[path = "common/store_hardening.rs"]
mod hardening_common;

use hardening_common::*;
use oska_run::FakeHost;

// ---- #1054: a file fuzzer ---------------------------------------------------------------

/// The history that the fuzzer damages: it has a snapshot in the middle, so
/// both files matter.
fn fuzz_history() -> Vec<Op> {
    vec![
        Op::Put(1, 1),
        Op::Put(2, 2),
        Op::Put(3, 3),
        Op::Delete(1),
        Op::Snapshot,
        Op::Put(4, 4),
        Op::Put(2, 22),
    ]
}

/// A damaged copy of `text`: bytes flipped, the text cut, or a stretch
/// removed or copied to another place (a splice).
fn damaged(rng: &mut Rng, text: &str, other: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    if bytes.is_empty() {
        return String::new();
    }
    match rng.below(5) {
        0 => {
            // Flip one bit of one byte.
            let at = rng.below(bytes.len());
            bytes[at] ^= 1 << rng.below(7);
        }
        1 => {
            // Replace one byte with another hex digit or a letter.
            let at = rng.below(bytes.len());
            bytes[at] = b"0123456789abcdefxyz \n"[rng.below(21)];
        }
        2 => {
            // Cut at a random place.
            bytes.truncate(rng.below(bytes.len()));
        }
        3 => {
            // Remove a stretch.
            let from = rng.below(bytes.len());
            let to = (from + 1 + rng.below(40)).min(bytes.len());
            bytes.drain(from..to);
        }
        _ => {
            // Splice in a stretch of the other file at a random place.
            let src = other.as_bytes();
            if !src.is_empty() {
                let from = rng.below(src.len());
                let to = (from + 1 + rng.below(60)).min(src.len());
                let at = rng.below(bytes.len() + 1);
                let piece = src[from..to].to_vec();
                bytes.splice(at..at, piece);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn damaged_files_end_in_a_typed_error_or_a_store_that_some_history_gives() {
    let ops = fuzz_history();
    let history = prefixes(&ops);
    // Built with a checkpoint, then run as a store made before checkpoints:
    // a cut at a record boundary is a valid shorter history there, which
    // the fuzz accepts as a prefix; the checkpoint refuses it in
    // `a_log_cut_at_a_record_boundary_is_refused_with_a_checkpoint`.
    let mut protected = world();
    assert_eq!(printed(&mut protected, &writer(&ops)).lines().count(), 8);
    let log = protected.file("data/log").expect("log").to_string();
    let snapshot = protected
        .file("data/snapshot")
        .expect("snapshot")
        .to_string();
    let built = world()
        .with_file("data/log", &log)
        .with_file("data/snapshot", &snapshot);
    let mut typed = 0;
    let mut good = 0;
    let rounds = seeds(40);
    for seed in rounds {
        let mut rng = Rng(seed ^ 0xF00D);
        let mut host = FakeHost::from_world(built.world());
        let which = rng.below(3);
        if which != 1 {
            let bad = damaged(&mut rng, &log, &snapshot);
            host = host.with_file("data/log", &bad);
        }
        if which != 0 {
            let bad = damaged(&mut rng, &snapshot, &log);
            host = host.with_file("data/snapshot", &bad);
        }
        let out = printed(&mut host, &legacy(VERIFY_AND_SHOW));
        let (verify, read) = out.split_once('\n').expect("two parts");
        let context = format!("seed {seed} (replay with OSKA_STORE_SEED={seed}):\n{out}");
        if read.starts_with("read S00") || read.starts_with("scan S00") {
            // A typed error, with the code of a damage.
            assert!(
                read.starts_with("read S0002")
                    || read.starts_with("read S0003")
                    || read.starts_with("read S0004")
                    || read.starts_with("read S0005")
                    || read.starts_with("read S0013"),
                "{context}"
            );
            typed += 1;
            // `verify` agrees that something is wrong.
            assert!(verify != "verify ok", "{context}");
        } else {
            // A read that worked shows a store that some prefix of the
            // history gives, never a mixture.
            assert!(
                history.iter().any(|m| m.shown() == read),
                "{context}wrong read, no prefix of the history gives it"
            );
            good += 1;
        }
        // A store that verifies is a store that reads.
        if verify == "verify ok" {
            assert!(
                history.iter().any(|m| m.shown() == read),
                "{context}verified, but does not read as a prefix"
            );
        } else {
            assert!(
                ["S0002", "S0003", "S0004", "S0005", "S0013"]
                    .iter()
                    .any(|code| verify == format!("verify {code}")),
                "{context}verify gave no code"
            );
        }
    }
    if std::env::var("OSKA_STORE_SEED").is_err() {
        assert!(typed > 0 && good > 0, "typed {typed}, good {good}");
    }
}
