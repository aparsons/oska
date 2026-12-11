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
//! This file: hints under a checkpoint.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use hint_common::*;
use oska_run::FakeHost;
use std::collections::BTreeMap;
use std::sync::OnceLock;

// ---- the checkpoint ---------------------------------------------------------------------------

/// A protected store of segments of one record each, made once with the
/// hints it has: the checkpoint is signed on every record, and signing is
/// slow in the interpreter.
fn protected() -> FakeHost {
    static FILES: OnceLock<(BTreeMap<String, String>, BTreeMap<String, String>)> = OnceLock::new();
    let (data, cp) = FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!(
            "{NO_POLICY}{}{}{}{}{}{}",
            limit(1),
            put("k1", 1),
            put("k2", 2),
            put("k1", 3),
            put("k3", 4),
            delete("k2"),
        );
        assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
        (host.files_under("data"), host.files_under("cp"))
    });
    let mut host = world();
    for (name, text) in data {
        host = host.with_file(&format!("data/{name}"), text);
    }
    for (name, text) in cp {
        host = host.with_file(&format!("cp/{name}"), text);
    }
    host
}

fn protected_state() -> &'static str {
    "k1=3 SECRET-VALUE-k1\nk2=-\nk3=4 SECRET-VALUE-k3\nk4=-\nk5=-\nk6=-\nk7=-\nk8=-\nk9=-\ncustomer-ledger-7=-\nlen 2\nrow k1\nrow k3\n"
}

#[test]
fn a_protected_store_opens_through_its_hints_and_its_checkpoint() {
    let mut host = protected();
    assert_eq!(segments(&host).len(), 5, "{:?}", segments(&host));
    // The writer made the hints of the segments it closed; the file `log` is
    // one record, closed by the first put, and was made by the first open of
    // a writer that found it, so it has none until another opens.
    assert_eq!(
        stdout(&mut host, &read_large_protected()),
        protected_state()
    );
    assert_eq!(stdout(&mut host, &writing_protected(NOTHING)), "done\n");
    assert_eq!(hints(&host).len(), 4, "{:?}", hints(&host));
    assert_eq!(
        stdout(&mut host, &read_large_protected()),
        protected_state()
    );
    let ops = put("k4", 8);
    assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
    assert!(stdout(&mut host, &read_large_protected()).contains("k4=8 "));
}

fn in_world(
    host: &FakeHost,
    data: &BTreeMap<String, String>,
    cp: &BTreeMap<String, String>,
) -> FakeHost {
    let _ = host;
    let mut out = world();
    for (name, text) in data {
        out = out.with_file(&format!("data/{name}"), text);
    }
    for (name, text) in cp {
        out = out.with_file(&format!("cp/{name}"), text);
    }
    out
}

#[test]
fn a_hint_does_not_let_a_cut_or_a_rollback_pass_the_checkpoint() {
    let mut host = protected();
    // Hints for every closed segment.
    assert_eq!(stdout(&mut host, &writing_protected(NOTHING)), "done\n");
    let data = host.files_under("data");
    let cp = host.files_under("cp");
    let last = segments(&host).pop().expect("a segment");
    let before_last = segments(&host).len() - 2;
    let before_last = segments(&host)[before_last].clone();
    // The last segment gone, with its hint, and the one before it: a valid
    // chain of what is left, with every hint in order.
    for gone in [vec![last.clone()], vec![last.clone(), before_last.clone()]] {
        let mut cut = without(&host, |name| gone.contains(&name.to_string()));
        cut = in_world(&cut, &cut.files_under("data"), &cp);
        let out = stdout(&mut cut, &read_large_protected());
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        let before = cut.files_under("data");
        let out = stdout(&mut cut, &writing_protected(&put("k9", 9)));
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        assert_eq!(
            cut.files_under("data"),
            before,
            "a refused open writes nothing"
        );
    }
    // An older copy of the whole directory, hints and all, with the newer
    // checkpoint: a store as it was after fewer records.
    let mut older = protected_prefix(3);
    older = in_world(&older, &older.files_under("data"), &cp);
    let out = stdout(&mut older, &read_large_protected());
    assert!(out.starts_with("S0010 "), "{out}");
    // The newer store's hints over the older store: they name other records.
    let mut mixed = in_world(&older, &older.files_under("data"), &cp);
    for name in hints(&host) {
        mixed = mixed.with_file(&format!("data/{name}"), &text(&host, &name));
    }
    let out = stdout(&mut mixed, &read_large_protected());
    assert!(
        out.starts_with("S0010 ") || out.starts_with("S0002 "),
        "{out}"
    );
    // The last record changed: the last segment is never skipped.
    let mut tampered = flipped(&host, &last, text(&host, &last).len() - 3);
    tampered = in_world(&tampered, &tampered.files_under("data"), &cp);
    let out = stdout(&mut tampered, &read_large_protected());
    assert!(out.starts_with("S0002 "), "{out}");
    let _ = data;
}

/// The protected store as it was after its first `n` records: a copy of
/// the directory, hints included, built by a shorter session.
fn protected_prefix(n: usize) -> FakeHost {
    let mut host = world();
    let puts = [
        put("k1", 1),
        put("k2", 2),
        put("k1", 3),
        put("k3", 4),
        delete("k2"),
    ];
    let ops = format!("{NO_POLICY}{}{}", limit(1), puts[..n].concat());
    assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
    assert_eq!(stdout(&mut host, &writing_protected(NOTHING)), "done\n");
    host
}
