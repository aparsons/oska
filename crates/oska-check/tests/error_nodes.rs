// SPDX-License-Identifier: Apache-2.0
//! A file with a syntax error is still checked (spec #1222, ticket #1230,
//! ADR 0066): a type error in code that touches no error node is reported
//! with the syntax error, and nothing is reported inside a broken item.
//! The position index is built for the intact code.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test code: a panic is a failed assertion"
)]

mod common;

use common::{check, check_modules};

/// `broken` has a syntax error and a type error inside it; `typed` is whole
/// and has a type error.
const SRC: &str = "\
fn broken() -> Int {
    let y = ;
    y + \"no\"
}

fn typed() -> Int {
    \"text\"
}

fn fine() -> Int {
    1
}
";

fn coded(src: &str, report: &oska_check::CheckReport) -> Vec<(&'static str, usize)> {
    report
        .diagnostics
        .iter()
        .map(|d| (d.code, src[..d.span.start].matches('\n').count() + 1))
        .collect()
}

#[test]
fn a_type_error_outside_a_broken_item_is_reported_with_its_syntax_error() {
    let report = check(SRC);
    let codes = coded(SRC, &report);
    assert!(
        codes.iter().any(|&(c, line)| c == "E0005" && line == 2),
        "{codes:?}"
    );
    assert!(
        codes.iter().any(|&(c, line)| c != "E0005" && line == 7),
        "{codes:?}"
    );
}

#[test]
fn no_error_is_reported_inside_a_broken_item() {
    let report = check(SRC);
    // The type error inside `broken` (`y + "no"`) is not reported: exactly
    // the syntax error and the type error of `typed` are.
    let found: Vec<(&str, &str)> = report
        .diagnostics
        .iter()
        .map(|d| (d.code, &SRC[d.span.start..d.span.end]))
        .collect();
    assert_eq!(
        found,
        [("E0005", ";"), ("E0220", "\"text\"")],
        "{:#?}",
        report.diagnostics
    );
}

#[test]
fn the_report_has_no_program_and_no_error_node_refusal() {
    let report = check(SRC);
    assert!(report.program.is_none());
    assert!(report.runnable().is_none());
    assert!(report.diagnostics.iter().all(|d| d.code != "E0171"));
}

#[test]
fn the_position_index_is_built_for_the_intact_code() {
    let report = check(SRC);
    assert!(report.recovered);
    let index = report
        .index
        .as_ref()
        .expect("a recovered report has an index");
    let at = |needle: &str| SRC.find(needle).expect("needle is in SRC");
    // The intact items are indexed...
    for (needle, name) in [("fn typed", "typed"), ("fn fine", "fine")] {
        let entry = index
            .at("", at(needle) + "fn ".len())
            .unwrap_or_else(|| panic!("no entry for {name}"));
        assert_eq!(entry.name, name);
    }
    // ...the broken function is indexed too (its other statements stay,
    // #1232), but nothing is indexed inside its broken statement.
    assert!(index.at("", at("fn broken") + "fn ".len()).is_some());
    let (from, to) = (at("let y"), at("y + ") + 4);
    assert!(
        index
            .entries
            .iter()
            .all(|e| e.span.end <= from || e.span.start >= to),
        "{:#?}",
        index.entries
    );
    assert!(index.at("", at("y + ")).is_none());
}

#[test]
fn a_package_module_with_a_syntax_error_reports_the_type_errors_of_every_module() {
    let report = check_modules(&[
        (
            "main",
            "fn main() {\n    let y = ;\n}\n\nfn wrong() -> Int {\n    \"a\"\n}\n",
        ),
        ("util", "fn bad() -> Int {\n    \"b\"\n}\n"),
    ]);
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(
        codes.iter().filter(|c| **c == "E0005").count(),
        1,
        "{codes:?}"
    );
    assert_eq!(codes.len(), 3, "{:#?}", report.diagnostics);
    assert!(report.index.is_some());
}

#[test]
fn a_broken_file_that_imports_a_std_module_still_resolves_its_names() {
    let src =
        "use std.json\n\nfn a(v: json.Value) -> Int {\n    1\n}\n\nfn b() {\n    let x = ;\n}\n";
    let report = check(src);
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["E0005"], "{:#?}", report.diagnostics);
}
