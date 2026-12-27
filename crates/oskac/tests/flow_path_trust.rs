// SPDX-License-Identifier: Apache-2.0
//! The flow path of `E0300` (#1450): where the untrusted value got its
//! flag, each step, and where it is refused, in one function.
//!
//! `tests/fixtures/flow_path_trust.osk` has one function per route. To
//! regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test flow_path_trust` and review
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

const FIXTURE: &str = "crates/oskac/tests/fixtures/flow_path_trust.osk";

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

/// Each `E0300` of the human report, as the line it is at and the lines of
/// its flow path, each `line:column message`.
fn paths() -> Vec<(usize, Vec<String>)> {
    let mut paths: Vec<(usize, Vec<String>)> = Vec::new();
    for line in check(None).lines() {
        if let Some(step) = line.strip_prefix(&format!("    flow: {FIXTURE}:")) {
            let (at, message) = step.split_once(": ").expect("a step has a message");
            let path = paths.last_mut().expect("a step follows a diagnostic");
            path.1.push(format!("{at} {message}"));
        } else if line.contains("error[E0300]") {
            let at = line
                .strip_prefix(&format!("{FIXTURE}:"))
                .and_then(|rest| rest.split(':').next())
                .and_then(|line| line.parse().ok())
                .expect("a diagnostic is located");
            paths.push((at, Vec::new()));
        }
    }
    paths
}

/// The path of the `E0300` at `line`.
fn path_at(line: usize) -> Vec<String> {
    paths()
        .into_iter()
        .find(|(at, _)| *at == line)
        .expect("an E0300 at that line")
        .1
}

#[test]
fn a_path_passes_through_let_interpolation_and_a_branch() {
    assert_eq!(
        path_at(23),
        [
            "15:12 untrusted from the parameter `raw`",
            "16:9 bound to `name`",
            "17:24 interpolated into a string",
            "17:9 bound to `line`",
            "19:9 the value of this `if` branch",
            "18:9 bound to `shown`",
            "23:9 refused here",
        ]
    );
}

#[test]
fn a_path_from_a_parameter_starts_at_the_parameter() {
    assert_eq!(
        path_at(28),
        [
            "27:11 untrusted from the parameter `raw`",
            "28:9 refused here"
        ]
    );
}

#[test]
fn a_path_can_start_at_a_field() {
    assert_eq!(
        path_at(33),
        ["33:9 untrusted from the field `path`", "33:9 refused here"]
    );
}

#[test]
fn a_path_stops_at_a_call_of_another_function() {
    assert_eq!(
        path_at(43),
        [
            "42:18 untrusted from this call of `load`",
            "42:9 bound to `loaded`",
            "43:9 refused here",
        ]
    );
}

#[test]
fn a_path_starts_at_a_capability_call_and_passes_question_mark_and_a_method() {
    assert_eq!(
        path_at(49),
        [
            "48:16 untrusted from this call of `read_to_string`",
            "48:16 taken by `?`",
            "48:9 bound to `text`",
            "49:12 through `trim`",
            "49:12 refused here",
        ]
    );
}

#[test]
fn a_path_passes_a_list_a_loop_and_an_assignment() {
    assert_eq!(
        path_at(60),
        [
            "53:11 untrusted from the parameter `raw`",
            "55:5 added to `seen` by `push`",
            "57:9 each item is bound to `item`",
            "59:9 assigned to `last`",
            "60:29 refused here",
        ]
    );
}

#[test]
fn a_path_passes_a_match_pattern() {
    assert_eq!(
        path_at(68),
        [
            "66:12 untrusted from the parameter `maybe`",
            "68:14 matched into `found`",
            "68:28 refused here",
        ]
    );
}

#[test]
fn a_path_passes_a_generic_function_through_its_argument() {
    assert_eq!(
        path_at(80),
        [
            "78:9 untrusted from the parameter `raw`",
            "79:16 through `keep`",
            "79:9 bound to `same`",
            "80:9 refused here",
        ]
    );
}

#[test]
fn no_step_says_to_vouch_for_the_value() {
    for (_, path) in paths() {
        assert!(!path.is_empty());
        assert!(!path.iter().any(|step| step.contains("assume_trusted")));
    }
}

/// A chain of bindings far longer than any real one gets no path, and the
/// checker neither overflows its stack nor follows a cycle for ever.
#[test]
fn a_very_long_chain_and_a_cycle_are_checked_without_a_path() {
    let mut source = String::from(
        "fn run(command: String) -> Int {\n    command.len()\n}\n\
         fn long(a0: Untrusted<String>) -> Int {\n",
    );
    for i in 1..5000 {
        source.push_str(&format!("    let a{i} = a{}\n", i - 1));
    }
    source.push_str(
        "    run(a4999)\n}\n\
         fn cycle(raw: Untrusted<String>) -> Int {\n    var x = raw\n    var y = x\n    \
         while true {\n        x = y\n        y = x\n    }\n    run(y)\n}\n",
    );
    let scratch = Scratch::new("oskac-flow-path", "long");
    std::fs::write(scratch.path().join("long.osk"), &source).expect("should write");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "long.osk"])
        .current_dir(scratch.path())
        .output()
        .expect("oskac should run");
    let stderr = String::from_utf8(output.stderr).expect("output should be UTF-8");
    assert_eq!(stderr.matches("error[E0300]").count(), 2, "{stderr}");
    assert_eq!(stderr.matches("flow: ").count(), 4, "{stderr}");
}

