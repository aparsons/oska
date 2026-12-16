// SPDX-License-Identifier: Apache-2.0
//! `scope` as a member name (#1355, ADR 0046): after a `.` and in a method
//! declaration the keyword `scope` is a name, while a bare `scope` still
//! opens a task scope and every other keyword stays refused as a name.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_syntax::{format_source, module_to_tree, parse_module};

/// The tree of `src` with the spans left in.
fn tree(src: &str) -> String {
    module_to_tree(&parse_module(src).expect("should parse"))
}

#[test]
fn scope_is_a_name_after_a_dot() {
    let tree = tree("fn f(st: Store) {\n    let h = st.scope(\"a/\")\n}\n");
    assert!(tree.contains("scope"), "{tree}");
    assert!(!tree.contains("Scope {"), "{tree}");
}

#[test]
fn scope_is_a_method_name_in_an_impl_and_a_trait() {
    parse_module("impl T {\n    pub fn scope(self, p: String) -> Int { 1 }\n}\n")
        .expect("impl method");
    parse_module("trait Q {\n    fn scope(self, p: String) -> Int\n}\n").expect("trait method");
}

#[test]
fn a_free_function_cannot_be_named_scope() {
    assert!(parse_module("fn scope() {}\n").is_err());
}

#[test]
fn every_other_keyword_stays_refused_as_a_name() {
    for word in ["let", "fn", "if", "match", "impl", "self", "for"] {
        assert!(
            parse_module(&format!("fn f(x: T) {{\n    x.{word}()\n}}\n")).is_err(),
            "`.{word}` should be refused"
        );
        assert!(
            parse_module(&format!("impl T {{\n    fn {word}(self) {{}}\n}}\n")).is_err(),
            "`fn {word}` should be refused"
        );
    }
}

#[test]
fn a_bare_scope_still_opens_a_task_scope() {
    // A program that also uses `scope` as a method name parses the block
    // form into the same tree as one that does not.
    let plain = tree("fn f() {\n    scope |s| {\n        s.spawn(|| 1)\n    }\n}\n");
    assert!(plain.contains("Scope"), "{plain}");
    let mixed = tree(
        "impl T {\n    fn scope(self) -> Int { 1 }\n}\n\
         fn f(t: T) {\n    let n = t.scope()\n    scope |s| {\n        s.spawn(|| 1)\n    }\n}\n",
    );
    assert_eq!(mixed.matches("Scope").count(), 1, "{mixed}");
}

#[test]
fn a_task_scope_after_a_dot_is_not_a_scope_block() {
    // `x.scope |s| { }` is a field then a bit-or, never a task scope.
    let tree = tree("fn f(x: Int, s: Int) {\n    let n = x.scope | s\n}\n");
    assert!(!tree.contains("Scope"), "{tree}");
}

#[test]
fn the_formatter_round_trips_scope_as_a_name() {
    let src = "impl T {\n    pub fn scope(self, p: String) -> Int {\n        1\n    }\n}\n\n\
               fn f(t: T) {\n    let n = t.scope(\"a/\")\n    scope |s| {\n        s.spawn(|| n)\n    }\n}\n";
    let once = format_source(src).expect("formats");
    assert_eq!(once, src);
    assert_eq!(format_source(&once).expect("formats again"), once);
}
