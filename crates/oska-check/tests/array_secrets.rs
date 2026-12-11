// SPDX-License-Identifier: Apache-2.0
//! Nested arrays, arrays of secrets and arrays of untrusted items (spec
//! #1255, ticket #1293, ADR 0071, ADR 0006): `Array<Array<U8, 256>, 4>`
//! checks, an `Array<Secret<U8>, N>` keeps the secret rules (`E0353` to
//! `E0356`), the index of an array is never secret, and an array keeps the
//! trust flag of its items through every conversion.

mod common;

use common::{assert_errors, assert_ok, check};

/// Assert that `src` reports exactly one diagnostic, `code` at `spanned`,
/// whose message contains `fragment`.
fn assert_refused(src: &str, code: &str, spanned: &str, fragment: &str) {
    assert_errors(src, &[(code, spanned)]);
    let message = &check(src).diagnostics[0].message;
    assert!(
        message.contains(fragment),
        "the message of {code} should contain {fragment:?}: {message}"
    );
}

/// `fn greet(name: String)`, a trusted slot, then `body`.
fn with_greet(body: &str) -> String {
    format!("fn greet(name: String) -> String {{\n    name\n}}\n{body}")
}

/// `fn keep(b: Bytes)`, a trusted slot, then `body`.
fn with_keep(body: &str) -> String {
    format!("fn keep(b: Bytes) {{\n}}\n{body}")
}

// ---- Nested arrays ----------------------------------------------------------

#[test]
fn a_nested_array_checks_and_reads_through_both_levels() {
    assert_ok(
        r#"fn main() {
    var m: Array<Array<U8, 2>, 3> = [[1, 2], [3, 4], [5, 6]]
    let row: Array<U8, 2> = m.at(1)
    let x: U8 = m.at(2).at(1)
    m.set(0, [9, 9])
    let n: Int = m.len() + row.len()
}
"#,
    );
}

#[test]
fn a_nested_array_of_the_wrong_inner_length_names_both_lengths() {
    assert_refused(
        r#"fn main() {
    let m: Array<Array<U8, 2>, 2> = [[1, 2], [3, 4, 5]]
}
"#,
        "E0238",
        "[3, 4, 5]",
        "3",
    );
}

#[test]
fn a_nested_array_of_the_wrong_outer_length_is_refused() {
    assert_refused(
        r#"fn f(m: Array<Array<U8, 2>, 3>) {
}

fn main() {
    let m: Array<Array<U8, 2>, 2> = [[1, 2], [3, 4]]
    f(m)
}
"#,
        "E0238",
        "m",
        "3",
    );
}

#[test]
fn a_nested_array_is_generic_over_both_lengths() {
    assert_ok(
        r#"fn corner<const R: Int, const C: Int>(m: Array<Array<U8, C>, R>) -> U8 {
    m.at(0).at(0)
}

fn main() {
    let m: Array<Array<U8, 2>, 3> = [[1, 2], [3, 4], [5, 6]]
    let x: U8 = corner(m)
}
"#,
    );
}

#[test]
fn a_constant_index_out_of_range_is_refused_at_each_level() {
    assert_errors(
        r#"fn main() {
    let m: Array<Array<U8, 2>, 3> = [[1, 2], [3, 4], [5, 6]]
    let x: U8 = m.at(0).at(2)
}
"#,
        &[("E0239", "2")],
    );
    assert_errors(
        r#"fn main() {
    let m: Array<Array<U8, 2>, 3> = [[1, 2], [3, 4], [5, 6]]
    let r: Array<U8, 2> = m.at(3)
}
"#,
        &[("E0239", "3")],
    );
}

// ---- Arrays of secrets ------------------------------------------------------