/// Declarations the no-guess cases share; `run` wants trusted text.
const PRELUDE: &str = "struct Pair<T> {\n    a: T,\n    b: T,\n}\n\
    enum M {\n    Two(Untrusted<String>, Untrusted<String>),\n}\n\
    fn run(command: String) -> Int {\n    command.len()\n}\n\
    fn load() -> Untrusted<String> {\n    \"x\"\n}\n\
    fn second<T, U>(a: T, b: U) -> U {\n    b\n}\n\
    struct G<T> {\n    v: T,\n}\nimpl<T> G<T> {\n    fn update(var self, h: fn() -> T) {\n        self.v = h()\n    }\n}\n\
    struct H<T> {\n    v: T,\n}\nimpl H<Untrusted<String>> {\n    fn reset(var self) {\n        self.v = load()\n    }\n}\n";

/// What `oskac check` says of `body`, a function of `a` and `b`.
fn check_body(body: &str) -> String {
    check_source(&format!(
        "{PRELUDE}fn f(a: Untrusted<String>, b: Untrusted<String>) -> Int {{\n{body}\n}}\n"
    ))
}

/// What `oskac check` says of `source`.
fn check_source(source: &str) -> String {
    static CASES: AtomicUsize = AtomicUsize::new(0);
    let case = CASES.fetch_add(1, Ordering::Relaxed).to_string();
    let scratch = Scratch::new("oskac-flow-path", &case);
    std::fs::write(scratch.path().join("case.osk"), source).expect("should write");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "case.osk"])
        .current_dir(scratch.path())
        .output()
        .expect("oskac should run");
    String::from_utf8(output.stderr).expect("output should be UTF-8")
}

/// Each body is refused with `E0300` alone, and no path, since more than
/// one source could apply.
fn assert_no_path(bodies: &[&str]) {
    for body in bodies {
        let report = check_body(body);
        assert_eq!(report.matches("error[").count(), 1, "{body}\n{report}");
        assert!(report.contains("error[E0300]"), "{body}\n{report}");
        assert!(!report.contains("flow: "), "{body}\n{report}");
    }
}

/// A struct with a field that writes the flag beside one that does not.
const HOLDER: &str = "struct Two<T> {\n    a: Untrusted<String>,\n    b: T,\n}\n";

#[test]
fn a_field_that_declares_nothing_is_no_start() {
    let report = check_source(&format!(
        "{PRELUDE}{HOLDER}fn f(raw: Untrusted<String>) -> Int {{\n    \
         let t = Two(a: \"x\", b: raw)\n    run(t.b)\n}}\n"
    ));
    assert!(report.contains("error[E0300]"), "{report}");
    assert!(!report.contains("flow: "), "{report}");
    let report = check_source(&format!(
        "{PRELUDE}{HOLDER}fn f(t: Two<Untrusted<String>>) -> Int {{\n    run(t.b)\n}}\n"
    ));
    assert!(
        report.contains("untrusted from the parameter `t`") && report.contains("the field `b`"),
        "{report}"
    );
    assert!(!report.contains("from the field"), "{report}");
    let report = check_source(&format!(
        "{PRELUDE}{HOLDER}fn f(t: Two<Int>) -> Int {{\n    run(t.a)\n}}\n"
    ));
    assert!(report.contains("untrusted from the field `a`"), "{report}");
}

#[test]
fn a_reassigned_name_gets_no_path() {
    assert_no_path(&[
        "var x = a\n x = b\n run(x)",
        "var x = a\n x = load()\n run(x)",
        "var x = a\n x = \"{b}\"\n run(x)",
    ]);
}

#[test]
fn a_field_of_a_constructed_value_gets_no_path() {
    assert_no_path(&[
        "let p = Pair(a: a, b: b)\n run(p.b)",
        "var p = Pair(a: a, b: \"x\")\n p.b = b\n run(p.b)",
        "let p = Pair(a: a, b: b)\n run(\"{p.b}\")",
    ]);
}

#[test]
fn a_result_that_may_come_from_either_argument_gets_no_path() {
    assert_no_path(&[
        "let s = second(a, b)\n run(s)",
        "let s = if a.len() > 0 { a } else { b }\n run(s)",
    ]);
}

