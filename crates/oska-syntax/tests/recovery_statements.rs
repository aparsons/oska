// SPDX-License-Identifier: Apache-2.0
//! Statement-level parser recovery (spec #1222, ticket #1232, ADR 0066):
//! inside a body, the parser resumes at the next statement line after an
//! error, so the statements above and below the broken one stay in the
//! tree, and the broken text is one error node of statement kind.
//!
//! Seam: the parser's public function, with golden broken functions and a
//! bounded cut-at-every-line sweep over valid functions.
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

const ONE_BROKEN: &str = "\
fn f(a: Int) -> Int {
    let x = a + 1
    let y = ;
    let z = x * 2
    z
}

fn after() -> Int {
    1
}
";

#[test]
fn a_body_with_one_broken_statement_keeps_every_other_statement() {
    let result = parse_module_result(ONE_BROKEN);
    assert_sane(ONE_BROKEN, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].code, "E0005");
    // The function stays an item, with the broken line as one error node.
    assert_eq!(result.module.items.len(), 2);
    assert_eq!(shape(body(&result.module)), "L?LE");
    let nodes: Vec<&str> = result
        .module
        .error_node_spans()
        .iter()
        .map(|s| &ONE_BROKEN[s.start..s.end])
        .collect();
    assert_eq!(nodes, vec!["let y = ;"]);
}

#[test]
fn the_statements_before_the_damage_parse_to_the_same_tree_as_unbroken() {
    let intact = "fn f(a: Int) -> Int {\n    let x = a + 1\n    let z = x * 2\n    z\n}\n";
    let whole = parse_module_result(intact);
    assert!(whole.errors.is_empty());
    let result = parse_module_result(ONE_BROKEN);
    assert_eq!(body(&result.module).stmts[0], body(&whole.module).stmts[0]);
}

#[test]
fn every_broken_statement_is_listed_and_the_others_stay() {
    let src = "fn f() -> Int {\n    let a = 1\n    let b = ;\n    let c = 2\n    let d = (\n    let e = 3\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 2);
    // `let d = (` keeps its statement; only its operand is an error node (#1233).
    assert_eq!(shape(body(&result.module)), "L?LLLE");
}

#[test]
fn a_broken_statement_inside_a_nested_block_breaks_only_that_statement() {
    let src = "fn f(c: Bool) -> Int {\n    let a = 1\n    if c {\n        let b = ;\n        a\n    }\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(shape(body(&result.module)), "LEE");
    let StmtKind::Expr(expr) = &body(&result.module).stmts[1].kind else {
        panic!("not an expression statement");
    };
    let ExprKind::If { then_block, .. } = &expr.kind else {
        panic!("not an if");
    };
    assert_eq!(shape(then_block), "?E");
}

#[test]
fn a_whole_broken_block_statement_is_one_error_node() {
    let src = "fn f() {\n    let a = 1\n    while a < {\n        a\n    }\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(shape(body(&result.module)), "L?E");
    let spans = result.module.error_node_spans();
    assert_eq!(
        &src[spans[0].start..spans[0].end],
        "while a < {\n        a\n    }"
    );
}

#[test]
fn an_unreadable_character_breaks_its_statement_only() {
    let src = "fn f() -> Int {\n    let a = 1\n    let b = 2 $ 3\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].code, "E0001");
    assert_eq!(shape(body(&result.module)), "L?E");
}

#[test]
fn a_statement_left_open_does_not_swallow_the_lines_below() {
    let src = "fn f() -> Int {\n    let a = 1\n    let b = g(1,\n    let c = 2\n    a\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert!(!result.errors.is_empty());
    let shape = shape(body(&result.module));
    assert!(shape.ends_with("LE"), "{shape}");
}

#[test]
fn a_missing_closing_brace_still_reports_and_terminates() {
    let src =
        "fn f() -> Int {\n    let a = 1\n    if a == 1 {\n        a\n\nfn g() -> Int {\n    2\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert!(!result.errors.is_empty());
}

#[test]
fn a_flood_of_broken_statements_is_capped() {
    let mut src = String::from("fn f() {\n");
    for _ in 0..5000 {
        src.push_str("    let = ;\n");
    }
    src.push_str("}\n");
    let result = parse_module_result(&src);
    assert_sane(&src, &result);
    assert_eq!(result.errors.len(), 100);
}

#[test]
fn a_function_cut_at_every_line_parses_without_panic_or_loop() {
    let valid = "\
fn f(a: Int, b: List<Int>) -> Int {
    let x = a + 1
    var total = 0
    for item in b {
        if item > x {
            total = total + item
        } else {
            total = total - 1
        }
    }
    while total > 100 {
        total = total / 2
    }
    let r = match total {
        0 => 1
        n => n * 2
    }
    return r
}

fn g() -> Int {
    f(1, [1, 2, 3])
}
";
    let lines: Vec<&str> = valid.split_inclusive('\n').collect();
    for cut in 0..=lines.len() {
        let prefix: String = lines[..cut].concat();
        let result = parse_module_result(&prefix);
        assert_sane(&prefix, &result);
        // The same file with the cut line dropped from the middle.
        let without: String = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != cut)
            .map(|(_, l)| *l)
            .collect();
        assert_sane(&without, &parse_module_result(&without));
        // And with a stray token inserted at the cut line.
        let mut stray = lines[..cut].concat();
        stray.push_str("    ) $ else\n");
        stray.push_str(&lines[cut..].concat());
        assert_sane(&stray, &parse_module_result(&stray));
    }
}

#[test]
fn a_failed_let_still_names_its_variable() {
    let result = parse_module_result(ONE_BROKEN);
    let StmtKind::Error { binds } = &body(&result.module).stmts[1].kind else {
        panic!("not an error node");
    };
    assert_eq!(binds.as_ref().map(|i| i.name.as_str()), Some("y"));
}