#[test]
fn an_array_of_secrets_works_with_the_secret_operations() {
    assert_ok(
        r#"fn main() {
    let a: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(2)]
    let b: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(3)]
    let same: Secret<Bool> = a.at(0).ct_eq(b.at(0))
    let pick: Secret<U8> = same.ct_select(a.at(1), b.at(1))
    let mixed: Secret<U8> = pick ^ a.at(0)
    let ok: Secret<Bool> = same.and(a.at(1).ct_eq(b.at(1))).not()
}
"#,
    );
}

#[test]
fn an_array_of_secrets_is_written_through_set_and_read_by_get() {
    assert_ok(
        r#"fn main() {
    var a: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(2)]
    a.set(1, a.at(0) + a.at(1))
    let first: Option<Secret<U8>> = a.get(0)
}
"#,
    );
}

#[test]
fn an_array_of_secrets_can_be_generic_over_its_length() {
    assert_ok(
        r#"fn all_equal<const N: Int>(a: Array<Secret<U8>, N>, b: Array<Secret<U8>, N>) -> Secret<Bool> {
    var acc: Secret<Bool> = Secret.new(true)
    acc = acc.and(a.at(0).ct_eq(b.at(0)))
    acc
}

fn main() {
    let a: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(2)]
    let r: Secret<Bool> = all_equal(a, a)
}
"#,
    );
}

#[test]
fn attack_a_secret_index_into_an_array_is_refused() {
    // Reading `a.at(k)` with a secret `k` is a memory address that depends
    // on a secret. Without the check this would be a plain type error (or
    // none), not `E0354`.
    assert_refused(
        r#"fn leak(a: Array<U8, 4>, k: Secret<U8>) -> U8 {
    a.at(k.to_u64())
}
"#,
        "E0354",
        "k.to_u64()",
        "secret",
    );
}

#[test]
fn attack_a_secret_index_into_an_array_of_secrets_is_refused() {
    assert_refused(
        r#"fn leak(a: Array<Secret<U8>, 4>, k: Secret<U64>) -> Secret<U8> {
    a.at(k)
}
"#,
        "E0354",
        "k",
        "secret",
    );
}

#[test]
fn attack_a_secret_index_in_set_and_get_is_refused() {
    assert_errors(
        r#"fn leak(k: Secret<U64>) {
    var a: Array<U8, 4> = [1, 2, 3, 4]
    a.set(k, 0)
}
"#,
        &[("E0354", "k")],
    );
    assert_errors(
        r#"fn leak(a: Array<U8, 4>, k: Secret<U64>) -> Option<U8> {
    a.get(k)
}
"#,
        &[("E0354", "k")],
    );
}

#[test]
fn attack_a_secret_item_cannot_decide_a_branch() {
    assert_errors(
        r#"fn leak(a: Array<Secret<Bool>, 2>) -> Int {
    if a.at(0) { 1 } else { 0 }
}
"#,
        &[("E0353", "a.at(0)")],
    );
}

#[test]
fn attack_secret_items_cannot_be_ordered_or_divided() {
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>) {
    let lt = a.at(0) < a.at(1)
}
"#,
        &[("E0356", "a.at(0) < a.at(1)")],
    );
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>) {
    let q = a.at(0) / a.at(1)
}
"#,
        &[("E0355", "a.at(0) / a.at(1)")],
    );
}

#[test]
fn attack_a_secret_item_is_not_a_map_key() {
    // Only the first refusal is pinned: the code is the Secret key rule.
    let src = r#"fn leak(a: Array<Secret<U8>, 2>) {
    var m: Map<Secret<U8>, Int> = Map.new()
    m.put(a.at(0), 1)
}
"#;
    let report = check(src);
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0351"),
        "a secret map key must be refused with E0351: {:?}",
        report.diagnostics
    );
}

#[test]
fn attack_a_secret_u64_index_on_a_plain_array_is_refused() {
    assert_refused(
        r#"fn leak(a: Array<U8, 4>, k: Secret<U64>) -> U8 {
    a.at(k)
}
"#,
        "E0354",
        "k",
        "secret",
    );
}

