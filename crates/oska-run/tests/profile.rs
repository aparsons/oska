// SPDX-License-Identifier: Apache-2.0
//! `oskac profile`'s counting (spec #986, ticket #987): the steps each
//! frame takes, computed by hand from ADR 0021 (a call of a function
//! written in Oska, or a loop back-edge). A test fails if the counting
//! rule changes.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::profile::{profile_tests, ProfileReport};
use oska_run::{Limits, TestOptions};

fn profile_with(src: &str, limits: Limits) -> ProfileReport {
    let checked = oska_check::check_module(src);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let program = checked.program.expect("the program checks");
    profile_tests(&program, TestOptions::default(), limits)
}

fn profile(src: &str) -> ProfileReport {
    profile_with(src, Limits::NONE)
}

fn steps(report: &ProfileReport, name: &str) -> u64 {
    report
        .functions
        .iter()
        .find(|f| f.name == name)
        .map_or(0, |f| f.steps)
}

#[test]
fn a_loop_counts_one_step_per_back_edge_for_the_function_that_has_it() {
    let report = profile(
        "fn count(n: Int) -> Int {\n    var i = 0\n    while i < n {\n        i = i + 1\n    }\n    i\n}\n\ntest \"loop\" {\n    t.assert_eq(count(5), 5)\n}\n",
    );
    // `count` is entered once (1) and goes back 5 times (5); the test body has no loop.
    assert_eq!(steps(&report, "count"), 6);
    assert_eq!(steps(&report, "test \"loop\""), 0);
}

#[test]
fn a_recursion_counts_each_call_for_the_callee() {
    let report = profile(
        "fn down(n: Int) -> Int {\n    if n == 0 { 0 } else { down(n - 1) }\n}\n\ntest \"rec\" {\n    t.assert_eq(down(3), 0)\n}\n",
    );
    // down(3), down(2), down(1), down(0): 4 calls.
    assert_eq!(steps(&report, "down"), 4);
}

#[test]
fn a_call_chain_counts_each_function_once_per_call() {
    let report = profile(
        "fn leaf() -> Int { 1 }\n\nfn mid() -> Int { leaf() + leaf() }\n\nfn top() -> Int { mid() }\n\ntest \"chain\" {\n    t.assert_eq(top(), 2)\n}\n",
    );
    assert_eq!(steps(&report, "top"), 1);
    assert_eq!(steps(&report, "mid"), 1);
    assert_eq!(steps(&report, "leaf"), 2);
    // The most steps first, then by name.
    let names: Vec<&str> = report.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["leaf", "mid", "top", "test \"chain\""]);
}

#[test]
fn a_loop_in_a_test_body_counts_for_the_test() {
    let report = profile(
        "test \"body\" {\n    var i = 0\n    while i < 3 {\n        i = i + 1\n    }\n    t.assert_eq(i, 3)\n}\n",
    );
    assert_eq!(steps(&report, "test \"body\""), 3);
    assert_eq!(report.tests.len(), 1);
    assert!(report.tests[0].passed);
    assert_eq!(report.tests[0].steps, 3);
}

#[test]
fn the_report_does_not_depend_on_the_order_of_the_tests() {
    let f = "fn f() -> Int { 1 }\n\n";
    let a = "test \"a\" {\n    t.assert_eq(f(), 1)\n}\n\n";
    let b = "test \"b\" {\n    t.assert_eq(f() + f(), 2)\n}\n";
    let first = profile(&format!("{f}{a}{b}"));
    let second = profile(&format!("{f}{b}{a}"));
    assert_eq!(steps(&first, "f"), 3);
    // Only the tests' own positions differ, with the text.
    let names = |r: &ProfileReport| -> Vec<(String, u64)> {
        r.functions
            .iter()
            .map(|f| (f.name.clone(), f.steps))
            .collect()
    };
    assert_eq!(names(&first), names(&second));
    assert_eq!(first.tests, second.tests);
}

#[test]
fn the_profile_honours_the_step_limit() {
    let limits = Limits {
        max_steps: Some(10),
        ..Limits::NONE
    };
    let report = profile_with("test \"endless\" {\n    while true {}\n}\n", limits);
    assert_eq!(report.tests.len(), 1);
    assert!(!report.tests[0].passed, "stopped at the limit");
    assert_eq!(steps(&report, "test \"endless\""), 10);
}

fn inclusive(report: &ProfileReport, name: &str) -> u64 {
    report
        .functions
        .iter()
        .find(|f| f.name == name)
        .map_or(0, |f| f.inclusive)
}

#[test]
fn inclusive_and_exclusive_steps_add_up_along_a_call_chain() {
    let report = profile(
        "fn leaf() -> Int { 1 }\n\nfn mid() -> Int { leaf() + leaf() }\n\nfn top() -> Int { mid() }\n\ntest \"chain\" {\n    t.assert_eq(top(), 2)\n}\n",
    );
    // Exclusive: top 1, mid 1, leaf 2. Inclusive adds the callees'.
    assert_eq!(inclusive(&report, "leaf"), 2);
    assert_eq!(inclusive(&report, "mid"), 1 + 2);
    assert_eq!(inclusive(&report, "top"), 1 + 1 + 2);
    assert_eq!(inclusive(&report, "test \"chain\""), 4);
    let exclusive: u64 = report.functions.iter().map(|f| f.steps).sum();
    assert_eq!(exclusive, report.tests[0].steps);
}

#[test]
fn a_recursion_counts_its_steps_once_in_its_outermost_call() {
    let report = profile(
        "fn down(n: Int) -> Int {\n    if n == 0 { 0 } else { down(n - 1) }\n}\n\ntest \"rec\" {\n    t.assert_eq(down(3), 0)\n}\n",
    );
    assert_eq!(steps(&report, "down"), 4);
    assert_eq!(inclusive(&report, "down"), 4);
}

#[test]
fn a_call_site_names_its_caller_callee_and_cost() {
    let report = profile(
        "fn leaf() -> Int { 1 }\n\nfn mid() -> Int { leaf() + leaf() }\n\ntest \"sites\" {\n    t.assert_eq(mid(), 2)\n}\n",
    );
    let sites: Vec<(&str, &str, u64, u64)> = report
        .sites
        .iter()
        .map(|s| (s.caller.as_str(), s.callee.as_str(), s.calls, s.steps))
        .collect();
    // The test calls `mid` (3 steps: `mid` and its two calls of `leaf`),
    // and `mid` calls `leaf` from two sites, one step each.
    assert_eq!(
        sites,
        [
            ("test \"sites\"", "mid", 1, 3),
            ("mid", "leaf", 1, 1),
            ("mid", "leaf", 1, 1),
        ]
    );
    assert!(report.sites[1].span.start < report.sites[2].span.start);
}
