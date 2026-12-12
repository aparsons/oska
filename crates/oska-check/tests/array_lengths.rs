// SPDX-License-Identifier: Apache-2.0
//! Length parameters and length arithmetic (spec #1255, ticket #1292, ADR
//! 0071): `const N: Int`, a length that is a sum or product, a generic
//! checked once and solved at each call.

mod common;

use common::{assert_ok, check};

/// The diagnostics of `src` as `(code, message)`.
fn errors(src: &str) -> Vec<(String, String)> {
    check(src)
        .diagnostics
        .iter()
        .map(|d| (d.code.to_string(), d.message.clone()))
        .collect()
}

/// Assert that `src` reports exactly one error, `code`, whose message
/// contains each of `fragments`.
fn assert_error(src: &str, code: &str, fragments: &[&str]) {
    let found = errors(src);
    assert_eq!(found.len(), 1, "{src}: {found:?}");
    assert_eq!(found[0].0, code, "{src}: {found:?}");
    for fragment in fragments {
        assert!(found[0].1.contains(fragment), "{src}: {}", found[0].1);
    }
}

#[test]
fn a_generic_over_a_length_is_called_with_three_lengths() {
    assert_ok(
        r#"fn first<const N: Int>(a: Array<U8, N>) -> U8 {
    a.at(0)
}

fn main() {
    let a: Array<U8, 2> = [1, 2]
    let b: Array<U8, 3> = [1, 2, 3]
    let c: Array<U8, 4> = [1, 2, 3, 4]
    let x = first(a) + first(b) + first(c)
}
"#,
    );
}

#[test]
fn a_length_comes_back_out_of_a_call() {
    assert_ok(
        r#"fn same<const N: Int>(a: Array<U8, N>) -> Array<U8, N> {
    a
}

fn main() {
    let a: Array<U8, 3> = [1, 2, 3]
    let b: Array<U8, 3> = same(a)
}
"#,
    );
}

#[test]
fn a_body_checks_once_against_its_length_parameter() {
    // `Array<U8, N>` is not `Array<U8, 3>` whatever `N` is at a call.
    assert_error(
        r#"fn bad<const N: Int>(a: Array<U8, N>) -> Array<U8, 3> {
    a
}

fn main() {
}
"#,
        "E0238",
        &["`Array<U8, N>`", "`Array<U8, 3>`", "N", "3"],
    );
}

#[test]
fn mismatched_lengths_in_one_call_name_both() {
    assert_error(
        r#"fn join<const N: Int>(a: Array<U8, N>, b: Array<U8, N>) -> U8 {
    a.at(0) + b.at(0)
}

fn main() {
    let a: Array<U8, 2> = [1, 2]
    let b: Array<U8, 3> = [1, 2, 3]
    let x = join(a, b)
}
"#,
        "E0238",
        &["2", "3", "length is part of the type"],
    );
}

#[test]
fn a_sum_and_a_product_are_solved_from_the_argument() {
    assert_ok(
        r#"fn half<const N: Int>(a: Array<U8, 2 * N>) -> Array<U8, 2 * N> {
    a
}

fn main() {
    let a: Array<U8, 4> = [1, 2, 3, 4]
    let b: Array<U8, 4> = half(a)
}
"#,
    );
}

#[test]
fn equal_lengths_are_equal_in_normal_form() {
    // `2 * K + 2 * K` is `4 * K`, whatever order the terms are written in.
    assert_ok(
        r#"fn f<const K: Int>(a: Array<U8, 2 * K + 2 * K>) -> Array<U8, 4 * K> {
    a
}

fn g<const K: Int>(a: Array<U8, 1 + K>) -> Array<U8, K + 1> {
    a
}

fn h<const K: Int>(a: Array<U8, (K + 1) * 2>) -> Array<U8, 2 * K + 2> {
    a
}

fn main() {
}
"#,
    );
}

