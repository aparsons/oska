// SPDX-License-Identifier: Apache-2.0
//! The report of `oskac test` as a value: what `--filter` leaves out and
//! says so, how a test in a package is named, the snapshot lines, the
//! exit code of each kind of refusal, and the duration of a test that did
//! not run.

use std::time::Instant;

use oska_run::snapshots::Written;
use oska_run::{
    test_duration_ms, FakeHost, Filtered, TestOptions, TestReport, TestResult, TestStatus,
};
use oska_syntax::{Diagnostic, Span};

const THREE: &str = "test \"alpha adds\" {\n    t.assert(true)\n}\n\
                     test \"beta fails\" {\n    t.assert(false)\n}\n\
                     test \"alpha again\" {\n    t.assert(true)\n}\n";

/// Run `src` on the interpreter alone: the filter is the runner's, so the
/// native comparison of [`common::test_with`] does not apply.
fn run_filtered(src: &str, options: TestOptions) -> TestReport {
    oska_run::test(src, &mut FakeHost::new(), options)
}

fn result(name: &str, status: TestStatus) -> TestResult {
    TestResult {
        name: name.to_string(),
        module: None,
        span: Span { start: 0, end: 1 },
        status,
        duration_ms: 7,
        seed: None,
        failure: None,
        snapshots: Vec::new(),
        seed: None,
    }
}

#[test]
fn a_filter_runs_only_the_tests_whose_names_contain_it_and_counts_the_rest() {
    let options = TestOptions {
        filter: Some("alpha"),
        ..TestOptions::default()
    };
    let report = run_filtered(THREE, options);
    let names: Vec<&str> = report.tests.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["alpha adds", "alpha again"], "{report:#?}");
    assert_eq!(
        report.filtered,
        Some(Filtered {
            substring: "alpha".into(),
            left_out: 1
        })
    );
    assert_eq!(report.exit_code(), 0, "the failing test was left out");
    assert!(
        report
            .to_human("f.osk")
            .ends_with("\n2 tests: 2 passed, 0 failed, 0 skipped, 1 filtered out\n"),
        "{}",
        report.to_human("f.osk")
    );
    assert!(
        report.to_json().contains("\"skipped\":0,\"filtered\":1,"),
        "{}",
        report.to_json()
    );
}

#[test]
fn a_filter_is_case_sensitive_and_a_name_that_matches_nothing_runs_nothing() {
    let options = TestOptions {
        filter: Some("ALPHA"),
        ..TestOptions::default()
    };
    let report = run_filtered(THREE, options);
    assert!(report.tests.is_empty(), "{report:#?}");
    assert_eq!(report.filtered.map(|f| f.left_out), Some(3));
}

#[test]
fn without_a_filter_every_test_runs_and_nothing_is_said_about_filtering() {
    let report = run_filtered(THREE, TestOptions::default());
    assert_eq!(report.tests.len(), 3);
    assert_eq!(report.filtered, None);
    assert!(!report.to_human("f.osk").contains("filtered out"));
    assert!(!report.to_json().contains("filtered"));
    assert_eq!(report.exit_code(), 1, "one test fails");
}

#[test]
fn a_test_in_a_package_is_named_after_its_module_in_both_reports() {
    let mut report = TestReport::default();
    let mut shouts = result("shouts", TestStatus::Passed);
    shouts.module = Some("util.text".into());
    report.tests.push(shouts);
    assert_eq!(report.tests[0].label(), "util.text: shouts");
    assert!(report
        .to_human("f.osk")
        .starts_with("test util.text: shouts ... ok\n"));
    assert!(
        report
            .to_json()
            .starts_with("{\"tests\":[{\"name\":\"shouts\",\"module\":\"util.text\","),
        "{}",
        report.to_json()
    );
}

#[test]
fn a_skipped_test_says_how_to_run_it_and_took_no_time() {
    let mut report = TestReport::default();
    report
        .tests
        .push(result("real config", TestStatus::Skipped));
    assert_eq!(
        report.to_human("f.osk"),
        "test real config ... skipped (#[integration]; run with --integration)\n\
         \n1 tests: 0 passed, 0 failed, 1 skipped\n"
    );
    assert_eq!(test_duration_ms(TestStatus::Skipped, Instant::now()), 0);
    assert_eq!(report.exit_code(), 0, "a skipped test is not a failure");
}

#[test]
fn written_snapshots_are_listed_by_status_and_counted_in_the_summary() {
    let mut report = TestReport::default();
    report.tests.push(result("shape", TestStatus::Passed));
    report.snapshots = Some(vec![
        Written {
            path: "snapshots/f/a.snap".into(),
            new: true,
        },
        Written {
            path: "snapshots/f/b.snap".into(),
            new: false,
        },
    ]);
    let human = report.to_human("f.osk");
    assert!(
        human
            .contains("\nsnapshots written:\nnew snapshots/f/a.snap\nchanged snapshots/f/b.snap\n"),
        "{human}"
    );
    assert!(human.ends_with(", 2 snapshots written\n"), "{human}");
    assert!(
        report.to_json().contains(
            ",\"snapshots\":[{\"path\":\"snapshots/f/a.snap\",\"status\":\"new\"},\
             {\"path\":\"snapshots/f/b.snap\",\"status\":\"changed\"}],"
        ),
        "{}",
        report.to_json()
    );
    report.snapshots = Some(vec![Written {
        path: "s.snap".into(),
        new: true,
    }]);
    assert!(report.to_human("f.osk").ends_with(", 1 snapshot written\n"));
    report.snapshots = Some(Vec::new());
    let human = report.to_human("f.osk");
    assert!(!human.contains("snapshots written:\n"), "{human}");
    assert!(human.ends_with(", 0 snapshots written\n"), "{human}");
}

#[test]
fn a_refused_file_exits_with_one_for_the_checker_and_two_for_the_runtime() {
    let checker = TestReport {
        diagnostics: vec![Diagnostic::new("E0001", "no", Span { start: 0, end: 1 })],
        ..TestReport::default()
    };
    assert_eq!(checker.exit_code(), 1);
    let runtime = TestReport {
        diagnostics: vec![Diagnostic::new("E0371", "no", Span { start: 0, end: 1 })],
        ..TestReport::default()
    };
    assert_eq!(runtime.exit_code(), 2);
    assert!(runtime.to_json().contains("\"diagnostics\":[{"));
}

#[test]
fn control_characters_in_a_message_become_visible_escapes() {
    use oska_run::escape_control;
    assert_eq!(escape_control("a\nb\rc\td"), "a\\nb\\rc\\td");
    assert_eq!(escape_control("x\u{1b}[0m\u{7}"), "x\\u{1b}[0m\\u{7}");
    assert_eq!(escape_control("plain \u{e9}"), "plain \u{e9}");
}
