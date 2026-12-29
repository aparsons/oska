// SPDX-License-Identifier: Apache-2.0
//! The flow path of the secret errors (#1452): `E0350` to `E0356` list
//! where the value became a secret, each step, and where it is refused, in
//! one function.
//!
//! `tests/fixtures/flow_path_secret.osk` has one function per route. To
//! regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test flow_path_secret` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const FIXTURE: &str = "crates/oskac/tests/fixtures/flow_path_secret.osk";

/// What `oskac check` on the fixture wrote: the human format puts
/// diagnostics on stderr, the JSON report is on stdout.
fn check(format: Option<&str>) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.args(["check", FIXTURE]).current_dir(&root);
    if let Some(format) = format {
        command.arg(format);
    }
    let output = command.output().expect("oskac should run");
    assert!(!output.status.success(), "the fixture should fail to check");
    let stderr = String::from_utf8(output.stderr).expect("output should be UTF-8");
    let stdout = String::from_utf8(output.stdout).expect("output should be UTF-8");
    format!("{stderr}{stdout}")
}

fn assert_golden(actual: &str, name: &str) {
    let golden: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, actual).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        actual == expected,
        "the report differs from {}; rerun with UPDATE_GOLDEN=1 if the change is intended\n{actual}",
        golden.display()
    );
}

#[test]
fn the_human_report_prints_the_path() {
    assert_golden(&check(None), "check_flow_path_secret.txt");
}

#[test]
fn the_json_report_carries_the_path_as_related_spans_in_order() {
    assert_golden(&check(Some("--format=json")), "check_flow_path_secret.json");
}

/// Declarations the cases share.
const PRELUDE: &str = "struct Two<T> {\n    x: Secret<String>,\n    y: T,\n}\n\
    struct Pair<T> {\n    a: T,\n    b: T,\n}\n\
    fn second<T, U>(a: T, b: U) -> U {\n    b\n}\n\
    fn under<T>(label: Secret<String>, v: T) -> T {\n    v\n}\n\
    struct G<T> {\n    v: T,\n}\nimpl<T> G<T> {\n    fn update(var self, h: fn() -> T) {\n        self.v = h()\n    }\n}\n\
    fn load() -> Secret<U32> {\n    Secret.new(1)\n}\n\
    struct H<T> {\n    v: T,\n}\nimpl H<Secret<U32>> {\n    fn reset(var self) {\n        self.v = load()\n    }\n}\n";

/// What `oskac check` says of `body`, the body of a function of the
/// secrets `a` and `b`, the secret bytes `m` and `n`, and a public `p`.
fn check_body(body: &str, format: Option<&str>) -> String {
    static CASES: AtomicUsize = AtomicUsize::new(0);
    let case = CASES.fetch_add(1, Ordering::Relaxed).to_string();
    let scratch = Scratch::new("oskac-flow-secret", &case);
    let source = format!(
        "{PRELUDE}fn f(a: Secret<String>, b: Secret<String>, m: Secret<U32>, \
         n: Secret<U32>, p: String) -> Int {{\n{body}\n}}\n"
    );
    std::fs::write(scratch.path().join("case.osk"), source).expect("should write");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(["check", "case.osk"])
        .current_dir(scratch.path());
    if let Some(format) = format {
        command.arg(format);
    }
    let output = command.output().expect("oskac should run");
    let stderr = String::from_utf8(output.stderr).expect("output should be UTF-8");
    let stdout = String::from_utf8(output.stdout).expect("output should be UTF-8");
    format!("{stderr}{stdout}")
}

/// Each body is refused with one error and no path, since more than one
/// source could apply, or the syntax does not say which.
#[test]
fn a_source_that_is_not_certain_gets_no_path() {
    for body in [
        "var x = a\n x = b\n let s = \"{x}\"\n 0",
        "let x = a == b\n 0",
        "let x = m.ct_eq(n)\n if x {\n 1\n } else {\n 0\n }",
        "let s = m + n\n let d = s < 3\n 0",
        "let x = m.ct_eq(Secret.new(1))\n let y = n.ct_eq(Secret.new(1))\n let z = x && y\n 0",
        "let q = Pair(a: a, b: b)\n let s = \"{q.a}\"\n 0",
        "let s = second(a, b)\n let t = \"{s}\"\n 0",
        "let s = under(a, b)\n let t = \"{s}\"\n 0",
        "var g = G(v: a)\n g.update(|| b)\n let t = \"{g.v}\"\n 0",
        "var g = H(v: m)\n g.reset()\n let t = \"{g.v}\"\n 0",
        "let g = || a\n let y = g()\n let t = \"{y}\"\n 0",
        "let s = if p.len() > 0 { a } else { b }\n let t = \"{s}\"\n 0",
        "let xs = [p].map(|x| b)\n let t = \"{xs}\"\n 0",
    ] {
        let report = check_body(body, None);
        assert_eq!(report.matches("error[").count(), 1, "{body}\n{report}");
        assert!(report.contains("error[E035"), "{body}\n{report}");
        assert!(!report.contains("flow: "), "{body}\n{report}");
    }
}

/// The other secret errors list a path too.
#[test]
fn every_kind_of_secret_use_lists_the_path() {
    for (code, body) in [
        ("E0352", "let x = a\n let s = x.to_string()\n 0"),
        ("E0353", "match m {\n _ => 0\n }"),
        ("E0354", "let i = m\n let s = p.slice(i, 3)\n 0"),
        ("E0355", "let d = m\n let q = 8 / d\n 0"),
        ("E0355", "let d = m\n let q = 1 << d\n 0"),
        ("E0356", "let x = m\n let big = x > 3\n 0"),
    ] {
        let report = check_body(body, None);
        assert_eq!(report.matches("error[").count(), 1, "{body}\n{report}");
        assert!(
            report.contains(&format!("error[{code}]")),
            "{body}\n{report}"
        );
        assert!(
            report.contains(": secret from the parameter `"),
            "{body}\n{report}"
        );
        assert!(report.contains(": refused here"), "{body}\n{report}");
    }
}

/// A path holds names and places: no literal a secret is made from, or
/// compared with, is in one.
#[test]
fn no_secret_value_appears_in_a_path() {
    let body = "let made: Secret<U32> = Secret.new(918273645)\n \
                let copy = made\n let s = \"hunter2 {copy}\"\n 0";
    let human = check_body(body, None);
    assert!(human.contains("flow: "), "{human}");
    let json = check_body(body, Some("--format=json"));
    assert!(json.contains("\"related\""), "{json}");
    for report in [human, json] {
        assert!(!report.contains("918273645"), "{report}");
        assert!(!report.contains("hunter2"), "{report}");
    }
}