#[test]
fn lengths_that_differ_in_normal_form_are_different() {
    assert_error(
        r#"fn f<const K: Int>(a: Array<U8, K + K>) -> Array<U8, K * K> {
    a
}

fn main() {
}
"#,
        "E0238",
        &["2 * K", "K * K"],
    );
}

#[test]
fn a_constant_arithmetic_length_is_folded() {
    assert_ok(
        r#"fn main() {
    let a: Array<U8, 2 + 2> = [1, 2, 3, 4]
    let b: Array<U8, 4> = a
    let c: Array<U8, 2 * 3> = [1, 2, 3, 4, 5, 6]
}
"#,
    );
}

#[test]
fn a_generic_type_with_a_length_parameter() {
    assert_ok(
        r#"struct Key<const N: Int> {
    bytes: Array<U8, N>,
}

fn size<const N: Int>(key: Key<N>) -> Int {
    key.bytes.len()
}

fn main() {
    let a: Array<U8, 2> = [1, 2]
    let b: Array<U8, 3> = [1, 2, 3]
    let x = size(Key(bytes: a))
    let y = size(Key(bytes: b))
}
"#,
    );
}

#[test]
fn a_generic_type_names_its_length_where_it_is_written() {
    assert_error(
        r#"struct Key<const N: Int> {
    bytes: Array<U8, N>,
}

fn main() {
    let a: Array<U8, 2> = [1, 2]
    let k: Key<3> = Key(bytes: a)
}
"#,
        "E0238",
        &["2", "3"],
    );
}

#[test]
fn an_impl_over_a_length_parameter() {
    assert_ok(
        r#"struct Key<const N: Int> {
    bytes: Array<U8, N>,
}

impl<const N: Int> Key<N> {
    fn first(self) -> U8 {
        self.bytes.at(0)
    }
}

fn main() {
    let a: Array<U8, 2> = [1, 2]
    let k = Key(bytes: a)
    let x = k.first()
}
"#,
    );
}

#[test]
fn a_length_outside_constants_parameters_sum_and_product_is_refused() {
    for op in ["-", "/", "%"] {
        let src =
            format!("fn f<const N: Int>(a: Array<U8, N {op} 1>) {{\n}}\n\nfn main() {{\n}}\n");
        assert_error(&src, "E0446", &[op, "length"]);
    }
}

#[test]
fn a_name_that_is_not_a_length_in_a_length_is_refused() {
    assert_error(
        "fn f<const N: Int>(a: Array<U8, N + String>) {\n}\n\nfn main() {\n}\n",
        "E0446",
        &["neither", "length parameter"],
    );
}

#[test]
fn a_type_parameter_is_not_a_length() {
    assert_error(
        "fn f<N>(a: Array<U8, N>) {\n}\n\nfn main() {\n}\n",
        "E0443",
        &["const N: Int"],
    );
}

#[test]
fn a_length_parameter_is_not_a_type() {
    assert_error(
        "fn f<const N: Int>(a: N) {\n}\n\nfn main() {\n}\n",
        "E0443",
        &["length parameter"],
    );
}

#[test]
fn a_length_parameter_has_no_bounds_and_is_an_int() {
    // The parser refuses any other kind.
    let report = check("fn f<const N: String>(a: Array<U8, N>) {\n}\n\nfn main() {\n}\n");
    let found: Vec<(String, String)> = report
        .diagnostics
        .iter()
        .map(|d| (d.code.to_string(), d.message.clone()))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "E0100", "{found:?}");
    assert!(found[0].1.contains("const N: Int"), "{found:?}");
}

#[test]
fn a_length_with_nothing_to_solve_it_from_is_not_inferred() {
    assert_error(
        r#"fn make<const N: Int>() -> Array<U8, N> {
    make()
}

fn main() {
    let x = make()
}
"#,
        "E0233",
        &[],
    );
}

#[test]
fn a_length_is_solved_from_an_annotation() {
    assert_ok(
        r#"fn zeros<const N: Int>() -> Array<U8, N> {
    zeros()
}

fn main() {
    let x: Array<U8, 5> = zeros()
}
"#,
    );
}
