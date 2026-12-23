// SPDX-License-Identifier: Apache-2.0
//! `parse_module` tests for the use-once syntax of ADR 0082: the `affine`
//! and `linear` markers, `own self` receivers and `ref` parameters.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::export;
use oska_syntax::ast::{ItemKind, UseOnce};
use oska_syntax::parse_module;

fn items(src: &str) -> Vec<oska_syntax::ast::Item> {
    parse_module(src).expect("the sample should parse").items
}

#[test]
fn a_marker_before_struct_and_enum_is_kept() {
    let found = items("affine struct A { x: Int }\nlinear enum B { P, Q }\nstruct C { y: Int }\n");
    let markers: Vec<_> = found
        .iter()
        .map(|item| match &item.kind {
            ItemKind::Struct(decl) => decl.use_once,
            ItemKind::Enum(decl) => decl.use_once,
            _ => panic!("expected a struct or an enum"),
        })
        .collect();
    assert_eq!(
        markers,
        vec![Some(UseOnce::Affine), Some(UseOnce::Linear), None]
    );
}

#[test]
fn own_self_and_ref_parameters_are_kept() {
    let found = items(
        "affine struct A { x: Int }\nimpl A {\n    fn a(own self) -> Int { 1 }\n    fn b(self, ref k: A) -> Int { 2 }\n}\n",
    );
    let ItemKind::Impl(decl) = &found[1].kind else {
        panic!("expected an impl");
    };
    let ItemKind::Fn(a) = &decl.methods[0].kind else {
        panic!("expected a method");
    };
    assert!(a.receiver.as_ref().is_some_and(|r| r.consuming));
    let ItemKind::Fn(b) = &decl.methods[1].kind else {
        panic!("expected a method");
    };
    assert!(b.params[0].by_ref);
}

#[test]
fn ref_and_own_stay_ordinary_names() {
    let found = items("fn f(ref: Int, own: Int) -> Int { ref + own }\n");
    let ItemKind::Fn(decl) = &found[0].kind else {
        panic!("expected a function");
    };
    assert!(decl.params.iter().all(|p| !p.by_ref));
    assert_eq!(decl.params[0].name.name, "ref");
}

#[test]
fn the_json_export_shows_the_marker_only_when_present() {
    let marked = export("affine struct A { x: Int }\n");
    assert!(marked.contains("\"useOnce\":\"affine\""), "{marked}");
    let plain = export("struct A { x: Int }\n");
    assert!(!plain.contains("useOnce"), "{plain}");
}