#[test]
fn a_call_given_a_function_gets_no_path() {
    assert_no_path(&[
        "let xs = [a]\n let ys = xs.map(|x| b)\n for y in ys {\n run(y)\n }\n 0",
        "let pick = |x: Int| b\n let ys = [1].map(pick)\n for y in ys {\n run(y)\n }\n 0",
        "let pick = |x| x\n let s = pick(a)\n let t = pick(b)\n run(s)",
    ]);
}

#[test]
fn a_field_a_method_overwrites_from_a_function_gets_no_path() {
    assert_no_path(&[
        "var g = G(v: a)\n g.update(|| b)\n run(g.v)",
        "var g = G(v: a)\n g.update(|| b)\n run(\"{g.v}\")",
    ]);
    let report = check_source(&format!(
        "{PRELUDE}struct W {{\n    g: G<Untrusted<String>>,\n}}\n\
         impl W {{\n    fn go(var self, b: Untrusted<String>) -> Int {{\n        \
         self.g.update(|| b)\n        run(self.g.v)\n    }}\n}}\n"
    ));
    assert!(report.contains("error[E0300]"), "{report}");
    assert!(!report.contains("flow: "), "{report}");
}

#[test]
fn a_receiver_of_a_declared_mutating_method_gets_no_path() {
    assert_no_path(&[
        "var g = H(v: a)\n g.reset()\n run(g.v)",
        "var g = H(v: a)\n g.reset()\n run(\"{g.v}\")",
        "var g = H(v: a)\n g.reset()\n let k = g\n run(k.v)",
        "var i = 0\n var g = H(v: a)\n while i < 2 {\n run(g.v)\n g.reset()\n i = i + 1\n }\n 0",
    ]);
    for read in ["self.h.v", "\"{self.h.v}\""] {
        let report = check_source(&format!(
            "{PRELUDE}struct W {{\n    h: H<Untrusted<String>>,\n}}\n\
             impl W {{\n    fn go(var self) -> Int {{\n        \
             self.h.reset()\n        run({read})\n    }}\n}}\n"
        ));
        assert!(report.contains("error[E0300]"), "{report}");
        assert!(!report.contains("flow: "), "{report}");
    }
    // The field's own declaration is no start either.
    for read in ["r.path", "\"{r.path}\""] {
        let report = check_source(&format!(
            "{PRELUDE}struct R {{\n    path: Untrusted<String>,\n}}\n\
             impl R {{\n    fn reset(var self) {{\n        self.path = load()\n    }}\n}}\n\
             fn f() -> Int {{\n    var r = R(path: \"x\")\n    r.reset()\n    run({read})\n}}\n"
        ));
        assert!(report.contains("error[E0300]"), "{report}");
        assert!(!report.contains("flow: "), "{report}");
    }
}

#[test]
fn a_built_in_mutation_keeps_the_path() {
    let report = check_body("var xs = [\"x\"]\n xs.push(a)\n for y in xs {\n run(y)\n }\n 0");
    assert!(report.contains("added to `xs` by `push`"), "{report}");
}

#[test]
fn a_call_of_a_function_value_gets_no_path() {
    assert_no_path(&[
        "let g = || a\n let y = g()\n run(y)",
        "let g = || a\n run(g())",
    ]);
}

#[test]
fn a_name_matched_out_of_several_values_gets_no_path() {
    assert_no_path(&[
        "match M.Two(a, b) {\n M.Two(x, y) => run(y)\n }",
        "match M.Two(a, \"x\") {\n M.Two(x, y) => run(y)\n }",
    ]);
}

#[test]
fn a_fieldless_variant_adds_no_source() {
    let report = check_body(
        "var x = Option.None\n x = Some(a)\n match x {\n Some(v) => run(v)\n None => 0\n }",
    );
    assert!(
        report.contains("untrusted from the parameter `a`"),
        "{report}"
    );
    assert!(!report.contains("the field"), "{report}");
}

#[test]
fn lowering_a_classification_keeps_the_path() {
    let source = format!(
        "{PRELUDE}fn f(declass: Declassify, a: Untrusted<String>) -> Int {{\n    \
         let s = declass.lower(a, Public)\n    run(s)\n}}\n"
    );
    let report = check_source(&source);
    assert!(
        report.contains("untrusted from the parameter `a`"),
        "{report}"
    );
    assert!(report.contains("through `lower`"), "{report}");
}

#[test]
fn a_field_of_self_written_in_the_method_gets_no_path() {
    let source = format!(
        "{PRELUDE}struct Request {{\n    path: Untrusted<String>,\n}}\n\
         impl Request {{\n    fn go(var self, b: Untrusted<String>) -> Int {{\n        \
         self.path = b\n        run(self.path)\n    }}\n}}\n"
    );
    let report = check_source(&source);
    assert!(report.contains("error[E0300]"), "{report}");
    assert!(!report.contains("flow: "), "{report}");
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
    assert_golden(&check(None), "check_flow_path_trust.txt");
}

#[test]
fn the_json_report_carries_the_path_as_related_spans_in_order() {
    assert_golden(&check(Some("--format=json")), "check_flow_path_trust.json");
}
