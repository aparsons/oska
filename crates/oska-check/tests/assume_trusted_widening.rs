// SPDX-License-Identifier: Apache-2.0
//! A new `.assume_trusted()` in user code is a widening of the authority
//! baseline (spec #1307, ticket #1314, ADR 0079): the diff fails and lists
//! it under `widened`, not only as an audit site, so the signed policy
//! must cover it. A site in a `test` block stays an audit site only.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::authority_diff::{diff, Against, AuthorityDiff, AuthorityRecord};

fn record(src: &str) -> AuthorityRecord {
    let report = oska_check::check_module(src);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    AuthorityRecord::of(&report)
}

fn compare(before: &str, after: &str) -> AuthorityDiff {
    diff(&record(before), &record(after)).expect("a diff")
}

fn json(difference: &AuthorityDiff) -> String {
    difference.to_json(Against::Baseline, "authority.json")
}

fn human(difference: &AuthorityDiff) -> String {
    difference.to_human(Against::Baseline, "authority.json", "0.0.0")
}

/// The diff fails, and both reports list `function` as widened by
/// `.assume_trusted()`.
fn assert_widening(difference: &AuthorityDiff, function: &str) {
    assert!(difference.fails(), "{difference:?}");
    let entry = format!("{{\"function\":\"{function}\",\"gained\":[\"assume_trusted\"]}}");
    let widened = format!("\"widened\": [\n      {entry}");
    assert!(json(difference).contains(&widened), "{}", json(difference));
    let line = format!("  widened fn {function}: +assume_trusted\n");
    assert!(human(difference).contains(&line), "{}", human(difference));
}

const BEFORE: &str = "fn shout(raw: Untrusted<String>) -> Untrusted<String> {\n    raw\n}\n";
const AFTER: &str = "fn shout(raw: Untrusted<String>) -> String {\n    raw.assume_trusted()\n}\n";

#[test]
fn a_new_trust_assertion_is_a_widening() {
    let difference = compare(BEFORE, AFTER);
    assert_widening(&difference, "shout");
    assert!(
        json(&difference).contains("\"new_audit_sites\": [\n      {\"function\":\"shout\""),
        "still listed as an audit site"
    );
}

#[test]
fn a_new_trust_assertion_on_bytes_is_a_widening() {
    let difference = compare(
        "fn take(raw: Untrusted<Bytes>) -> Untrusted<Bytes> {\n    raw\n}\n",
        "fn take(raw: Untrusted<Bytes>) -> Bytes {\n    raw.assume_trusted()\n}\n",
    );
    assert_widening(&difference, "take");
}

#[test]
fn a_new_function_that_asserts_trust_is_a_widening() {
    let after = format!(
        "{BEFORE}fn other(raw: Untrusted<String>) -> String {{\n    raw.assume_trusted()\n}}\n"
    );
    assert_widening(&compare(BEFORE, &after), "other");
}

#[test]
fn a_trust_assertion_in_a_closure_is_a_widening_of_its_function() {
    let after = "fn shout(raw: Untrusted<String>) -> String {\n    let trust = |t: Untrusted<String>| t.assume_trusted()\n    trust(raw)\n}\n";
    assert_widening(&compare(BEFORE, after), "shout");
}

#[test]
fn a_function_that_gains_a_capability_and_trust_has_one_widened_entry() {
    let after =
        "fn shout(raw: Untrusted<String>, io: Stdout) -> String {\n    raw.assume_trusted()\n}\n";
    let difference = compare(BEFORE, after);
    assert!(
        json(&difference)
            .contains("{\"function\":\"shout\",\"gained\":[\"Stdout\",\"assume_trusted\"]}"),
        "{}",
        json(&difference)
    );
    assert!(
        human(&difference).contains("  widened fn shout: +Stdout, +assume_trusted\n"),
        "{}",
        human(&difference)
    );
}

#[test]
fn an_approved_trust_assertion_is_no_change() {
    let difference = compare(AFTER, AFTER);
    assert!(!difference.fails(), "{difference:?}");
    assert!(json(&difference).contains("\"widened\": []"));
}

#[test]
fn a_trust_assertion_in_a_test_block_is_not_a_widening() {
    let after = format!(
        "{BEFORE}test \"trusts\" {{\n    let raw: Untrusted<String> = \"a\"\n    let _ = raw.assume_trusted()\n}}\n"
    );
    let difference = compare(BEFORE, &after);
    assert!(!difference.fails(), "{difference:?}");
    assert!(
        json(&difference).contains("\"widened\": []"),
        "{}",
        json(&difference)
    );
    assert!(!human(&difference).contains("widened"));
}

#[test]
fn another_audit_kind_is_not_listed_as_widened() {
    let difference = compare(
        "fn read(s: Secret<String>) -> Secret<String> {\n    s\n}\n",
        "fn read(s: Secret<String>) -> Untrusted<String> {\n    s.expose()\n}\n",
    );
    assert!(difference.fails());
    assert!(
        json(&difference).contains("\"widened\": []"),
        "{}",
        json(&difference)
    );
}
