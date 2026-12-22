// SPDX-License-Identifier: Apache-2.0
//! The parser's result carries the tree and every syntax error, and the
//! tree can hold an error node (spec #1222, ticket #1228). The parser makes
//! no error node yet, so these tests pin the shape, the unchanged behavior
//! of a syntax error, and a hand-made error node.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_syntax::ast::{Item, ItemKind, Visibility};
use oska_syntax::{module_to_json, parse_module, parse_module_result, Span};

fn error_item(start: usize, end: usize) -> Item {
    Item {
        visibility: Visibility::Private,
        attributes: Vec::new(),
        kind: ItemKind::Error,
        span: Span { start, end },
    }
}

#[test]
fn a_valid_file_has_a_tree_and_no_errors() {
    let result = parse_module_result("fn main() {}\n");
    assert!(result.errors.is_empty());
    assert_eq!(result.module.items.len(), 1);
    assert!(!result.module.has_error_node());
}

#[test]
fn a_syntax_error_is_in_the_result_and_still_the_error_of_parse_module() {
    let src = "fn main() {\n    let x = ;\n}\n";
    let result = parse_module_result(src);
    let direct = parse_module(src).expect_err("a syntax error");
    assert_eq!(result.errors, vec![direct.clone()]);
    assert!(!result.module.has_error_node());
    assert_eq!(result.into_result(), Err(direct));
}

#[test]
fn a_lexer_error_keeps_its_code_and_message() {
    let result = parse_module_result("fn main() { $ }\n");
    let direct = parse_module("fn main() { $ }\n").expect_err("a lexer error");
    assert_eq!(direct.code, "E0001");
    assert_eq!(result.errors, vec![direct]);
}

#[test]
fn a_hand_made_error_node_is_found_at_the_top_and_among_methods() {
    let mut module = parse_module_result("fn main() {}\n").module;
    assert!(!module.has_error_node());
    module.items.push(error_item(13, 20));
    assert!(module.has_error_node());

    let mut with_impl = parse_module_result("struct S {}\nimpl S {\n    fn f() {}\n}\n").module;
    assert!(!with_impl.has_error_node());
    for item in &mut with_impl.items {
        if let ItemKind::Impl(decl) = &mut item.kind {
            decl.methods.push(error_item(0, 1));
        }
    }
    assert!(with_impl.has_error_node());
}

#[test]
fn the_export_names_an_error_node() {
    let mut module = parse_module_result("fn main() {}\n").module;
    module.items.push(error_item(13, 20));
    let json = module_to_json(&module, "a.osk");
    assert!(json.contains("ErrorItem"), "{json}");
}
