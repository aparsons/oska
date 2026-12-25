// SPDX-License-Identifier: Apache-2.0
//! Use-once values (ADR 0082, ticket #1360): the move rule (`E0448`), the
//! closure rule (`E0449`) and `ref` parameters (`E0453`).

mod common;

use common::{assert_ok, check};

const TOKEN: &str = r#"affine struct Token { id: Int }

impl Token {
    pub fn peek(self) -> Int { self.id }
    pub fn burn(own self) -> Int { self.id }
}

fn take(t: Token) -> Int { t.id }
fn look(ref t: Token) -> Int { t.id }

"#;

/// The codes `body` reports, inside a function that returns `Int`.
fn codes(body: &str) -> Vec<String> {
    let src = format!("{TOKEN}fn f(flag: Bool) -> Int {{\n{body}\n}}\n\nfn main() {{}}\n");
    check(&src)
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect()
}

#[test]
fn borrowing_and_one_move_are_fine() {
    assert_ok(&format!(
        "{TOKEN}fn f() -> Int {{\n    let a = Token(id: 1)\n    let n = look(a) + a.peek()\n    n + a.burn()\n}}\n\nfn main() {{}}\n"
    ));
}

#[test]
fn a_let_moves_the_value() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    let b = a\n    a.peek() + b.id"),
        ["E0448"]
    );
}

#[test]
fn an_argument_moves_the_value() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    take(a) + a.id"),
        ["E0448"]
    );
}

#[test]
fn an_own_self_method_moves_the_receiver() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    a.burn() + a.peek()"),
        ["E0448"]
    );
}

#[test]
fn a_move_in_one_branch_counts_after_it() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    if flag { take(a) } else { 0 }\n    a.peek()"),
        ["E0448"]
    );
}

#[test]
fn a_move_in_both_branches_of_separate_values_is_fine() {
    assert!(
        codes("    let a = Token(id: 1)\n    if flag { take(a) } else { a.burn() }").is_empty()
    );
}

#[test]
fn a_move_in_a_loop_body_is_a_move_on_the_next_round() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    for i in 0..3 { take(a) }\n    0"),
        ["E0450"]
    );
}

#[test]
fn writing_the_name_again_gives_it_a_value() {
    assert!(codes(
        "    var a = Token(id: 1)\n    let n = take(a)\n    a = Token(id: 2)\n    n + a.peek()"
    )
    .is_empty());
}

#[test]
fn a_closure_cannot_capture_the_value() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    let g = || a.peek()\n    g()"),
        ["E0449"]
    );
}

#[test]
fn a_ref_parameter_cannot_be_moved() {
    let src = format!("{TOKEN}fn g(ref t: Token) -> Int {{ take(t) }}\n\nfn main() {{}}\n");
    let found: Vec<String> = check(&src)
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect();
    assert_eq!(found, ["E0453"]);
}

#[test]
fn a_struct_that_holds_a_use_once_field_is_use_once() {
    let src = format!(
        "{TOKEN}struct Pair {{ t: Token }}\n\nfn h() -> Int {{\n    let p = Pair(t: Token(id: 1))\n    let q = p\n    q.t.id + p.t.id\n}}\n\nfn main() {{}}\n"
    );
    let found: Vec<String> = check(&src)
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect();
    assert_eq!(found, ["E0448"]);
}

#[test]
fn an_ordinary_value_can_be_used_twice() {
    assert_ok("fn f() -> Int {\n    let a = 1\n    let b = a\n    a + b\n}\n\nfn main() {}\n");
}

#[test]
fn a_list_literal_cannot_hold_a_use_once_value() {
    assert_eq!(
        codes("    let a = Token(id: 1)\n    let xs = [a]\n    0"),
        ["E0447"]
    );
}

const TICKET: &str = r#"linear struct Ticket { id: Int }

impl Ticket {
    pub fn redeem(own self) -> Int { self.id }
    pub fn peek(self) -> Int { self.id }
}

"#;

fn ticket_codes(body: &str) -> Vec<String> {
    let src = format!("{TICKET}fn f(flag: Bool) -> Int {{\n{body}\n}}\n\nfn main() {{}}\n");
    check(&src)
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect()
}

#[test]
fn a_linear_value_that_is_consumed_is_fine() {
    assert!(ticket_codes("    let t = Ticket(id: 1)\n    t.redeem()").is_empty());
}

#[test]
fn a_linear_value_that_is_never_used_is_refused() {
    assert_eq!(ticket_codes("    let t = Ticket(id: 1)\n    0"), ["E0451"]);
}

#[test]
fn a_borrow_does_not_consume_a_linear_value() {
    assert_eq!(
        ticket_codes("    let t = Ticket(id: 1)\n    t.peek()"),
        ["E0451"]
    );
}

#[test]
fn a_linear_value_consumed_on_one_branch_only_is_refused() {
    assert_eq!(
        ticket_codes("    let t = Ticket(id: 1)\n    if flag { t.redeem() } else { 0 }"),
        ["E0451"]
    );
}

#[test]
fn a_linear_value_consumed_on_both_branches_is_fine() {
    assert!(ticket_codes(
        "    let t = Ticket(id: 1)\n    if flag { t.redeem() } else { t.redeem() + 1 }"
    )
    .is_empty());
}

#[test]
fn an_early_return_must_consume_a_linear_value_too() {
    assert_eq!(
        ticket_codes("    let t = Ticket(id: 1)\n    if flag { return 0 }\n    t.redeem()"),
        ["E0451"]
    );
}

#[test]
fn an_affine_type_may_not_hold_a_linear_field() {
    let src = format!("{TICKET}affine struct Wallet {{ ticket: Ticket }}\n\nfn main() {{}}\n");
    let found: Vec<String> = check(&src)
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect();
    assert_eq!(found, ["E0452"]);
}

#[test]
fn a_value_lent_to_a_ref_parameter_cannot_be_moved_by_the_same_call() {
    let src = format!(
        "{TOKEN}fn both(ref a: Token, b: Token) -> Int {{ a.id + b.id }}\n\nfn g() -> Int {{\n    let t = Token(id: 1)\n    both(t, t)\n}}\n\nfn main() {{}}\n"
    );
    let found: Vec<String> = check(&src)
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect();
    assert!(found.contains(&"E0454".to_string()), "{found:?}");
}
