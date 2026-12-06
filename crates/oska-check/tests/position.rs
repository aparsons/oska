// SPDX-License-Identifier: Apache-2.0
//! The position index (spec #275, ticket #1217): for a byte offset, the
//! name there, its type, where it is defined, and every reference to it,
//! on a clean program and on one with an error elsewhere.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::check_modules;
use oska_check::position::{Entry, Kind, Place, PositionIndex, Role};
use oska_check::CheckReport;

const MAIN: &str = "src/main.osk";

/// The index of one module, and its source.
fn index_of(src: &str) -> PositionIndex {
    let report = report(&[("main", src)]);
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    report.index.expect("an index")
}

fn report(modules: &[(&str, &str)]) -> CheckReport {
    check_modules(modules)
}

/// The offset of the `nth` (from 0) occurrence of `needle` in `src`.
fn offset(src: &str, needle: &str, nth: usize) -> usize {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    src.match_indices(needle)
        .filter(|(at, _)| {
            !word(src[..*at].chars().next_back()) && !word(src[at + needle.len()..].chars().next())
        })
        .nth(nth)
        .expect("the needle occurs")
        .0
}

/// The entry at the `nth` occurrence of `needle`.
fn at<'a>(index: &'a PositionIndex, src: &str, needle: &str, nth: usize) -> &'a Entry {
    index
        .at(MAIN, offset(src, needle, nth))
        .expect("a name at the occurrence")
}

fn place_text<'a>(index: &PositionIndex, src: &'a str, place: Place) -> &'a str {
    assert_eq!(index.path(place.file), Some(MAIN));
    &src[place.span.start..place.span.end]
}

#[test]
fn a_local_resolves_to_its_binding_with_its_type() {
    let src = "fn main() {}\n\nfn f() -> Int {\n    let total = 1 + 2\n    total + total\n}\n";
    let index = index_of(src);
    let first = at(&index, src, "total", 0);
    assert_eq!(first.kind, Kind::Local);
    assert_eq!(first.role, Role::Definition);
    assert_eq!(first.ty.as_deref(), Some("Int"));
    let used = at(&index, src, "total", 1);
    assert_eq!(used.role, Role::Reference);
    assert_eq!(used.ty.as_deref(), Some("Int"));
    let def = index.definition(used).expect("a definition");
    assert_eq!(def.span, first.span);
    assert_eq!(place_text(&index, src, def), "total");
    // Both uses are references to the binding, in source order.
    let refs = index.references(def);
    assert_eq!(refs.len(), 2);
    assert!(refs[0].span.start < refs[1].span.start);
    assert_eq!(refs[0].span.start, offset(src, "total", 1));
}

#[test]
fn shadowing_keeps_each_use_with_its_own_binding() {
    let src = "fn main() {}\n\nfn f() -> Int {\n    let x = 1\n    let x = x + 1\n    x\n}\n";
    let index = index_of(src);
    let first_def = at(&index, src, "x", 0).definition.expect("def");
    let second_def = at(&index, src, "x", 1).definition.expect("def");
    assert_ne!(first_def, second_def);
    // `x` in `x + 1` is the first binding; the last `x` is the second.
    assert_eq!(at(&index, src, "x", 2).definition, Some(first_def));
    assert_eq!(at(&index, src, "x", 3).definition, Some(second_def));
    assert_eq!(index.references(first_def).len(), 1);
    assert_eq!(index.references(second_def).len(), 1);
}

#[test]
fn a_local_that_shadows_a_function_is_not_a_call_of_it() {
    let src = "fn main() {}\n\nfn one() -> Int {\n    1\n}\n\nfn f() -> Int {\n    let one = 2\n    one\n}\n\nfn g() -> Int {\n    one()\n}\n";
    let index = index_of(src);
    let function = at(&index, src, "one", 0).definition.expect("def");
    let refs = index.references(function);
    assert_eq!(refs.len(), 1, "only g's call: {refs:?}");
    assert_eq!(refs[0].kind, Kind::Function);
    assert_eq!(refs[0].span.start, offset(src, "one", 3));
    let local = at(&index, src, "one", 2);
    assert_eq!(local.kind, Kind::Local);
}

#[test]
fn parameters_closure_params_and_loop_bindings_resolve() {
    let src = "fn main() {}\n\nfn f(n: Int) -> Int {\n    var total = 0\n    for i in 0..n {\n        total = total + i\n    }\n    let add = |a: Int| a + n\n    add(total)\n}\n";
    let index = index_of(src);
    let param = at(&index, src, "n", 0);
    assert_eq!(param.kind, Kind::Param);
    assert_eq!(param.ty.as_deref(), Some("Int"));
    let def = param.definition.expect("def");
    // `0..n` and `a + n`.
    assert_eq!(index.references(def).len(), 2);
    let loop_var = at(&index, src, "i", 0);
    assert_eq!(loop_var.role, Role::Definition);
    let def_i = loop_var.definition.expect("def");
    assert_eq!(index.references(def_i).len(), 1);
    let closure = at(&index, src, "a: Int", 0);
    assert_eq!(closure.kind, Kind::Local);
}

