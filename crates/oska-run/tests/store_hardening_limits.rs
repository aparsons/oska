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
//! This file: the record limit, the cut log of a protected store, and the
//! stores that earlier versions wrote.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

#[path = "common/store_hardening.rs"]
mod hardening_common;

use hardening_common::*;
use oska_run::FakeHost;

// ---- a record over the limit ------------------------------------------------------------

/// A record too large for `json.parse` to read back is refused when it is
/// written, not found unreadable on the next open (`S0008`).
#[test]
fn a_record_over_the_read_limit_is_refused_before_it_is_written() {
    let mut host = world();
    let out = printed(
        &mut host,
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("small", Item(name: "ok", qty: 1))
        let big = "x".repeat(9000000)
        var said = ""
        match st.put("big", Item(name: big, qty: 2)) {
            Ok(_) => {
                said = "big stored"
            }
            Err(e) => {
                let code = e.code()
                let text = e.message()
                said = "{code} {text}"
            }
        }
        match st.snapshot() {
            Ok(_) => "{said}\nsnapshot ok"
            Err(e) => e.code()
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.code())?
    }"#,
    );
    assert!(
        out.starts_with("S0008 store: too large to read back: "),
        "{out}"
    );
    assert!(out.ends_with("snapshot ok\n"), "{out}");
    // The log holds the small record and nothing of the big one, and it
    // opens.
    let shown = printed(&mut host, SHOW);
    assert_eq!(shown, "small=1\nlen 1\n");
}

/// The gap that a signed checkpoint closes (spec #1044, ADR 0053): a log cut
/// exactly at a line break is a valid shorter history, so `verify`, which has
/// no checkpoint, calls it ok, but a reader that presents the checkpoint
/// capability refuses it. The store without a checkpoint still reads the
/// shorter history, as the guide says ("Crashes and damage").
#[test]
fn a_log_cut_at_a_record_boundary_is_refused_with_a_checkpoint() {
    let ops = [Op::Put(1, 1), Op::Put(2, 2), Op::Put(3, 3)];
    let mut built = world();
    printed(&mut built, &writer(&ops));
    let log = built.file("data/log").expect("log").to_string();
    let lines: Vec<&str> = log.lines().collect();
    for keep in 1..lines.len() {
        let cut = format!("{}\n", lines[..keep].join("\n"));
        let mut host = FakeHost::from_world(built.world()).with_file("data/log", &cut);
        let out = printed(&mut host, VERIFY_AND_SHOW);
        let (verify, read) = out.split_once('\n').expect("two parts");
        assert_eq!(verify, "verify ok", "verify has no checkpoint: {out}");
        assert_eq!(
            read, "read S0010\n",
            "the checkpoint refuses the cut {keep}: {out}"
        );
    }
}

// ---- the sweeps run on a store with no checkpoint ---------------------------------------

// Every commit of a protected store signs a checkpoint and every open
// verifies one, which the interpreter does in some 0.3 s each. A sweep that
// recovers from hundreds of crashes would take an hour, and what it checks
// (a crash never loses an acknowledged write, an I/O error is typed, the
// store agrees with a model) does not depend on the checkpoint. These tests
// run on a store made before checkpoints (`fixtures/store_v0_log`: five
// records, key "hardening key") through `legacy`; the checkpoint has its own
// attacks and crash tests in `store_checkpoint.rs`, and one protected sweep
// below.

// ---- files written before the key schedule was cached (#1049) ---------------------------

/// Stores written by the build before spec #1043 (`dfe643f5`, which derived
/// every key from a fresh HKDF extract) open under this one, verify, and take
/// a write. The files are `fixtures/store_v0` (a snapshot at record 3 and the
/// log from record 4) and `fixtures/store_v0_log` (five records, no snapshot),
/// both under the key "hardening key". Caching the extract changes no byte.
#[test]
fn stores_written_before_the_cached_key_schedule_open_and_verify() {
    let with_snapshot = FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", include_str!("fixtures/store_v0/log"))
        .with_file("data/snapshot", include_str!("fixtures/store_v0/snapshot"));
    let log_only = FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", include_str!("fixtures/store_v0_log/log"));
    // k1 put 1, k2 put 2, k1 put 3, delete k2, (snapshot), k3 put 4.
    let expected = "k1=3\nk3=4\nlen 2\n";
    for (name, mut host) in [("snapshot", with_snapshot), ("log", log_only)] {
        let out = printed(&mut host, &legacy(VERIFY_AND_SHOW));
        assert_eq!(out, format!("verify ok\n{expected}"), "{name}: {out}");
        // The old store takes a write and reads it back.
        let wrote = printed(&mut host, &legacy(&writer(&[Op::Put(4, 9)])));
        assert_eq!(wrote, "ack\ndone\n", "{name}: {wrote}");
        let out = printed(&mut host, &legacy(VERIFY_AND_SHOW));
        assert_eq!(out, "verify ok\nk1=3\nk3=4\nk4=9\nlen 3\n", "{name}: {out}");
    }
}
