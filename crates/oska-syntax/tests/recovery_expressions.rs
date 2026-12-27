// SPDX-License-Identifier: Apache-2.0
//! Expression-level parser recovery (spec #1222, ticket #1233, ADR 0066):
//! inside a statement, the parser repairs a missing closing bracket or a
//! missing operand and records an error node for the smallest region it
//! can, so one half-typed expression affects as little code as possible.
//!
//! Seam: the parser's public function, with golden broken expressions and
//! a bounded cut-at-every-token sweep over a valid function.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test code: a failed expect or index fails the test"
)]

use oska_syntax::ast::{Block, ExprKind, ItemKind, Module, StmtKind};
use oska_syntax::{parse_module_result, ParseResult};

/// The body of the first function of the tree.
fn body(module: &Module) -> &Block {
    match &module.items.first().expect("an item").kind {
        ItemKind::Fn(decl) => decl.body.as_ref().expect("a body"),
        other => panic!("not a function: {other:?}"),
    }
}

/// One letter per statement: `L` let, `E` expression, `R` return, `?` error node.
fn shape(block: &Block) -> String {
    block
        .stmts
        .iter()
        .map(|s| match s.kind {
            StmtKind::Let { .. } => 'L',
            StmtKind::Expr(_) => 'E',
            StmtKind::Return(_) => 'R',
            StmtKind::Error { .. } => '?',
            _ => 'o',
        })
        .collect()
}

/// The source text of every error node, in source order.
fn nodes<'a>(src: &'a str, result: &ParseResult) -> Vec<&'a str> {
    result
        .module
        .error_node_spans()
        .iter()
        .map(|s| &src[s.start..s.end])
        .collect()
}

/// What every parse of any text must hold.
fn assert_sane(src: &str, result: &ParseResult) {
    assert!(result.errors.len() <= 100, "{} errors", result.errors.len());
    for error in &result.errors {
        assert!(
            error.span.start <= error.span.end && error.span.end <= src.len(),
            "error span {:?} outside {} bytes",
            error.span,
            src.len()
        );
    }
    for span in result.module.error_node_spans() {
        assert!(
            span.start < span.end && span.end <= src.len(),
            "error node span {span:?} outside {} bytes",
            src.len()
        );
    }
    if !result.errors.is_empty() {
        assert!(
            result.module.has_error_node(),
            "an error without an error node"
        );
    }
}

/// The value of the `let` at statement `i`.
fn let_value(block: &Block, i: usize) -> &ExprKind {
    match &block.stmts[i].kind {
        StmtKind::Let { value, .. } => &value.kind,
        other => panic!("not a let: {other:?}"),
    }
}

#[test]
fn a_missing_right_operand_marks_only_the_operand() {
    let src = "fn f(a: Int) -> Int {\n    let x = a +\n    let y = 2\n    x\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    // The statements stay; the broken `let` keeps its shape.
    assert_eq!(shape(body(&result.module)), "LLE");
    assert_eq!(nodes(src, &result), vec!["+"]);
    let ExprKind::Binary { rhs, .. } = let_value(body(&result.module), 0) else {
        panic!("not a binary");
    };
    assert_eq!(rhs.kind, ExprKind::Error);
}

#[test]
fn a_missing_operand_before_a_closing_bracket_marks_only_the_operand() {
    let src = "fn f(a: Int) -> Int {\n    let x = (a + )\n    x\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(shape(body(&result.module)), "LE");
    assert_eq!(nodes(src, &result), vec!["+"]);
}

#[test]
fn a_half_typed_call_argument_marks_only_the_argument() {
    let src = "fn f(a: Int) -> Int {\n    let x = g(a, * 2)\n    x\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(shape(body(&result.module)), "LE");
    let ExprKind::Call { args, .. } = let_value(body(&result.module), 0) else {
        panic!("not a call");
    };
    assert_eq!(args.len(), 2);
}

#[test]
fn a_missing_closing_paren_marks_only_the_call() {
    let src = "fn f() -> Int {\n    let a = 1\n    let b = g(1,\n    let c = 2\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    // Every statement stays: the call is closed where the next line starts.
    assert_eq!(shape(body(&result.module)), "LLLE");
    assert_eq!(let_value(body(&result.module), 1), &ExprKind::Error);
    assert_eq!(nodes(src, &result), vec!["g(1,"]);
}

#[test]
fn a_missing_closing_bracket_at_the_end_of_a_body_keeps_the_rest_of_the_file() {
    let src = "fn f() -> Int {\n    let a = [1, 2\n}\n\nfn g() -> Int {\n    let b = (1 +\n}\n\nfn h() -> Int {\n    3\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.module.items.len(), 3);
    assert_eq!(result.errors.len(), 2);
}

#[test]
fn an_unclosed_bracket_does_not_swallow_the_rest_of_the_body() {
    let src = "fn f() -> Int {\n    let a = [1, 2\n    let b = 3\n    let c = 4\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(shape(body(&result.module)), "LLLE");
}

#[test]
fn the_statements_before_the_damage_parse_to_the_same_tree_as_unbroken() {
    let intact = "fn f(a: Int) -> Int {\n    let x = a + 1\n    let y = g(x, 2)\n    y\n}\n";
    let broken = "fn f(a: Int) -> Int {\n    let x = a + 1\n    let y = g(x, 2\n    y\n}\n";
    let whole = parse_module_result(intact);
    assert!(whole.errors.is_empty());
    let result = parse_module_result(broken);
    assert_sane(broken, &result);
    assert_eq!(body(&result.module).stmts[0], body(&whole.module).stmts[0]);
}

#[test]
fn one_break_gives_a_bounded_number_of_errors() {
    for src in [
        "fn f() -> Int {\n    let a = g(h(i(1,\n    a\n}\n",
        "fn f() -> Int {\n    let a = [[[1,\n    a\n}\n",
        "fn f() -> Int {\n    let a = 1 + * / -\n    a\n}\n",
        "fn f() -> Int {\n    let a = ((((\n    a\n}\n",
    ] {
        let result = parse_module_result(src);
        assert_sane(src, &result);
        assert!(!result.errors.is_empty());
        assert!(result.errors.len() <= 2, "{src:?}: {:?}", result.errors);
    }
}

#[test]
fn a_function_cut_or_stray_at_every_token_parses_without_panic_or_loop() {
    let valid = "\
fn f(a: Int, b: List<Int>) -> Int {
    let x = g(a + 1, [1, 2, 3])
    var total = (x * 2) - h(a)
    for item in b {
        if item > x {
            total = total + item
        }
    }
    let r = match total {
        0 => 1
        n => n * 2
    }
    r
}
";
    let ends: Vec<usize> = valid
        .char_indices()
        .filter(|(_, c)| matches!(c, ' ' | '\n' | '(' | ')' | '[' | ']' | ','))
        .map(|(i, _)| i)
        .collect();
    for &cut in &ends {
        let prefix = &valid[..cut];
        assert_sane(prefix, &parse_module_result(prefix));
        let without = format!("{}{}", &valid[..cut], &valid[(cut + 1).min(valid.len())..]);
        assert_sane(&without, &parse_module_result(&without));
        for stray in [" ) ", " + ", " [ ", " , "] {
            let mut text = valid[..cut].to_string();
            text.push_str(stray);
            text.push_str(&valid[cut..]);
            assert_sane(&text, &parse_module_result(&text));
        }
    }
}
