// SPDX-License-Identifier: Apache-2.0
//! Associated lengths (ADR 0071, "Amendment: associated lengths"): a trait
//! declares `const EK: Int`, an impl gives it, and `A.EK` is a length.

mod common;

use common::{assert_ok, check};

const KEMS: &str = r#"trait Kem {
    const EK: Int
    fn make(self) -> Array<U8, Self.EK>
}

struct One { x: Int }
struct Two { x: Int }
struct Pair<A, B> { a: A, b: B }

impl Kem for One {
    const EK = 2
    fn make(self) -> Array<U8, 2> {
        [1, 2]
    }
}

impl Kem for Two {
    const EK = 3
    fn make(self) -> Array<U8, 3> {
        [1, 2, 3]
    }
}

impl<A: Kem, B: Kem> Kem for Pair<A, B> {
    const EK = A.EK + B.EK
    fn make(self) -> Array<U8, A.EK + B.EK> {
        todo()
    }
}

fn first<A: Kem>(a: A) -> Array<U8, A.EK> {
    a.make()
}
"#;

fn errors(src: &str) -> Vec<(String, String)> {
    check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code != "E0298")
        .map(|d| (d.code.to_string(), d.message.clone()))
        .collect()
}

fn assert_error(src: &str, code: &str, fragment: &str) {
    let found = errors(src);
    assert_eq!(found.len(), 1, "{src}: {found:?}");
    assert_eq!(found[0].0, code, "{src}: {found:?}");
    assert!(found[0].1.contains(fragment), "{src}: {}", found[0].1);
}

#[test]
fn a_length_read_through_a_bound_parameter_has_the_impls_value() {
    let src = format!(
        "{KEMS}\nfn main() {{\n    let x: Array<U8, 2> = first(One(x: 1))\n    \
         let p = Pair(a: One(x: 1), b: Two(x: 1))\n    let y: Array<U8, 5> = p.make()\n}}\n"
    );
    assert_eq!(errors(&src), vec![]);
}

#[test]
fn a_hybrid_length_is_the_sum_of_its_parts() {
    let src = format!(
        "{KEMS}\nfn main() {{\n    let p = Pair(a: One(x: 1), b: Two(x: 1))\n    \
         let y: Array<U8, 6> = p.make()\n}}\n"
    );
    assert_error(&src, "E0238", "5");
}

#[test]
fn a_hybrid_nests() {
    let src = format!(
        "{KEMS}\nfn main() {{\n    let p = Pair(a: Pair(a: One(x: 1), b: One(x: 1)), b: Two(x: 1))\n    \
         let y: Array<U8, 7> = p.make()\n}}\n"
    );
    assert_eq!(errors(&src), vec![]);
}

#[test]
fn a_length_of_an_unbound_parameter_is_refused() {
    assert_error(
        "trait Kem {\n    const EK: Int\n}\nfn f<A>(a: A) -> Array<U8, A.EK> {\n    todo()\n}\n",
        "E0455",
        "names no length",
    );
}

#[test]
fn a_length_the_trait_does_not_declare_is_refused() {
    assert_error(
        "trait Kem {\n    const EK: Int\n}\nfn f<A: Kem>(a: A) -> Array<U8, A.CT> {\n    todo()\n}\n",
        "E0455",
        "`A.CT`",
    );
}

#[test]
fn a_concrete_type_has_no_readable_length() {
    assert_error(
        &format!("{KEMS}\nfn f() -> Array<U8, One.EK> {{\n    todo()\n}}\n"),
        "E0455",
        "concrete type",
    );
}

#[test]
fn an_impl_must_give_each_declared_length() {
    assert_error(
        "trait Kem {\n    const EK: Int\n}\nstruct One { x: Int }\nimpl Kem for One {\n}\n",
        "E0456",
        "`EK`",
    );
}

#[test]
fn an_impl_may_not_give_another_length() {
    assert_error(
        "trait Kem {\n    const EK: Int\n}\nstruct One { x: Int }\nimpl Kem for One {\n    \
         const EK = 1\n    const CT = 2\n}\n",
        "E0456",
        "`CT`",
    );
}

#[test]
fn an_impl_value_is_a_sum_or_product_only() {
    assert_error(
        "trait Kem {\n    const EK: Int\n}\nstruct One { x: Int }\nimpl Kem for One {\n    \
         const EK = 5 - 1\n}\n",
        "E0457",
        "`-`",
    );
}

#[test]
fn an_impl_value_may_not_name_a_type() {
    assert_error(
        "trait Kem {\n    const EK: Int\n}\nstruct One { x: Int }\nimpl Kem for One {\n    \
         const EK = String\n}\n",
        "E0457",
        "integer",
    );
}

#[test]
fn a_trait_without_lengths_is_unchanged() {
    assert_ok("trait Shape {\n    fn area(self) -> Int\n}\n");
}

#[test]
fn a_length_may_be_written_in_a_let_annotation_in_a_body() {
    let src = "trait Kem {\n    const EK: Int\n}\n\
               fn f<A: Kem>(bytes: Bytes) {\n    \
               let made: Result<Array<U8, A.EK>, ArrayLengthError> = Array.from_bytes(bytes)\n}\n";
    assert_eq!(errors(src), vec![]);
}
