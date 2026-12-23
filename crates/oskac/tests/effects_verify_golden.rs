// SPDX-License-Identifier: Apache-2.0
//! `oskac effects` and `oskac verify` (spec #1389, ticket #1409).
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test effects_verify_golden`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "crates/oskac/tests/fixtures/context.osk";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Run `oskac` in `dir`: nothing from the environment decides the output.
fn oskac_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .env_remove("CI")
        .output()
        .expect("oskac should run")
}

fn oskac(args: &[&str]) -> Output {
    oskac_in(&root(), args)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
}

fn assert_golden(actual: &str, name: &str) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, actual).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        actual == expected,
        "the output differs from {}; rerun with UPDATE_GOLDEN=1 if the change is intended\n{actual}",
        golden.display()
    );
}

/// The authority section of a check report: the lines from `"functions"`
/// up to `"contracts"`, as an object of their own.
fn authority_section(check_json: &str) -> String {
    let start = check_json
        .find("  \"functions\":")
        .expect("the report has functions");
    let end = check_json
        .find(",\n  \"contracts\":")
        .expect("the report has contracts");
    format!("{{\n{}\n}}\n", &check_json[start..end])
}

#[test]
fn effects_equals_the_authority_section_of_the_check_report_byte_for_byte() {
    let check = oskac(&["check", FIXTURE, "--format=json"]);
    let effects = oskac(&["effects", FIXTURE, "--json"]);
    assert!(effects.status.success(), "{}", text(&effects.stderr));
    assert_eq!(
        text(&effects.stdout),
        authority_section(&text(&check.stdout))
    );
    assert_golden(&text(&effects.stdout), "effects_program.json");
}

#[test]
fn effects_of_one_function_is_its_part_of_the_section() {
    let output = oskac(&["effects", FIXTURE, "--function", "report", "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let json = text(&output.stdout);
    assert!(json.contains("\"name\":\"report\""), "{json}");
    assert!(!json.contains("\"name\":\"main\""), "{json}");
    assert_golden(&json, "effects_function.json");
}

#[test]
fn effects_of_an_unknown_function_is_a_failed_query_with_a_suggestion() {
    let output = oskac(&["effects", FIXTURE, "--function", "reprot", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let json = text(&output.stdout);
    assert!(json.contains("\"error\":\"unknown_function\""), "{json}");
    assert!(json.contains("\"suggestion\":\"report\""), "{json}");
}

#[test]
fn effects_twice_prints_the_same_bytes() {
    let first = oskac(&["effects", FIXTURE]);
    let second = oskac(&["effects", FIXTURE]);
    assert_eq!(first.stdout, second.stdout);
}

const PASSING: &str = "fn double(n: Int) -> Int {\n    n + n\n}\n\ntest \"double doubles\" {\n    t.assert_eq(double(21), 42)\n}\n";
const FAILING_TEST: &str = "fn double(n: Int) -> Int {\n    n + n\n}\n\ntest \"double is wrong\" {\n    t.assert_eq(double(21), 41)\n}\n";
const PURE: &str = "fn shout(name: Untrusted<String>) -> String {\n    \"HEY\"\n}\n";
const WIDENED: &str =
    "fn shout(name: Untrusted<String>) -> String {\n    name.assume_trusted()\n}\n";

/// A scratch directory that holds `files`, as `(name, text)`.
fn scratch(name: &str, files: &[(&str, &str)]) -> Scratch {
    let dir = Scratch::new("oska-effects-verify", name);
    for (file, content) in files {
        std::fs::write(dir.path().join(file), content).expect("write the fixture");
    }
    dir
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read the scratch directory")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn verify_is_incomplete_not_ok_for_a_package_that_checks_and_whose_tests_pass() {
    let dir = scratch("pass", &[("prog.osk", PASSING)]);
    let output = oskac_in(dir.path(), &["verify", "prog.osk", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let json = text(&output.stdout);
    assert_golden(&json, "verify_pass.json");
    // It claims no more than ran: the guard is built later, and a
    // missing baseline is not a pass, so the verdict is not `ok`.
    assert!(json.contains("\"verdict\": \"incomplete\""), "{json}");
    assert!(!json.contains("\"verdict\": \"ok\""), "{json}");
    assert!(
        json.contains("\"guard\": {\"status\":\"not-run\""),
        "{json}"
    );
    assert!(
        json.contains("\"baseline\": {\"status\":\"not-run\""),
        "{json}"
    );
}

#[test]
fn verify_reads_and_writes_nothing_in_the_workspace() {
    let dir = scratch("readonly", &[("prog.osk", PASSING)]);
    let before = listing(dir.path());
    let _ = oskac_in(dir.path(), &["verify", "prog.osk", "--json"]);
    assert_eq!(listing(dir.path()), before);
}

#[test]
fn verify_exits_3_for_an_unauthorized_widening() {
    let dir = scratch("widened", &[("before.osk", PURE), ("after.osk", WIDENED)]);
    let written = oskac_in(
        dir.path(),
        &["check", "before.osk", "--update-baseline=base.json"],
    );
    assert!(written.status.success(), "{}", text(&written.stderr));
    let output = oskac_in(
        dir.path(),
        &["verify", "after.osk", "--baseline=base.json", "--json"],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    let json = text(&output.stdout);
    assert!(json.contains("\"verdict\": \"widened\""), "{json}");
    assert!(
        json.contains("\"baseline\": {\"status\":\"widened\""),
        "{json}"
    );
}

#[test]
fn verify_passes_a_baseline_the_program_stays_within() {
    let dir = scratch("within", &[("prog.osk", PASSING)]);
    let written = oskac_in(
        dir.path(),
        &["check", "prog.osk", "--update-baseline=base.json"],
    );
    assert!(written.status.success(), "{}", text(&written.stderr));
    let output = oskac_in(
        dir.path(),
        &["verify", "prog.osk", "--baseline=base.json", "--json"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("\"baseline\": {\"status\":\"pass\""));
}

#[test]
fn verify_exits_1_for_a_failing_test() {
    let dir = scratch("failing", &[("prog.osk", FAILING_TEST)]);
    let output = oskac_in(dir.path(), &["verify", "prog.osk", "--json"]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let json = text(&output.stdout);
    assert!(json.contains("\"verdict\": \"failed\""), "{json}");
    assert!(json.contains("\"tests\": {\"status\":\"fail\""), "{json}");
    assert!(json.contains("\"next\":\"oskac test prog.osk\""), "{json}");
}

#[test]
fn verify_exits_1_when_the_release_check_fails_and_skips_the_tests() {
    let output = oskac(&["verify", FIXTURE, "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let json = text(&output.stdout);
    assert!(json.contains("\"release\": {\"status\":\"fail\""), "{json}");
    assert!(
        json.contains("\"tests\": {\"status\":\"skipped\""),
        "{json}"
    );
}

#[test]
fn verify_prints_text_without_json() {
    let dir = scratch("text", &[("prog.osk", PASSING)]);
    let output = oskac_in(dir.path(), &["verify", "prog.osk"]);
    assert_eq!(output.status.code(), Some(0));
    let shown = text(&output.stdout);
    assert!(
        shown.starts_with("verify prog.osk: incomplete (exit code 0)\n"),
        "{shown}"
    );
    assert!(shown.contains("reason: oskac check --guard"), "{shown}");
    assert!(shown.contains("  tests: pass; next: none\n"), "{shown}");
}

#[test]
fn verify_never_says_ok_while_a_part_is_not_run() {
    let dir = scratch("never-ok", &[("prog.osk", PASSING)]);
    let written = oskac_in(
        dir.path(),
        &["check", "prog.osk", "--update-baseline=base.json"],
    );
    assert!(written.status.success(), "{}", text(&written.stderr));
    for args in [
        &["verify", "prog.osk", "--json"][..],
        &["verify", "prog.osk", "--baseline=base.json", "--json"][..],
        &["verify", "prog.osk"][..],
    ] {
        let shown = text(&oskac_in(dir.path(), args).stdout);
        if shown.contains("not-run") {
            assert!(!shown.contains("\"verdict\": \"ok\""), "{shown}");
            assert!(!shown.contains(": ok (exit code"), "{shown}");
        }
    }
}

#[test]
fn verify_exits_3_not_1_when_the_baseline_widened_and_a_test_failed() {
    let failing_widened = format!("{WIDENED}\ntest \"wrong\" {{\n    t.assert_eq(1, 2)\n}}\n");
    let dir = scratch(
        "widened-failing",
        &[("before.osk", PURE), ("after.osk", &failing_widened)],
    );
    let written = oskac_in(
        dir.path(),
        &["check", "before.osk", "--update-baseline=base.json"],
    );
    assert!(written.status.success(), "{}", text(&written.stderr));
    let output = oskac_in(
        dir.path(),
        &["verify", "after.osk", "--baseline=base.json", "--json"],
    );
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stdout));
    let json = text(&output.stdout);
    assert!(json.contains("\"tests\": {\"status\":\"fail\""), "{json}");
}

#[test]
fn verify_says_none_found_for_a_program_without_tests() {
    let dir = scratch("no-tests", &[("prog.osk", PURE)]);
    let output = oskac_in(dir.path(), &["verify", "prog.osk", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let json = text(&output.stdout);
    assert!(
        json.contains("\"tests\": {\"status\":\"none-found\""),
        "{json}"
    );
    assert!(json.contains("\"verdict\": \"incomplete\""), "{json}");
}

#[test]
fn effects_of_one_function_equals_its_entry_in_the_check_report() {
    let check = text(&oskac(&["check", FIXTURE, "--format=json"]).stdout);
    let entry = check
        .lines()
        .find(|l| l.trim_start().starts_with("{\"name\":\"report\""))
        .expect("the check report has the entry")
        .trim()
        .trim_end_matches(',');
    let effects = text(&oskac(&["effects", FIXTURE, "--function", "report", "--json"]).stdout);
    assert!(
        effects
            .lines()
            .any(|l| l.trim().trim_end_matches(',') == entry),
        "{effects}\nlacks {entry}"
    );
}
