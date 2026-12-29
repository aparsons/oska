// SPDX-License-Identifier: Apache-2.0
//! The flow path of the classification errors (#1451): `E0321`, `E0323`
//! and `E0328` list where the value got the level that was refused, each
//! step, and where it is refused, in one function.
//!
//! `tests/fixtures/flow_path_classification.osk` has one function per
//! route. To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test flow_path_classification`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const FIXTURE: &str = "crates/oskac/tests/fixtures/flow_path_classification.osk";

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
    assert_golden(&check(None), "check_flow_path_classification.txt");
}

#[test]
fn the_json_report_carries_the_path_as_related_spans_in_order() {
    assert_golden(
        &check(Some("--format=json")),
        "check_flow_path_classification.json",
    );
}

/// Declarations the cases share.
const PRELUDE: &str = "struct Two<T> {\n    x: Classified<String, Restricted>,\n    y: T,\n}\n\
    struct Pair<T> {\n    a: T,\n    b: T,\n}\n\
    fn store(line: String) -> Int {\n    line.len()\n}\n\
    fn keep(line: Classified<String, Internal>) -> Int {\n    1\n}\n\
    fn second<T, U>(a: T, b: U) -> U {\n    b\n}\n\
    fn under<T>(label: Classified<String, Confidential>, v: T) -> T {\n    v\n}\n\
    struct G<T> {\n    v: T,\n}\nimpl<T> G<T> {\n    fn update(var self, h: fn() -> T) {\n        self.v = h()\n    }\n}\n\
    fn load() -> Classified<String, Confidential> {\n    \"x\"\n}\n\
    struct H<T> {\n    v: T,\n}\nimpl H<Classified<String, Confidential>> {\n    fn reset(var self) {\n        self.v = load()\n    }\n}\n";

/// What `oskac check` says of `body`, a function of two `Confidential`
/// values `a` and `b` and a `Public` one `p`.
fn check_body(body: &str) -> String {
    static CASES: AtomicUsize = AtomicUsize::new(0);
    let case = CASES.fetch_add(1, Ordering::Relaxed).to_string();
    let scratch = Scratch::new("oskac-flow-class", &case);
    let source = format!(
        "{PRELUDE}fn f(a: Classified<String, Confidential>, \
         b: Classified<String, Confidential>, p: String) -> Int {{\n{body}\n}}\n"
    );
    std::fs::write(scratch.path().join("case.osk"), source).expect("should write");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "case.osk"])
        .current_dir(scratch.path())
        .output()
        .expect("oskac should run");
    String::from_utf8(output.stderr).expect("output should be UTF-8")
}

/// Each body is refused with one `E0321` and no path, since more than one
/// source could apply, or the syntax does not say which.
#[test]
fn a_source_that_is_not_certain_gets_no_path() {
    for body in [
        "var x = a\n x = b\n store(x)",
        "store(\"{a} {b}\")",
        "let q = Pair(a: a, b: p)\n store(q.a)",
        "let s = second(a, b)\n store(s)",
        "let s = if p.len() > 0 { a } else { b }\n store(s)",
        "let xs = [p].map(|x| b)\n for y in xs {\n store(y)\n }\n 0",
        "let s = under(a, b)\n store(s)",
        "var g = G(v: a)\n g.update(|| b)\n store(g.v)",
        "var g = G(v: a)\n g.update(|| b)\n store(\"{g.v}\")",
        "var g = H(v: a)\n g.reset()\n store(g.v)",
        "var g = H(v: a)\n g.reset()\n store(\"{g.v}\")",
        "let g = || a\n let y = g()\n store(y)",
        "var x: Classified<String, Confidential> = \"lit\"\n x = a\n store(x)",
    ] {
        let report = check_body(body);
        assert_eq!(report.matches("error[").count(), 1, "{body}\n{report}");
        assert!(report.contains("error[E0321]"), "{body}\n{report}");
        assert!(!report.contains("flow: "), "{body}\n{report}");
    }
}

/// A `Public` value beside the classified one is no source.
#[test]
fn only_the_values_at_the_refused_level_are_sources() {
    let report = check_body("var x = p\n x = a\n keep(x)");
    assert!(
        report.contains("classified `Confidential` from the parameter `a`"),
        "{report}"
    );
    assert!(!report.contains("parameter `p`"), "{report}");
}

/// A generic result comes from its argument, not from a parameter beside it
/// whose level is written.
#[test]
fn a_path_passes_a_generic_function_through_its_argument() {
    let report = check_body("let s = under(p, a)\n store(s)");
    assert!(
        report.contains("from the parameter `a`") && report.contains("through `under`"),
        "{report}"
    );
}

/// A struct with a field that writes a level beside one that does not.
#[test]
fn a_field_that_declares_nothing_is_no_start() {
    let two = "let two = Two(x: \"x\", y: a)\n store(two.y)";
    let report = check_body(two);
    assert!(report.contains("error[E0321]"), "{report}");
    assert!(!report.contains("flow: "), "{report}");
    let report =
        check_body("0\n}\nfn g(t: Two<Classified<String, Confidential>>) -> Int {\n store(t.y)");
    assert!(
        report.contains("classified `Confidential` from the parameter `t`")
            && report.contains("the field `y`"),
        "{report}"
    );
    assert!(!report.contains("from the field"), "{report}");
    let report = check_body("0\n}\nfn g(t: Two<Int>) -> Int {\n store(t.x)");
    assert!(
        report.contains("classified `Restricted` from the field `x`"),
        "{report}"
    );
}
