// SPDX-License-Identifier: Apache-2.0
//! `Declassify` (#773, spec #770, ADR 0029): only code that holds the
//! capability can lower a classification, with `declass.lower(value,
//! Public)`. The result has the level written, every call is an audit
//! site, and an unused `Declassify` fails the release check (`E0296`).

mod common;

use common::{assert_errors, assert_ok, check};
use oska_check::{check_module_with, AuditKind, CheckOptions};

/// A program with `fn keep(s: String)`, a `Public` slot, and `body`.
fn with_keep(body: &str) -> String {
    format!("fn keep(s: String) {{\n}}\n{body}")
}

// ---- Lowering ----------------------------------------------------------------

#[test]
fn lower_gives_the_value_at_the_level_and_it_passes_a_public_slot() {
    assert_ok(&with_keep(
        "fn f(declass: Declassify, email: Classified<String, Confidential>) {\n    \
         keep(declass.lower(email, Public))\n}",
    ));
}

#[test]
fn lower_works_on_every_level_and_on_bytes() {
    assert_ok(
        "fn internal(s: Classified<String, Internal>) {\n}\n\
         fn bytes(b: Bytes) {\n}\n\
         fn f(d: Declassify, r: Classified<String, Restricted>, b: Classified<Bytes, Restricted>) {\n    \
         internal(d.lower(r, Internal))\n    bytes(d.lower(b, Public))\n    \
         internal(d.lower(r, ClassLevel.Internal))\n}",
    );
}

#[test]
fn lower_stops_at_the_level_written() {
    assert_errors(
        &with_keep(
            "fn f(d: Declassify, r: Classified<String, Restricted>) {\n    \
             keep(d.lower(r, Internal))\n}",
        ),
        &[("E0321", "d.lower(r, Internal)")],
    );
}

#[test]
fn lower_keeps_trust_and_lowers_the_text_inside_a_container() {
    assert_ok(
        "fn keep(items: List<String>) {\n}\n\
         fn f(d: Declassify, c: List<Classified<String, Confidential>>) {\n    \
         keep(d.lower(c, Public))\n}",
    );
    assert_errors(
        &with_keep(
            "fn f(d: Declassify, c: Untrusted<Classified<String, Confidential>>) {\n    \
             keep(d.lower(c, Public))\n}",
        ),
        &[("E0300", "d.lower(c, Public)")],
    );
}

#[test]
fn lowering_does_not_lower_the_original() {
    assert_errors(
        &with_keep(
            "fn f(d: Declassify, c: Classified<String, Confidential>) {\n    \
             let low = d.lower(c, Public)\n    keep(low)\n    keep(c)\n}",
        ),
        &[("E0321", "c")],
    );
}

#[test]
fn lower_needs_text_or_bytes_and_a_written_level() {
    assert_errors(
        "fn f(d: Declassify, n: Int) {\n    let m = d.lower(n, Public)\n}",
        &[("E0326", "n")],
    );
    assert_errors(
        "fn f(d: Declassify, s: String, level: ClassLevel) {\n    let m = d.lower(s, level)\n}",
        &[("E0325", "level")],
    );
}

// ---- Only the capability lowers ----------------------------------------------

#[test]
fn code_without_the_capability_cannot_call_lower() {
    assert_errors(
        &with_keep(
            "fn f(c: Classified<String, Confidential>) {\n    keep(declass.lower(c, Public))\n}",
        ),
        &[("E0221", "declass")],
    );
}

#[test]
fn a_capability_cannot_be_made_in_code() {
    let src = with_keep(
        "fn f(c: Classified<String, Confidential>) {\n    \
         let d = Declassify(handle: 0)\n    keep(d.lower(c, Public))\n}",
    );
    let report = check(&src);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == "E0271" || d.code == "E0272"),
        "{:#?}",
        report.diagnostics
    );
}

#[test]
fn a_function_without_the_capability_is_pure_and_cannot_lower() {
    assert_errors(
        &with_keep(
            "fn f(c: Classified<String, Confidential>) {\n    keep(Declassify.lower(c, Public))\n}",
        ),
        &[
            ("E0224", "Declassify.lower(c, Public)"),
            ("E0220", "c"),
            ("E0220", "Public"),
        ],
    );
}

// ---- Audit sites and unused authority ------------------------------------------

#[test]
fn every_lower_call_is_an_audit_site() {
    let report = check(
        "fn f(d: Declassify, a: Classified<String, Internal>) -> String {\n    \
         let x = d.lower(a, Public)\n    let y = d.lower(a, Public)\n    \"{x}{y}\"\n}",
    );
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let kinds: Vec<_> = report
        .audit
        .iter()
        .map(|s| (s.kind, s.function.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (AuditKind::Declassification, "f"),
            (AuditKind::Declassification, "f")
        ]
    );
    assert_eq!(report.audit[0].kind.as_str(), "lower");
}

#[test]
fn an_unused_declassify_fails_the_release_check_only() {
    let src = "fn f(d: Declassify) {\n}";
    let release = check_module_with(
        src,
        CheckOptions {
            release: true,
            ..CheckOptions::default()
        },
    );
    let found: Vec<_> = release.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(found, ["E0296"]);
    assert_ok(src);
}

#[test]
fn a_used_declassify_passes_the_release_check() {
    let src = "fn f(d: Declassify, s: Classified<String, Internal>) -> String {\n    d.lower(s, Public)\n}";
    let release = check_module_with(
        src,
        CheckOptions {
            release: true,
            ..CheckOptions::default()
        },
    );
    assert!(release.diagnostics.is_empty(), "{:#?}", release.diagnostics);
}

#[test]
fn main_receives_declassify_and_passes_it_down() {
    assert_ok(
        "fn release(d: Declassify, s: Classified<String, Internal>) -> String {\n    \
         d.lower(s, Public)\n}\n\
         fn main(out: Stdout, d: Declassify) -> Result<(), IoError> {\n    \
         let email: Classified<String, Internal> = \"ada\"\n    \
         out.println(release(d, email))\n}",
    );
}
