// SPDX-License-Identifier: Apache-2.0
//! The contract, audit-site and `[approved]` rules of the weakening guard
//! (ADR 0078, #1316).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::guard::{approved_growth, weakening, Checks};

/// The JSON entries for the change of one file from `base` to `head`.
fn found(base: &str, head: &str) -> Vec<String> {
    let read = |source| vec![Checks::read("main.osk", source).expect("it parses")];
    weakening(&read(base), &read(head))
        .iter()
        .map(|w| w.to_json())
        .collect()
}

fn kinds(base: &str, head: &str) -> Vec<String> {
    found(base, head)
        .iter()
        .filter_map(|json| json.split('"').nth(3).map(str::to_string))
        .collect()
}

const HALF: &str = "fn half(n: Int) -> Int\n    requires n >= 0\n{\n    n / 2\n}\n";

#[test]
fn a_renamed_function_keeps_its_contracts() {
    assert_eq!(
        kinds(HALF, &HALF.replace("half", "halved")),
        Vec::<String>::new()
    );
}

#[test]
fn a_removed_function_takes_its_contracts_with_it() {
    assert_eq!(
        kinds(HALF, "fn other() {}\n"),
        ["contract_removed", "contract_count_lower"]
    );
}

#[test]
fn contracts_of_methods_and_trait_methods_are_compared() {
    let base = "struct S { n: Int }\nimpl S {\n    fn get(self) -> Int\n        requires self.n > 0\n    { self.n }\n}\ntrait T {\n    fn run(self, n: Int)\n        requires n > 0\n}\n";
    let head = base
        .replace("        requires self.n > 0\n", "")
        .replace("requires n > 0", "requires n > 0 || true");
    assert_eq!(
        kinds(base, &head),
        [
            "contract_removed",
            "contract_disjunct",
            "contract_count_lower"
        ]
    );
}

#[test]
fn a_weakened_side_of_a_conjunction_is_found() {
    let head = HALF.replace("requires n >= 0", "requires n >= 0 || n < 0");
    assert_eq!(kinds(HALF, &head), ["contract_disjunct"]);
}

#[test]
fn a_store_opened_with_a_weaker_mode_is_a_new_audit_site() {
    let base =
        "fn f() {\n    let a = store.open_with_mode(r, w, k, c, p, StoreMode.Sealed, body)\n}\n";
    assert_eq!(
        kinds(base, &base.replace("Sealed", "Plain")),
        ["new_audit_site"]
    );
}

#[test]
fn a_site_is_counted_per_module() {
    let read = |a: &str, b: &str| {
        [("a.osk", a), ("b.osk", b)]
            .map(|(path, source)| Checks::read(path, source).expect("it parses"))
    };
    let call = "fn f(s: Secret<String>) -> String {\n    s.expose()\n}\n";
    let none = "fn f() {}\n";
    let found = weakening(&read(call, none), &read(none, call));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].path, "b.osk");
}

#[test]
fn a_moved_audited_call_is_not_new() {
    let base = "fn f(s: Secret<String>) -> String {\n    s.expose()\n}\n\nfn g() {}\n";
    let head = "fn g() {}\n\nfn f(s: Secret<String>) -> String {\n    s.expose()\n}\n";
    assert_eq!(kinds(base, head), Vec::<String>::new());
}

#[test]
fn a_new_scope_of_either_kind_is_a_new_audit_site() {
    let base = "fn run(io: Stdout) {\n    io.println(\"x\")\n}\n";
    for scope in ["scope(sched)", "scope"] {
        let head = format!(
            "fn run(io: Stdout) {{\n    {scope} |s| {{\n        s.spawn(|| io.println(\"x\")).join()\n    }}\n}}\n"
        );
        assert_eq!(kinds(base, &head), ["new_audit_site"], "{scope}");
    }
}

#[test]
fn a_task_given_a_capability_in_an_old_scope_is_a_new_audit_site() {
    let base = "fn run(io: Stdout) {\n    scope |s| {\n        s.spawn(|| 1).join()\n    }\n}\n";
    let head = base.replace("|| 1", "|| io.println(\"x\")");
    assert_eq!(kinds(base, &head), ["new_audit_site"]);
    assert_eq!(kinds(base, base), Vec::<String>::new());
}

#[test]
fn an_imported_store_open_is_a_new_audit_site() {
    let head = "use std.store.{open_with_mode}\nfn f() {\n    let a = open_with_mode(s, r, w, k, c, StoreMode.Plain, body)\n}\n";
    assert!(!kinds("fn f() {}\n", head).is_empty());
}

fn manifest(approved: &str) -> String {
    format!(
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\na = \"example.com/a@1.0.0\"\n\n[approved]\n{approved}\n"
    )
}

fn grown(base: Option<&str>, head: &str) -> Vec<String> {
    approved_growth(base, head)
        .expect("valid manifests")
        .iter()
        .map(|w| w.to_json())
        .collect()
}

#[test]
fn a_narrowed_approval_is_no_growth() {
    let base = manifest("a = [\"DirRead\", \"Net\"]");
    assert_eq!(
        grown(Some(&base), &manifest("a = [\"Scoped\"]")),
        Vec::<String>::new()
    );
}

#[test]
fn a_new_entry_is_growth() {
    let base = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
    assert_eq!(grown(Some(base), &manifest("a = []")).len(), 1);
    assert_eq!(grown(None, &manifest("a = [\"Net\"]")).len(), 1);
}

#[test]
fn a_manifest_that_cannot_be_read_is_an_error() {
    assert!(approved_growth(Some("[package\n"), &manifest("a = []")).is_err());
}
