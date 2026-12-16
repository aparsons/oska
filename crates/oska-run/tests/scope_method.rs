// SPDX-License-Identifier: Apache-2.0
//! `scope` as a method name (#1355, ADR 0046): a program that declares and
//! calls a method named `scope` does not change how a `scope |s| { ... }`
//! task scope parses, runs or is confined.

mod common;

use common::{assert_refused, assert_runs};

const METHOD: &str =
    "struct T { n: Int }\nimpl T {\n    fn scope(self, p: Int) -> Int { self.n + p }\n}\n";

#[test]
fn a_method_named_scope_and_a_task_scope_run_side_by_side() {
    let src = format!(
        "{METHOD}fn main(io: Stdout) -> Result<(), IoError> {{\n    let t = T(n: 40)\n    let one = t.scope(1)\n    \
         let r = scope |s| {{\n        let task = s.spawn(|| t.scope(2))\n        task.join()\n    }}\n    \
         io.println(\"{{r}} {{one}}\")\n}}\n"
    );
    assert_runs(&src, &[], "42 41\n");
}

#[test]
fn a_method_named_scope_does_not_let_a_handle_escape_its_scope() {
    let src = format!(
        "{METHOD}fn main(io: Stdout) -> Result<(), IoError> {{\n    let t = T(n: 1)\n    \
         let h = scope |s| {{\n        let _ = t.scope(1)\n        s\n    }}\n    \
         io.println(\"x\")\n}}\n"
    );
    assert_refused(&src, "E0292");
}
