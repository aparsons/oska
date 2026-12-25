// SPDX-License-Identifier: Apache-2.0
//! ADR 0066: a tree with an error node is for reading only. `oskac build`,
//! `run` and `test` take the checked program from the report, so a report
//! with no program refuses all three. These tests make the
//! error node by hand.

use crate::{check_module, check_parsed, check_tree, link, CheckOptions};
use oska_syntax::ast::{Item, ItemKind, Visibility};
use oska_syntax::{parse_module_result, Span};

const GOOD: &str = "fn main() {\n}\n\ntest \"t\" {\n}\n";

fn with_error_node() -> (String, oska_syntax::ast::Module) {
    let src = GOOD.to_string();
    let mut module = parse_module_result(&src).module;
    module.items.push(Item {
        visibility: Visibility::Private,
        attributes: Vec::new(),
        kind: ItemKind::Error,
        span: Span { start: 0, end: 4 },
    });
    (src, module)
}

#[test]
fn the_same_program_without_the_error_node_has_a_program() {
    let report = check_module(GOOD);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert!(report.program.is_some());
}

#[test]
fn a_tree_with_an_error_node_has_no_program_for_build_run_or_test() {
    let (src, module) = with_error_node();
    let report = check_parsed(
        &src,
        &module,
        CheckOptions::default(),
        link::Modules::default(),
        false,
    );
    assert!(report.program.is_none());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["E0171"]);
}

#[test]
fn an_error_node_among_methods_is_refused_too() {
    let src = "struct S {}\nimpl S {\n    fn f() {\n    }\n}\n";
    let mut module = parse_module_result(src).module;
    for item in &mut module.items {
        if let ItemKind::Impl(decl) = &mut item.kind {
            decl.methods.push(Item {
                visibility: Visibility::Private,
                attributes: Vec::new(),
                kind: ItemKind::Error,
                span: Span { start: 0, end: 1 },
            });
        }
    }
    let report = check_parsed(
        src,
        &module,
        CheckOptions::default(),
        link::Modules::default(),
        false,
    );
    assert!(report.program.is_none());
    assert!(report.diagnostics.iter().any(|d| d.code == "E0171"));
}

#[test]
fn the_report_hands_build_run_and_test_no_program() {
    // `oskac build`, `oskac run` and `oskac test` each take their program
    // from `CheckReport::runnable`; their own refusals are tested at
    // `oskac`'s `build_report` and `oska-run`'s `run_report` and
    // `test_report`.
    let (src, module) = with_error_node();
    let report = check_tree(&src, &module, CheckOptions::default());
    assert!(report.runnable().is_none());
    assert!(check_module(GOOD).runnable().is_some());
}

#[test]
fn a_broken_report_with_no_syntax_error_keeps_e0171() {
    // An error node with no syntax error beside it: nothing else says the
    // file is broken, so the report must not come out empty.
    let (src, module) = with_error_node();
    let report = crate::check_broken(&src, module, Vec::new(), CheckOptions::default());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["E0171"]);
    assert!(report.recovered);
    assert!(report.runnable().is_none());
}
