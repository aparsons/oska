// SPDX-License-Identifier: Apache-2.0
//! ADR 0066, spec #1222 ticket #1228: an error node never reaches build,
//! run or test. `oskac build`, `oskac run` and `oskac test` each take
//! their program from a check report, and a report with a diagnostic has
//! none, so a tree with an error node gets `E0180` and no program.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::{check_tree, CheckOptions};
use oska_syntax::ast::{Item, ItemKind, Visibility};
use oska_syntax::{parse_module, Span};

const SRC: &str = "fn main() {}\n??? not an item\n";

fn tree_with_error_node() -> oska_syntax::ast::Module {
    let mut module = parse_module("fn main() {}\n").expect("valid source parses");
    module.span = Span {
        start: 0,
        end: SRC.len(),
    };
    module.items.push(Item {
        visibility: Visibility::Private,
        attributes: Vec::new(),
        kind: ItemKind::Error,
        span: Span { start: 13, end: 29 },
    });
    module
}

#[test]
fn a_tree_with_an_error_node_is_refused_and_has_no_program() {
    for options in [CheckOptions::default(), CheckOptions { release: true }] {
        let report = check_tree(SRC, &tree_with_error_node(), options);
        let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, vec!["E0180"]);
        assert_eq!(report.diagnostics[0].span, Span { start: 13, end: 29 });
        assert!(report.program.is_none());
    }
}

#[test]
fn the_same_tree_without_the_error_node_has_a_program() {
    let module = parse_module("fn main() {}\n").expect("valid source parses");
    let report = check_tree("fn main() {}\n", &module, CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert!(report.program.is_some());
}