// ---- Whole arrays of secrets never leave ------------------------------------

#[test]
fn attack_a_whole_array_of_secrets_is_not_compared_with_equals() {
    // An array is `Eq` only when its items are; a secret is never `Eq`.
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>, b: Array<Secret<U8>, 2>) -> Bool {
    a == b
}
"#,
        &[("E0265", "a == b")],
    );
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>, b: Array<Secret<U8>, 2>) -> Bool {
    a != b
}
"#,
        &[("E0265", "a != b")],
    );
}

#[test]
fn attack_a_whole_array_of_secrets_is_not_interpolated() {
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>) -> String {
    "key: {a}"
}
"#,
        &[("E0350", "{a}")],
    );
}

#[test]
fn attack_a_whole_array_of_secrets_is_not_printed_or_displayed() {
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>, out: Stdout) {
    let _ = out.println(a)
}
"#,
        &[("E0220", "a")],
    );
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>) -> String {
    a.to_string()
}
"#,
        &[("E0228", "to_string")],
    );
}

#[test]
fn attack_a_whole_array_of_secrets_does_not_become_bytes() {
    assert_errors(
        r#"fn leak(a: Array<Secret<U8>, 2>) -> Bytes {
    a.to_bytes()
}
"#,
        &[("E0228", "to_bytes")],
    );
}

#[test]
fn attack_secret_items_are_not_made_from_public_bytes_or_a_list() {
    // A public source must not be accepted as a source of secret items.
    assert_errors(
        r#"fn leak(b: Bytes) {
    let r: Result<Array<Secret<U8>, 2>, ArrayLengthError> = Array.from_bytes(b)
}
"#,
        &[("E0238", "Array.from_bytes(b)")],
    );
    assert_errors(
        r#"fn leak(xs: List<U8>) {
    let r: Result<Array<Secret<U8>, 2>, ArrayLengthError> = Array.from_list(xs)
}
"#,
        &[("E0220", "xs")],
    );
}

#[test]
fn a_list_of_secrets_makes_an_array_of_secrets() {
    assert_ok(
        r#"fn f(xs: List<Secret<U8>>) {
    let r: Result<Array<Secret<U8>, 2>, ArrayLengthError> = Array.from_list(xs)
}
"#,
    );
}

// ---- Trust flags ------------------------------------------------------------

#[test]
fn an_array_keeps_the_trust_flag_of_its_items() {
    let src = with_greet("fn f(a: Array<Untrusted<String>, 2>) -> String {\n    greet(a.at(0))\n}");
    assert_errors(&src, &[("E0300", "a.at(0)")]);
    let src = with_greet(
        "fn f(a: Array<Untrusted<String>, 2>) -> String {\n    greet(a.get(0).unwrap_or(\"\"))\n}",
    );
    assert_errors(&src, &[("E0300", "a.get(0).unwrap_or(\"\")")]);
}

#[test]
fn attack_untrusted_items_reach_a_sink_as_a_list_does() {
    // The same program over a `List` is refused; the array must be too.
    let list = with_greet("fn f(a: List<Untrusted<String>>) -> String {\n    greet(a.at(0))\n}");
    assert_errors(&list, &[("E0300", "a.at(0)")]);
    let array =
        with_greet("fn f(a: Array<Untrusted<String>, 2>) -> String {\n    greet(a.at(0))\n}");
    assert_errors(&array, &[("E0300", "a.at(0)")]);
}

#[test]
fn a_trusted_array_flows_into_an_untrusted_slot() {
    assert_ok(
        r#"fn take(a: Array<Untrusted<String>, 2>) -> Int {
    a.len()
}

fn main() {
    let a: Array<String, 2> = ["x", "y"]
    let n = take(a)
}
"#,
    );
}

