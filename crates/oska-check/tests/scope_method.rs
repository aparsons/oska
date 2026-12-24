// SPDX-License-Identifier: Apache-2.0
//! `scope` as a method name (#1355, ADR 0046): a user method named `scope`
//! checks like any method, and a task scope beside it keeps its rules (a
//! closure that spawns into the scope cannot carry the handle out, `E0292`).

mod common;

use common::assert_ok;

#[test]
fn a_method_named_scope_checks() {
    assert_ok(
        "struct T { n: Int }\nimpl T {\n    fn scope(self, p: Int) -> Int { self.n + p }\n}\n\
         fn f(t: T) -> Int {\n    t.scope(1)\n}\n",
    );
}

#[test]
fn a_method_named_scope_does_not_loosen_the_task_scope_rules() {
    let src = "struct T { n: Int }\nimpl T {\n    fn scope(self) -> Int { self.n }\n}\n\
         fn main(out: Stdout) {\n    let t = T(n: 1)\n    let g = scope |s| {\n        let _ = t.scope()\n        s\n    }\n}\n";
    let report = common::check(src);
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0292"),
        "{:#?}",
        report.diagnostics
    );
}
