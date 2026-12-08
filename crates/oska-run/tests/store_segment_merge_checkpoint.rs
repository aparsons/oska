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
//! This file: the signed checkpoint after a merge.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segment_merge.rs"]
mod merge_common;

use merge_common::*;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

// ---- the checkpoint after a merge ------------------------------------------------------

/// A protected store: four records, each in a segment of its own, the first
/// two keys replaced, not merged yet. Built once (signing is slow), and the
/// protected tests copy it.
fn protected_premerge_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!(
            "{TINY}{}{}{}{}",
            put("k1", 1),
            put("k2", 2),
            put("k1", 3),
            put("k3", 4)
        );
        assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
        both_dirs(&host)
    })
}

fn both_dirs(host: &FakeHost) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for dir in ["data", "cp"] {
        for (name, text) in host.files_under(dir) {
            files.insert(format!("{dir}/{name}"), text);
        }
    }
    files
}

fn from_files(files: &BTreeMap<String, String>) -> FakeHost {
    let mut host = world();
    for (path, text) in files {
        host = host.with_file(path, text);
    }
    host
}

/// The same store after a merge, which signs nothing: built once from the
/// pre-merge copy.
fn protected_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut host = from_files(protected_premerge_files());
        let out = stdout(&mut host, &writing_protected(MERGE));
        assert!(
            out.starts_with("merged 3 2 1\nblock 2 3 untrusted\n"),
            "{out}"
        );
        assert!(out.ends_with("done\n"), "{out}");
        both_dirs(&host)
    })
}

fn protected_without(gone: &[&str]) -> FakeHost {
    let mut host = world();
    for (path, text) in protected_files() {
        if !gone.iter().any(|name| *path == format!("data/{name}")) {
            host = host.with_file(path, text);
        }
    }
    host
}

const P_STATE: &str = "k1=3\nk2=2\nk3=4\nk4=-\nk5=-\nk6=-\nlen 3\n";
const P_ACTIVE: &str = "log.000000000004";

fn protected_with(name: &str, text: &str) -> FakeHost {
    protected_without(&[name]).with_file(&format!("data/{name}"), text)
}

