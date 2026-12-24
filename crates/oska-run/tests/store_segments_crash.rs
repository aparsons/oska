// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s log in segments (#1095, spec #1045, ADR 0054): a new store
//! writes the log in files, closes the active one when it passes a size
//! limit and starts the next, and open reads the segments in order as one
//! log and checks the signed checkpoint across all of them. A segment that
//! is missing, out of order, renamed or cut is refused with a typed error, a
//! cut at a segment boundary is refused by the checkpoint, a crash at each
//! step of closing a segment leaves a store that opens, and no format
//! version marks the segmented shape (a store of one `log` file opens as
//! one segment). The programs are Oska programs; the ordinary tests also run
//! natively on Linux and must print the same (`common/mod.rs`), and the
//! crash sweep runs on the interpreter over `oska_run::CrashHost`.
//!
//! Signing is slow in the interpreter, so the crash sweep and most attacks
//! run on a store made before checkpoints (`fixtures/store_v0_log`: five
//! records of format 1, key "hardening key"), as `store_hardening.rs` does;
//! the protected attacks share one store that is built once.
//!
//! This file: the checkpoint across segments, the crash sweeps, and what an
//! older build sees.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segments.rs"]
mod segments_common;

use common::run_interpreted;
use oska_run::{run, CrashHost, FakeHost, Tears};
use segments_common::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

// ---- the checkpoint across segments ----------------------------------------------------

/// A protected store of three records, each in its own segment, with the
/// store's first segment named `log`: built once, as signing is slow. The
/// files of the store and of its checkpoint, by their path from the root.
fn protected_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!("{TINY}{}{}{}", put("k1", 1), put("k2", 2), put("k3", 3));
        assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
        let mut files = BTreeMap::new();
        for dir in ["data", "cp"] {
            for (name, text) in host.files_under(dir) {
                files.insert(format!("{dir}/{name}"), text);
            }
        }
        files
    })
}

const P_STATE: &str = "k1=1\nk2=2\nk3=3\nk4=-\nk5=-\nlen 3\n";

/// The protected store, without the store files named in `gone`.
fn protected_without(gone: &[&str]) -> FakeHost {
    let mut host = world();
    for (path, text) in protected_files() {
        if !gone.iter().any(|name| *path == format!("data/{name}")) {
            host = host.with_file(path, text);
        }
    }
    host
}

const P_SEG_2: &str = "log.000000000002";
const P_SEG_3: &str = "log.000000000003";

#[test]
fn a_protected_store_in_segments_opens_and_takes_writes() {
    let mut host = protected_without(&[]);
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, P_SEG_2, P_SEG_3],
        "{:?}",
        host.files_under("data").keys().collect::<Vec<_>>()
    );
    assert_eq!(stdout(&mut host, &read_protected()), P_STATE);
}

#[test]
fn a_cut_at_a_segment_boundary_is_refused_by_the_checkpoint() {
    // The last segment, or the last two, taken away: the chain of what is
    // left is valid, and only the checkpoint knows records were there.
    for gone in [vec![P_SEG_3], vec![P_SEG_3, P_SEG_2]] {
        let mut host = protected_without(&gone);
        let out = stdout(&mut host, &read_protected());
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        assert!(out.contains("the log was cut short"), "{gone:?}: {out}");
        // A writer is refused too, and writes nothing.
        let before = host.files_under("data");
        let out = stdout(&mut host, &writing_protected(&put("k9", 9)));
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        assert_eq!(host.files_under("data"), before);
    }
}