#[test]
fn an_untrusted_array_never_flows_into_a_trusted_slot() {
    assert_errors(
        r#"fn take(a: Array<String, 2>) -> Int {
    a.len()
}

fn f(a: Array<Untrusted<String>, 2>) -> Int {
    take(a)
}
"#,
        &[("E0300", "a")],
    );
}

#[test]
fn attack_a_nested_array_keeps_the_flag_of_its_inner_items() {
    let src = with_greet(
        "fn f(m: Array<Array<Untrusted<String>, 2>, 2>) -> String {\n    greet(m.at(0).at(1))\n}",
    );
    assert_errors(&src, &[("E0300", "m.at(0).at(1)")]);
}

#[test]
fn attack_array_from_list_keeps_the_trust_flag_of_the_items() {
    let src = with_greet(
        r#"fn f(xs: List<Untrusted<String>>) -> String {
    let r: Result<Array<Untrusted<String>, 2>, ArrayLengthError> = Array.from_list(xs)
    match r {
        Ok(a) => greet(a.at(0))
        Err(_) => "bad"
    }
}"#,
    );
    assert_errors(&src, &[("E0300", "a.at(0)")]);
}

#[test]
fn attack_array_from_list_cannot_launder_untrusted_items_into_trusted_ones() {
    // Asking for a trusted array from an untrusted list must not check.
    let src = with_greet(
        r#"fn f(xs: List<Untrusted<String>>) -> String {
    let r: Result<Array<String, 2>, ArrayLengthError> = Array.from_list(xs)
    match r {
        Ok(a) => greet(a.at(0))
        Err(_) => "bad"
    }
}"#,
    );
    assert_errors(&src, &[("E0300", "xs")]);
}

#[test]
fn attack_array_from_bytes_keeps_the_trust_of_untrusted_bytes() {
    // `Array<U8, N>` is a trusted type, so untrusted bytes are refused at
    // the call instead of being laundered into a trusted array.
    let src = with_keep(
        r#"fn f(b: Untrusted<Bytes>) {
    let r: Result<Array<U8, 2>, ArrayLengthError> = Array.from_bytes(b)
    match r {
        Ok(a) => keep(a.to_bytes())
        Err(_) => {}
    }
}"#,
    );
    assert_errors(&src, &[("E0300", "b")]);
}

#[test]
fn a_trusted_array_converts_to_trusted_bytes() {
    assert_ok(&with_keep(
        r#"fn f(b: Bytes) {
    let r: Result<Array<U8, 2>, ArrayLengthError> = Array.from_bytes(b)
    match r {
        Ok(a) => keep(a.to_bytes())
        Err(_) => {}
    }
}"#,
    ));
}

#[test]
fn attack_an_untrusted_item_cannot_be_set_into_a_trusted_array() {
    assert_errors(
        r#"fn f(u: Untrusted<String>) {
    var a: Array<String, 2> = ["a", "b"]
    a.set(0, u)
}
"#,
        &[("E0300", "u")],
    );
}

#[test]
fn an_untrusted_item_can_be_set_into_an_untrusted_array() {
    assert_ok(
        r#"fn f(u: Untrusted<String>) {
    var a: Array<Untrusted<String>, 2> = [u, u]
    a.set(0, u)
}
"#,
    );
}

#[test]
fn attack_an_array_has_no_list_view_that_could_drop_the_trust_flag() {
    // No `to_list`, and `for` takes a `List` or a range only, so untrusted
    // items cannot reach a trusted sink by iteration.
    let src = with_greet(
        "fn f(a: Array<Untrusted<String>, 2>) -> String {\n    greet(a.to_list().at(0))\n}",
    );
    assert_errors(&src, &[("E0228", "to_list")]);
    let src = with_greet(
        "fn f(a: Array<Untrusted<String>, 2>) -> String {\n    for x in a {\n        return greet(x)\n    }\n    \"\"\n}",
    );
    assert_errors(&src, &[("E0235", "a")]);
}
