// SPDX-License-Identifier: Apache-2.0
//! The parse result (spec #1222, ticket #1228): the tree with the list of
//! syntax errors. The parser does not recover yet, so a file with a syntax
//! error gives one error and no items, with the same code and message as
//! `parse_module`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_syntax::ast::{Item, ItemKind, Module, Visibility};
use oska_syntax::{parse_module, parse_module_recovering, Span};

#[test]
fn a_valid_file_gives_its_tree_and_no_error() {
    let src = "fn main() {}\n\nfn other() {}";
    let parsed = parse_module_recovering(src);
    assert!(parsed.errors.is_empty());
    assert!(parsed.module.error_nodes().is_empty());
    assert_eq!(Ok(parsed.module), parse_module(src));
}

#[test]
fn a_syntax_error_keeps_its_message_and_code() {
    let src = "fn main() {\n    let x = 1;\n}";
    let strict = parse_module(src).expect_err("a semicolon is a syntax error");
    let parsed = parse_module_recovering(src);
    assert_eq!(parsed.errors, vec![strict.clone()]);
    assert_eq!(parsed.clone().into_result(), Err(strict));
    assert!(parsed.module.items.is_empty());
    assert_eq!(
        parsed.module.span,
        Span {
            start: 0,
            end: src.len()
        }
    );
}

#[test]
fn an_error_node_is_found_in_a_tree() {
    let module = Module {
        items: vec![Item {
            visibility: Visibility::Private,
            attributes: Vec::new(),
            kind: ItemKind::Error,
            span: Span { start: 4, end: 9 },
        }],
        span: Span { start: 0, end: 9 },
    };
    assert_eq!(module.error_nodes(), vec![Span { start: 4, end: 9 }]);
}
