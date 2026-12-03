// SPDX-License-Identifier: Apache-2.0
//! `scope(sched) |s| { ... }`: a scope that holds `Sched` (ADR 0046,
//! issue #966).

mod common;

use common::{assert_authority, assert_errors, assert_ok};

const WORK: &str = "fn work() -> Int {\n    1\n}\n";

#[test]
fn a_scope_can_hold_a_sched() {
    let src = format!(
        "use std.sched.{{Sched}}\n{WORK}fn run(sched: Sched) -> Int {{\n    scope(sched) |s| {{\n        let t = s.spawn(|| work())\n        t.join()\n    }}\n}}"
    );
    assert_ok(&src);
}

#[test]
fn a_scope_that_holds_a_sched_needs_the_sched_in_the_signature() {
    let src = format!(
        "use std.sched.{{Sched}}\n{WORK}fn run(sched: Sched) -> Int {{\n    scope(sched) |s| {{\n        s.spawn(|| work()).join()\n    }}\n}}"
    );
    assert_authority(&src, "run", &["Sched"], false);
}

#[test]
fn the_scope_argument_must_be_a_sched() {
    let src = format!(
        "{WORK}fn run(io: Stdout) -> Int {{\n    scope(io) |s| {{\n        s.spawn(|| work()).join()\n    }}\n}}"
    );
    assert_errors(&src, &[("E0220", "io")]);
}

#[test]
fn a_scope_without_an_argument_is_unchanged() {
    let src = format!(
        "{WORK}fn run() -> Int {{\n    scope |s| {{\n        s.spawn(|| work()).join()\n    }}\n}}"
    );
    assert_ok(&src);
}
