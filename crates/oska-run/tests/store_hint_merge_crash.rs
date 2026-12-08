// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s hint files (#1098, spec #1045, ADR 0054): beside each closed
//! segment the writer keeps `hint.<first record>`, sealed under the store's
//! key, with what the segment left of each key (where its record's line is,
//! its hash and its label) and no value, so that a store opened with
//! `open_large` or `read_large` need not read the segment. The hint is a
//! cache and never decides: open uses it only when it opens under the key,
//! is the segment's size and starts and ends with the segment's first and last
//! record (which open reads in full), and links to the log around it, and it is
//! otherwise ignored and rebuilt. These tests show:
//!
//! - what a hint holds: a fixed header and a seal, and no value, key or label
//!   in the clear in any form;
//! - what open does with it: a segment that a hint stands for is not read
//!   (damage in a record no key points at is not found by open, and is by a
//!   full read), and what is read is what a full replay gives, including the
//!   order of a scan;
//! - an attack on the hint (a byte flipped, a cut, a hint of another segment,
//!   of an older or another store's, an orphan, a line made up with the right
//!   shape) never changes what a read returns: the hint is ignored and the
//!   log read in full, or the read is refused by the check each read on
//!   demand makes of the line's hash;
//! - a hint does not let a cut or a rollback pass the checkpoint;
//! - a hint is rebuilt by the next writer, byte for byte as the writer made it,
//!   a snapshot removes the hints of the segments it removes, and a crash at
//!   each step of writing one leaves a store that opens.
//!
//! The slow and crash-prone cases are built without a checkpoint
//! (`open_unprotected`, as `store_segments.rs` does), over
//! `fixtures/store_v0_log`; the protected ones are the ones that need one. The
//! sweeps run on the interpreter; the others also run natively on Linux and
//! must print the same (`common/mod.rs`).
//!
//! This file: the crash sweep of a merge with hints (#1097).

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use hint_common::*;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

// ---- hint files and a merge (#1097) -----------------------------------------------------------

const MERGE: &str = "        let _ = st.merge()\n";

fn is_skip(line: &str) -> bool {
    line.contains("\"skip\":")
}

/// `multi()` after a writer merged its closed segments.
fn merged_multi() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = multi();
        assert!(hints(&host).len() >= 4);
        assert_eq!(stdout(&mut host, &writing(MERGE)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

/// What a full replay gives for `merged_multi()`: the same values, and the
/// scan in the order of the records the merge kept.
fn merged_reference() -> String {
    static OUT: OnceLock<String> = OnceLock::new();
    OUT.get_or_init(|| {
        let mut host = merged_multi();
        stdout(&mut host, &read_full())
    })
    .clone()
}

#[test]
fn a_crash_at_each_step_of_a_merge_leaves_a_store_that_opens_with_hints_or_without() {
    let mut host = CrashHost::new(multi());
    let out = run(
        &program(&writing(MERGE)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut half = 0;
    // A crash before the rename leaves the store as it was; after it, the
    // merged one, whose scan is in the order of the records it kept.
    let allowed = [reference(), merged_reference()];
    recording.for_each_crash(Tears::Half, |crash| {
        let files = crash.fs.files_under("data");
        if !seen.insert(files.clone()) {
            return;
        }
        crashes += 1;
        let present = files.keys().any(|name| name.starts_with("hint."));
        let has_merge_tmp = files.contains_key("merge.tmp");
        let stale = segments(&crash.fs).len() > 2 && present;
        if has_merge_tmp || stale {
            half += 1;
        }
        // The store as the crash left it, and with its hints taken away.
        for bare in [false, true] {
            let mut fs = copy(&crash.fs);
            if bare {
                fs = without(&fs, |name| name.starts_with("hint."));
            }
            let read = run(&program(&read_large()), &mut fs, &["prog.osk".to_string()]);
            assert!(
                allowed.contains(&read.stdout),
                "{} bare={bare}",
                crash.describe()
            );
            let open = run(
                &program(&writing(NOTHING)),
                &mut fs,
                &["prog.osk".to_string()],
            );
            assert_eq!(open.stdout, "done\n", "{} bare={bare}", crash.describe());
            let read = run(&program(&read_large()), &mut fs, &["prog.osk".to_string()]);
            assert!(
                allowed.contains(&read.stdout),
                "{} bare={bare}",
                crash.describe()
            );
            let full = run(&program(&read_full()), &mut fs, &["prog.osk".to_string()]);
            assert!(
                allowed.contains(&full.stdout),
                "{} bare={bare}",
                crash.describe()
            );
            // No hint is left for a segment that is not there, or for a
            // merged one.
            for name in hints(&fs) {
                let first = name.trim_start_matches("hint.");
                let seg = if first == "000000000001" {
                    "log".to_string()
                } else {
                    format!("log.{first}")
                };
                let kept = segments(&fs).contains(&seg);
                let skipping = kept && lines(&fs, &seg).iter().any(|l| is_skip(l));
                assert!(kept && !skipping, "{} left {name}", crash.describe());
            }
        }
    });
    assert!(crashes > 10, "{crashes}");
    assert!(half >= 1, "no crash fell inside a merge");
}