#[test]
fn fields_variants_and_methods_resolve_to_their_declarations() {
    let src = "fn main() {}\n\nstruct Point {\n    pub x: Int,\n    pub y: Int,\n}\n\nenum Shape {\n    Dot(Point),\n    Empty,\n}\n\nimpl Point {\n    fn sum(self) -> Int {\n        self.x + self.y\n    }\n}\n\nfn f(p: Point) -> Int {\n    let s = Shape.Empty\n    p.x + p.sum()\n}\n";
    let index = index_of(src);
    let field_def = at(&index, src, "x", 0).definition.expect("field def");
    assert_eq!(place_text(&index, src, field_def), "x");
    // `self.x` and `p.x`.
    let refs = index.references(field_def);
    assert_eq!(refs.len(), 2, "{refs:?}");
    assert!(refs.iter().all(|r| r.kind == Kind::Field));
    let variant = index
        .at(MAIN, offset(src, "Empty", 1))
        .expect("the variant use");
    assert_eq!(variant.kind, Kind::Variant);
    assert_eq!(
        place_text(&index, src, variant.definition.expect("def")),
        "Empty"
    );
    let method = index
        .at(MAIN, offset(src, "sum", 1))
        .expect("the method use");
    assert_eq!(method.kind, Kind::Method);
    assert_eq!(
        place_text(&index, src, method.definition.expect("def")),
        "sum"
    );
    let param_type = at(&index, src, "Point", 3);
    assert_eq!(param_type.kind, Kind::Type);
    assert_eq!(
        place_text(&index, src, param_type.definition.expect("def")),
        "Point"
    );
}

#[test]
fn a_type_error_elsewhere_leaves_the_other_names_answering() {
    let src = "fn main() {}\n\nfn broken() -> Int {\n    let s: String = 1\n    s\n}\n\nfn fine(n: Int) -> Int {\n    let doubled = n + n\n    doubled\n}\n";
    let report = report(&[("main", src)]);
    assert!(!report.diagnostics.is_empty(), "the program has an error");
    assert!(report.program.is_none());
    let index = report.index.expect("an index despite the error");
    let doubled = at(&index, src, "doubled", 0);
    assert_eq!(doubled.ty.as_deref(), Some("Int"));
    let used = at(&index, src, "doubled", 1);
    assert_eq!(index.definition(used), doubled.definition);
    // The locals of the broken function still resolve.
    let s_def = at(&index, src, "s", 0);
    assert_eq!(s_def.kind, Kind::Local);
}

#[test]
fn a_name_used_across_modules_resolves_into_the_other_file() {
    let main = "use pkg.util\n\nfn main() {}\n\nfn f() -> Int {\n    util.one()\n}\n";
    let util = "pub(pkg) fn one() -> Int {\n    1\n}\n";
    let report = report(&[("main", main), ("util", util)]);
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let index = report.index.expect("an index");
    let used = index
        .at(MAIN, offset(main, "one", 0))
        .expect("the call's name");
    let def = index.definition(used).expect("a definition");
    assert_eq!(index.path(def.file), Some("src/util.osk"));
    assert_eq!(&util[def.span.start..def.span.end], "one");
    let refs = index.references(def);
    assert_eq!(refs.len(), 1);
    assert_eq!(index.path(refs[0].file), Some(MAIN));
}

#[test]
fn a_function_hovers_with_its_signature_and_a_name_is_found_just_after_its_end() {
    let src = "fn main() {}\n\nfn add(a: Int, b: Int) -> Int {\n    a + b\n}\n";
    let index = index_of(src);
    let entry = at(&index, src, "add", 0);
    assert_eq!(entry.kind, Kind::Function);
    assert_eq!(entry.ty.as_deref(), Some("fn add(a: Int, b: Int) -> Int"));
    let after = offset(src, "add", 0) + 3;
    assert_eq!(index.at(MAIN, after).map(|e| e.name.as_str()), Some("add"));
}

#[test]
fn a_let_binding_and_its_uses_know_the_value_they_were_given() {
    let src = "fn main() {}\n\nfn docs(read: FsRead) -> DirRead {\n    let narrow = read.restrict_to(\"docs\")\n    narrow\n}\n";
    let report = report(&[("main", src)]);
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let index = report.index.expect("an index");
    let used = at(&index, src, "narrow", 1);
    let init = used.initializer.expect("an initializer");
    assert_eq!(&src[init.start..init.end], "read.restrict_to(\"docs\")");
    // The attenuation the report lists covers the same span.
    assert_eq!(report.attenuations[0].span, init);
}
