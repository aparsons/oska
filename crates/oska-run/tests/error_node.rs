// SPDX-License-Identifier: Apache-2.0
//! ADR 0066, ticket #1228: a tree with an error node is for reading only.
//! `oskac run` and `oskac test` take the interpreter's entry points from
//! here, so a report made from such a tree runs nothing. The tests make the
//! error node by hand, so they do not depend on what the parser recovers.

use oska_check::{check_tree, CheckOptions, CheckReport};
use oska_run::{FakeHost, Limits, TestOptions};
use oska_syntax::ast::{Item, ItemKind, Visibility};
use oska_syntax::{parse_module_result, Span};

const SRC: &str = "fn main() {\n}\n\ntest \"t\" {\n}\n";

fn report(with_error_node: bool) -> CheckReport {
    let mut module = parse_module_result(SRC).module;
    if with_error_node {
        module.items.push(Item {
            visibility: Visibility::Private,
            attributes: Vec::new(),
            kind: ItemKind::Error,
            span: Span { start: 0, end: 2 },
        });
    }
    check_tree(SRC, &module, CheckOptions::default())
}

#[test]
fn oskac_run_refuses_a_tree_with_an_error_node() {
    let ok = oska_run::run_report(report(false), &mut FakeHost::new(), &[], Limits::NONE);
    assert_eq!(ok.exit_code, 0);
    assert!(ok.diagnostics.is_empty());

    let refused = oska_run::run_report(report(true), &mut FakeHost::new(), &[], Limits::NONE);
    assert_eq!(refused.exit_code, 1);
    assert!(refused.stdout.is_empty());
    let codes: Vec<&str> = refused.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["E0171"]);
}

#[test]
fn oskac_test_refuses_a_tree_with_an_error_node() {
    let ok = oska_run::test_report(report(false), &mut FakeHost::new(), TestOptions::default());
    assert_eq!(ok.tests.len(), 1);

    let refused = oska_run::test_report(report(true), &mut FakeHost::new(), TestOptions::default());
    assert!(refused.tests.is_empty(), "no test runs");
    let codes: Vec<&str> = refused.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, vec!["E0171"]);
}
