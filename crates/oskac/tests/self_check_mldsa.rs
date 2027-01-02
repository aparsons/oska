// SPDX-License-Identifier: Apache-2.0
//! The ML-DSA-65 release signature as `oskac self check` judges it (ADR 0061,
//! ticket #1372), driven as `self_check.rs` drives the command.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]

mod common;
mod differential;
mod self_check_support;
mod update_site;

use self_check_support::{check, identity};
use update_site::{json, str_of};

/// Requests of a check against an `mldsa_*` site: the index, SHA256SUMS and
/// its two signatures.
const MLDSA_REQUESTS: usize = 5;

// ---- ML-DSA-65 (ADR 0061, ticket #1372) ----------------------------------------------
//
// A release from v0.8.2 on must carry SHA256SUMS.mldsa.sig, signed by the
// pinned ML-DSA-65 key; v0.8.0 and v0.8.1 may lack it; one that has it must
// verify; releases before v0.8.0 are not asked for it at all.

#[test]
fn a_release_signed_with_both_keys_is_genuine() {
    let (_, (code, out, _)) = check(
        "mldsa-ok",
        "mldsa_ok",
        "genuine",
        Some(3),
        MLDSA_REQUESTS,
        &["check", "--format=json"],
        |run| run.version = "0.8.2",
    );
    assert_eq!(code, 0, "{out}");
    let who = identity(&json(&out)).clone();
    assert_eq!(str_of(&who, "state"), "genuine", "{out}");
}

#[test]
fn a_release_inside_the_window_may_have_only_the_ed25519_signature() {
    let (_, (code, out, _)) = check(
        "mldsa-window",
        "mldsa_window",
        "genuine",
        Some(3),
        MLDSA_REQUESTS,
        &["check", "--format=json"],
        |run| run.version = "0.8.0",
    );
    assert_eq!(code, 0, "{out}");
}

fn mldsa_refused(name: &str, site: &str, wording: &str) {
    let (_, (status, out, _)) = check(
        name,
        site,
        "genuine",
        Some(3),
        MLDSA_REQUESTS,
        &["check", "--format=json"],
        |run| run.version = "0.8.2",
    );
    assert_eq!(status, 1, "{out}");
    let v = json(&out);
    assert_eq!(str_of(&v, "error"), "bad_checksums", "{out}");
    assert!(str_of(&v, "message").contains(wording), "{out}");
}

#[test]
fn a_release_after_the_window_without_the_ml_dsa_signature_is_refused() {
    mldsa_refused(
        "mldsa-missing",
        "mldsa_missing",
        "must carry SHA256SUMS.mldsa.sig",
    );
}

#[test]
fn an_ml_dsa_signature_changed_after_signing_is_refused() {
    mldsa_refused("mldsa-bad", "mldsa_bad", "not signed with ML-DSA-65");
}