#[test]
fn a_protected_store_opens_after_a_merge_and_takes_writes() {
    let mut host = protected_without(&[]);
    assert_eq!(segments(&host), [FIRST_SEGMENT, P_ACTIVE]);
    // The run is records 1 to 3: `k1=1` is dead, `k2=2` and `k1=3` are live,
    // so the segment is one skip line and two records.
    let merged = lines(&host, FIRST_SEGMENT);
    assert_eq!(merged.len(), 3, "{merged:?}");
    assert!(is_skip(&merged[0]));
    assert_eq!(stdout(&mut host, &read_protected()), P_STATE);
    assert_eq!(
        stdout(&mut host, &writing_protected(&put("k4", 9))),
        "done\n"
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

#[test]
fn a_cut_after_a_merge_is_refused_by_the_checkpoint() {
    // The last segment taken away: the chain of what is left, through the
    // skip line, is valid, and only the checkpoint knows record 4 was there.
    let mut host = protected_without(&[P_ACTIVE]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0010 "), "{out}");
    assert!(out.contains("the log was cut short"), "{out}");
    let before = host.files_under("data");
    let out = stdout(&mut host, &writing_protected(&put("k9", 9)));
    assert!(out.starts_with("S0010 "), "{out}");
    assert_eq!(host.files_under("data"), before);
    // The merged segment cut at its last line (record 3) and the active
    // segment gone, so the store is shorter than its checkpoint again.
    let merged = lines(&protected_without(&[]), FIRST_SEGMENT);
    let cut = format!("{}\n", merged[..2].join("\n"));
    let mut host = protected_with(FIRST_SEGMENT, &cut);
    host = without(&host, &[P_ACTIVE]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_missing_merged_segment_is_refused_with_a_checkpoint() {
    // The merged segment gone: the log starts at record 4 with no snapshot.
    let mut host = protected_without(&[FIRST_SEGMENT]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0005 "), "{out}");
    assert!(
        out.contains("the log starts at record 4 and the snapshot is missing"),
        "{out}"
    );
    // A writer writes nothing.
    let before = host.files_under("data");
    let out = stdout(&mut host, &writing_protected(&put("k9", 9)));
    assert!(out.starts_with("S0005 "), "{out}");
    assert_eq!(host.files_under("data"), before);
}

#[test]
fn a_merged_segment_that_lost_its_skip_line_or_a_record_is_refused() {
    let merged = lines(&protected_without(&[]), FIRST_SEGMENT);
    // The skip line removed: the log starts at record 2, with no snapshot.
    let text = format!("{}\n", merged[1..].join("\n"));
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0005 "), "{out}");
    assert_eq!(stdout(&mut host, VERIFY), "verify S0005\n");
    // A live record removed: the next line does not follow the one before.
    let text = format!("{}\n{}\n", merged[0], merged[2]);
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0002 "), "{out}");
    // The skip line edited: its hash no longer matches.
    let (head, last) = merged[0].split_at(merged[0].len() - 1);
    let flipped = format!("{head}{}", if last == "0" { "1" } else { "0" });
    let text = format!("{flipped}\n{}\n{}\n", merged[1], merged[2]);
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0002 "), "{out}");
}

#[test]
fn a_live_record_that_a_skip_line_claims_to_stand_for_does_not_open() {
    // A skip line that names a longer run than it was sealed with (its header
    // says it covers records 1 to 3 while its seal says 1): the header is the
    // seal's authenticated data, so the seal no longer opens, and without the
    // key nobody can build one that does.
    let merged = lines(&protected_without(&[]), FIRST_SEGMENT);
    assert!(merged[0].contains("\"skip\":1,"), "{}", merged[0]);
    let widened = merged[0].replace("\"skip\":1,", "\"skip\":2,");
    // Its hash covers the text, so it is refused as a changed line first.
    let text = format!("{widened}\n{}\n{}\n", merged[1], merged[2]);
    let mut host = protected_with(FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0002 "), "{out}");
}

#[test]
fn an_older_copy_of_an_input_put_back_beside_a_protected_merged_segment_changes_nothing() {
    // A segment of the history that the merge replaced, put back under its
    // name: the merged segment holds its records already, so it is ignored.
    let host = protected_without(&[]);
    let mut stale = host
        .file("data/log")
        .expect("merged")
        .lines()
        .nth(1)
        .expect("line")
        .to_string();
    stale.push('\n');
    let mut host = host.with_file("data/log.000000000002", &stale);
    assert_eq!(stdout(&mut host, &read_protected()), P_STATE);
}

#[test]
fn a_crash_at_each_step_of_a_merge_of_a_protected_store_opens_with_every_live_record() {
    // The signed store is built once and copied; the merge signs nothing (the
    // checkpoint is not at the run), so the sweep signs nothing. Each crash
    // is read with the checkpoint capability, which verifies the signature.
    let mut crashing = CrashHost::new(from_files(protected_premerge_files()));
    let out = run(
        &program(&writing_protected(MERGE)),
        &mut crashing,
        &["prog.osk".to_string()],
    );
    assert!(out.stdout.ends_with("done\n"), "{out:#?}");
    let mut seen = HashSet::new();
    let mut steps = SweepSteps::default();
    let mut checked = 0;
    crashing
        .into_recording()
        .for_each_crash(Tears::Half, |crash| {
            steps.note(crash);
            let files = both_dirs(&crash.fs);
            if !seen.insert(files) {
                return;
            }
            checked += 1;
            let mut host = copy(&crash.fs);
            let shown = run(
                &program(&read_protected()),
                &mut host,
                &["prog.osk".to_string()],
            );
            assert_eq!(shown.stdout, P_STATE, "after {}", crash.describe());
            let verified = run(&program(VERIFY), &mut host, &["prog.osk".to_string()]);
            assert_eq!(verified.stdout, "verify ok\n", "after {}", crash.describe());
        });
    assert!(checked >= 6, "{checked}");
    // Of the premerge store's closed segments `log`, `log.2` and `log.3`,
    // two are removed after the rename.
    steps.assert_named_steps(2);
}