#[test]
fn a_missing_segment_is_refused_with_a_checkpoint() {
    // The middle segment: the chain breaks before the checkpoint is looked at.
    let mut host = protected_without(&[P_SEG_2]);
    let out = stdout(&mut host, &read_protected());
    assert_chain_error(&out, "a missing middle segment");
    // The first: the log starts after record 1.
    let mut host = protected_without(&[FIRST_SEGMENT]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0005 "), "{out}");
    assert!(
        out.contains("the log starts at record 2 and the snapshot is missing"),
        "{out}"
    );
}

// ---- crash -----------------------------------------------------------------------------

/// What the store holds after the first `n` of the crash program's puts,
/// over the old store (`k1=3`, `k3=4`).
fn state_after(n: usize) -> String {
    let puts = [("k4", 10), ("k5", 11), ("k4", 12), ("k2", 13)];
    let mut state: BTreeMap<&str, i64> = BTreeMap::from([("k1", 3), ("k3", 4)]);
    for (key, qty) in &puts[..n] {
        state.insert(key, *qty);
    }
    let mut text = String::new();
    for key in ["k1", "k2", "k3", "k4", "k5"] {
        match state.get(key) {
            Some(qty) => text.push_str(&format!("{key}={qty}\n")),
            None => text.push_str(&format!("{key}=-\n")),
        }
    }
    format!("{text}len {}\n", state.len())
}

/// The old store, then puts that each close the segment before them, with a
/// snapshot between, each acknowledged by a printed line.
fn crash_program() -> String {
    let ops = r#"        st.segment_after(1)
        let _ = st.put("k4", Item(name: "k4", qty: 10))
        let _ = io.println("ack 1")
        let _ = st.put("k5", Item(name: "k5", qty: 11))
        let _ = io.println("ack 2")
        let _ = st.put("k4", Item(name: "k4", qty: 12))
        let _ = io.println("ack 3")
        let _ = st.snapshot()
        let _ = io.println("snapshot")
        let _ = st.put("k2", Item(name: "k2", qty: 13))
        let _ = io.println("ack 4")"#;
    program(&writing(ops))
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// Recover from `fs`: open for writing with a limit of one byte, so that
/// the first write closes a segment, put `k5`, then read. What the read
/// printed. The open and the read are one program, which is checked once for
/// the sweep.
fn recovered(fs: FakeHost) -> String {
    let mut host = fs;
    let ops = format!("{TINY}{}", put("k5", 99));
    let both = run_interpreted(
        &mut host,
        &program(&format!("{}\n{}", writing(&ops), read_old())),
        &[],
    );
    assert_eq!(both.exit_code, 0, "{both:#?}");
    assert!(
        both.stdout.starts_with("done\n"),
        "recovery open: {both:#?}"
    );
    both.stdout["done\n".len()..].to_string()
}

/// The state with `k5` put to 99 on top.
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
    if !state.contains("k5=-") {
        // `k5` was live already: it is counted once.
    } else {
        live += 1;
    }
    format!("{out}len {live}\n")
}

#[test]
fn a_crash_at_each_step_of_closing_a_segment_leaves_a_store_that_opens() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(
        acked(&out.stdout.lines().map(str::to_string).collect::<Vec<_>>()),
        4,
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    // What a store recovers to depends on its files and not on how many
    // writes were acknowledged, so each distinct set of files recovers once.
    let mut recoveries: HashMap<BTreeMap<String, String>, String> = HashMap::new();
    let mut crashes = 0;
    let mut closing = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        let n = acked(&crash.printed);
        let files = crash.fs.files_under("data");
        if !seen.insert((n, files.clone())) {
            return;
        }
        crashes += 1;
        // A crash between the new segment's creation and its first record's
        // sync leaves an empty or a cut segment beside the full one.
        if segments(&crash.fs).len() > 1 {
            closing += 1;
        }
        let state = recoveries
            .entry(files.clone())
            .or_insert_with(|| recovered(copy(&crash.fs)))
            .clone();
        let allowed: Vec<String> = (n..=4).map(|j| with_k5(&state_after(j))).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}\nfiles: {:?}",
            crash.describe(),
            files.keys().collect::<Vec<_>>()
        );
    });
    assert!(crashes > 20, "{crashes}");
    assert!(closing > 5, "{closing}");
}

#[test]
fn a_crash_that_leaves_an_empty_or_cut_new_segment_opens_and_the_store_goes_on() {
    // The two files that a crash can leave when it falls between creating a
    // segment and finishing its first record: the new segment is empty, or
    // holds a cut line. Neither was acknowledged, and open drops the cut.
    let base = segmented();
    let eight = lines(&base, SEG_8)[0].clone();
    for text in [String::new(), eight[..eight.len() / 2].to_string()] {
        let mut host = replaced(&base, SEG_8, &text);
        assert_eq!(
            stdout(&mut host, &read_old()),
            "k1=3\nk2=-\nk3=4\nk4=10\nk5=11\nlen 4\n",
            "{text:?}"
        );
        // The writer cuts the torn tail, goes on in the same file and the
        // chain stays unbroken.
        assert_eq!(stdout(&mut host, &writing(&put("k2", 7))), "done\n");
        assert_eq!(
            stdout(&mut host, &read_old()),
            "k1=3\nk2=7\nk3=4\nk4=10\nk5=11\nlen 5\n"
        );
        assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8]);
        assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    }
}

