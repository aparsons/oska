// SPDX-License-Identifier: Apache-2.0
//! The refusals of linking a package's modules (#1147): a `use` that
//! names no module, a name bound twice, a `std` item imported and also
//! declared, a `pkg.…` path written as a type, and a name that only
//! another module can see.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::check_modules;

const ONE: &str = "pub(pkg) fn one() -> Int {\n    1\n}\n";
const TWO: &str = "pub(pkg) fn one() -> Int {\n    2\n}\n";

/// `(file, code, spanned text)` of each diagnostic of the package, and the
/// messages.
fn problems(modules: &[(&str, &str)]) -> Vec<(String, &'static str, String)> {
    check_modules(modules)
        .diagnostics
        .iter()
        .map(|d| {
            let path = common::path_of(d.location.as_deref()).to_string();
            let source = modules
                .iter()
                .find(|(m, _)| oska_check::ModuleSource::in_package(m, "").path == path)
                .map(|(_, s)| *s)
                .expect("the module");
            (
                path,
                d.code,
                format!("{}|{}", &source[d.span.start..d.span.end], d.message),
            )
        })
        .collect()
}

/// The one diagnostic of the package: its file, code, spanned text, message.
fn only(modules: &[(&str, &str)]) -> (String, &'static str, String, String) {
    let mut all = problems(modules);
    assert_eq!(all.len(), 1, "{all:#?}");
    let (path, code, rest) = all.remove(0);
    let (spanned, message) = rest.split_once('|').expect("spanned text");
    (path, code, spanned.to_string(), message.to_string())
}

#[test]
fn a_use_of_a_module_the_package_lacks_is_e0204_naming_the_file_it_wants() {
    let (path, code, spanned, message) =
        only(&[("main", "use pkg.nope\n\nfn main() {}\n"), ("util", ONE)]);
    assert_eq!(
        (path.as_str(), code, spanned.as_str()),
        ("src/main.osk", "E0204", "pkg.nope")
    );
    assert!(
        message.contains("the package has no `src/nope.osk`"),
        "{message}"
    );
}

#[test]
fn a_use_of_pkg_alone_in_a_single_file_is_e0203() {
    let (_, code, _, message) = only(&[("main", "use pkg\n\nfn main() {}\n")]);
    assert_eq!(code, "E0203");
    assert!(
        message.contains("a single file is not a package"),
        "{message}"
    );
}

#[test]
fn two_modules_with_one_last_segment_cannot_both_be_imported_as_qualifiers() {
    let (path, code, spanned, message) = only(&[
        ("main", "use pkg.a.util\nuse pkg.b.util\n\nfn main() {}\n"),
        ("a.util", ONE),
        ("b.util", TWO),
    ]);
    assert_eq!(
        (path.as_str(), code, spanned.as_str()),
        ("src/main.osk", "E0208", "util")
    );
    assert!(
        message.contains("`util` is already imported by an earlier `use`"),
        "{message}"
    );
}

#[test]
fn a_name_imported_from_two_modules_is_bound_twice_but_from_one_module_twice_is_fine() {
    let (_, code, spanned, message) = only(&[
        ("main", "use pkg.a.{one}\nuse pkg.b.{one}\n\nfn main() {}\n"),
        ("a", ONE),
        ("b", TWO),
    ]);
    assert_eq!((code, spanned.as_str()), ("E0208", "one"));
    assert!(
        message.contains("`one` is already a name in this module"),
        "{message}"
    );
    assert!(problems(&[
        ("main", "use pkg.a.{one}\nuse pkg.a.{one}\n\nfn main() {}\n"),
        ("a", ONE),
    ])
    .is_empty());
}

#[test]
fn a_std_module_and_a_package_module_with_one_name_cannot_both_be_imported() {
    let (_, code, spanned, _) = only(&[
        ("main", "use std.json\nuse pkg.json\n\nfn main() {}\n"),
        ("json", ONE),
    ]);
    assert_eq!((code, spanned.as_str()), ("E0208", "json"));
}

#[test]
fn a_std_module_imported_twice_is_one_import() {
    assert!(problems(&[("main", "use std.json\nuse std.json\n\nfn main() {}\n")]).is_empty());
}

#[test]
fn a_std_module_after_a_package_module_of_that_name_is_bound_twice() {
    let (_, code, spanned, _) = only(&[
        ("main", "use pkg.json\nuse std.json\n\nfn main() {}\n"),
        ("json", ONE),
    ]);
    assert_eq!((code, spanned.as_str()), ("E0208", "json"));
}

#[test]
fn a_std_item_imported_and_declared_in_one_module_is_e0208() {
    let (_, code, spanned, message) = only(&[(
        "main",
        "use std.json.{parse}\n\nfn parse() {}\n\nfn main() {}\n",
    )]);
    assert_eq!((code, spanned.as_str()), ("E0208", "parse"));
    assert!(
        message.contains("`parse` is already a name in this module"),
        "{message}"
    );
}

#[test]
fn a_pkg_path_written_as_a_type_is_e0200_and_says_to_write_the_qualifier() {
    let (_, code, spanned, message) = only(&[
        (
            "main",
            "use pkg.a\n\nfn main() {}\n\nfn f() -> pkg.a.T {\n    a.t()\n}\n",
        ),
        (
            "a",
            "pub(pkg) struct T { x: Int }\n\npub(pkg) fn t() -> T {\n    T(x: 1)\n}\n",
        ),
    ]);
    assert_eq!((code, spanned.as_str()), ("E0200", "pkg.a.T"));
    assert!(
        message.contains("after `use pkg.a`, write `a.T`"),
        "{message}"
    );
}

#[test]
fn the_entry_modules_main_is_not_a_name_of_another_module() {
    let (path, code, spanned, message) = only(&[
        ("main", "fn main() {}\n"),
        ("util", "pub(pkg) fn f() {\n    main()\n}\n"),
    ]);
    assert_eq!(
        (path.as_str(), code, spanned.as_str()),
        ("src/util.osk", "E0221", "main")
    );
    assert_eq!(message, "unknown name `main`");
    let (path, code, spanned, message) = only(&[
        ("main", "fn main() {}\n"),
        ("util", "pub(pkg) fn f(x: main) {\n}\n"),
    ]);
    assert_eq!(
        (path.as_str(), code, spanned.as_str()),
        ("src/util.osk", "E0200", "main")
    );
    assert_eq!(message, "unknown type `main`");
}