// ---- what an older build sees, and a lost new file ---------------------------------------

#[test]
fn an_older_build_that_reads_only_the_file_log_sees_a_shorter_history_after_a_roll() {
    // The claim the guide makes and no more. An older build reads only the
    // file `log`, and segments are not marked by a version. A store that
    // rolls leaves `log` as it was: the older build reads it as a valid
    // shorter history, with no error, and only a checkpoint could tell. (The
    // fixture's records are version 1.)
    let mut host = old_world();
    let ops = format!("{TINY}{}", put("k4", 10));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_6]);
    let log = host.file("data/log").expect("log").to_string();
    assert_eq!(
        log,
        include_str!("fixtures/store_v0_log/log"),
        "the roll leaves `log` untouched"
    );
    assert!(
        !log.contains("\"format\":"),
        "a record of version 1 stays as it was"
    );
    let mut old_view = world().with_file("data/log", &log);
    assert_eq!(stdout(&mut old_view, &read_old()), OLD_STATE);
    // A record appended to `log` itself (no roll yet) is version 2, which an
    // older build reads: nothing is refused for a store that segments only.
    let mut host = old_world();
    assert_eq!(stdout(&mut host, &writing(&put("k4", 10))), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT]);
    let last = lines(&host, FIRST_SEGMENT).pop().expect("record");
    assert!(last.contains("\"format\":2,"), "{last}");
}

#[test]
fn a_new_segment_whose_name_a_crash_lost_leaves_a_store_that_opens_and_goes_on() {
    // `CrashHost` makes a new file's name durable at once, so it cannot lose
    // one; this is the state it would be: the closed segment's end, with the
    // new segment's file missing (the roll syncs the directory before the
    // write is acknowledged, so nothing acknowledged was in it).
    let mut host = without(&segmented(), SEG_8);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=10\nk5=11\nlen 4\n"
    );
    let ops = format!("{TINY}{}", put("k2", 7));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8]);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=7\nk3=4\nk4=10\nk5=11\nlen 5\n"
    );
}

#[test]
fn a_crash_around_the_checkpoint_write_after_a_roll_leaves_a_protected_store_that_opens() {
    // A protected store of three records, one put more that rolls to a new
    // segment and signs the checkpoint, and a crash at every step of both.
    // Between the roll and the checkpoint the store is one record ahead of
    // its checkpoint, which open allows; it never refuses a store that only
    // crashed.
    let ops = format!(
        "{TINY}{}        let _ = io.println(\"ack 1\")\n",
        put("k4", 4)
    );
    let mut crashing = CrashHost::new(protected_without(&[]));
    let out = run(
        &program(&writing_protected(&ops)),
        &mut crashing,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "ack 1\ndone\n", "{out:#?}");
    let mut seen = HashSet::new();
    // What a store reads and writes depends on its files and not on how many
    // writes were acknowledged, so each distinct set of files runs once.
    let mut outcomes: HashMap<BTreeMap<String, String>, (String, String)> = HashMap::new();
    let mut checked = 0;
    crashing
        .into_recording()
        .for_each_crash(Tears::Half, |crash| {
            let n = acked(&crash.printed);
            let mut files = crash.fs.files_under("data");
            files.extend(
                crash
                    .fs
                    .files_under("cp")
                    .into_iter()
                    .map(|(k, v)| (format!("cp/{k}"), v)),
            );
            if !seen.insert((n, files.clone())) {
                return;
            }
            checked += 1;
            let (state, wrote) = outcomes.entry(files).or_insert_with(|| {
                let mut host = copy(&crash.fs);
                let read = run_interpreted(&mut host, &program(&read_protected()), &[]);
                // The writer opens it too, and takes the next write.
                let wrote =
                    run_interpreted(&mut host, &program(&writing_protected(&put("k5", 5))), &[]);
                (read.stdout, wrote.stdout)
            });
            let state = state.clone();
            let before = P_STATE.to_string();
            let after = "k1=1\nk2=2\nk3=3\nk4=4\nk5=-\nlen 4\n".to_string();
            let allowed = if n == 1 {
                vec![after]
            } else {
                vec![before, after]
            };
            assert!(
                allowed.contains(&state),
                "after {}: acknowledged {n}, read\n{state}",
                crash.describe()
            );
            assert_eq!(wrote, "done\n", "after {}", crash.describe());
        });
    assert!(checked >= 5, "{checked}");
}
