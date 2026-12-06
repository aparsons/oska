// SPDX-License-Identifier: Apache-2.0
//! Which scopes the report names for parallel tasks (ADR 0046, #966): a
//! `scope(sched)` is `scope_sched`, and a `scope` with no `Sched` that
//! spawns a task that holds a capability is `scope_in_order`, because that
//! task runs in spawn order. A scope of pure tasks has no site.

use oska_check::{check_module, AuditKind};

fn kinds(src: &str) -> Vec<(String, AuditKind)> {
    let report = check_module(src);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report
        .audit
        .iter()
        .map(|site| (site.function.clone(), site.kind))
        .collect()
}

#[test]
fn a_scope_of_pure_tasks_has_no_site() {
    let src = "fn run() -> Int {\n    scope |s| {\n        s.spawn(|| 1 + 2).join()\n    }\n}\n";
    assert_eq!(kinds(src), []);
}

#[test]
fn a_scope_with_no_sched_that_spawns_a_task_with_a_capability_runs_in_order() {
    let src = "fn run(io: Stdout) {\n    scope |s| {\n        let a = s.spawn(|| io.println(\"x\"))\n        let _ = a.join()\n    }\n}\n";
    assert_eq!(kinds(src), [("run".into(), AuditKind::OrderedScope)]);
}

#[test]
fn a_scope_that_holds_a_sched_is_named() {
    let src = "use std.sched.{Sched}\nfn run(io: Stdout, sched: Sched) {\n    scope(sched) |s| {\n        let a = s.spawn(|| io.println(\"x\"))\n        let _ = a.join()\n    }\n}\n";
    assert_eq!(kinds(src), [("run".into(), AuditKind::SchedScope)]);
}

#[test]
fn a_task_belongs_to_the_innermost_scope() {
    let src = "fn run(io: Stdout) {\n    scope |s| {\n        let a = s.spawn(|| 1)\n        let b = scope |inner| {\n            inner.spawn(|| io.println(\"x\")).join()\n        }\n        let _ = a.join()\n        let _ = b\n    }\n}\n";
    // Only the inner scope holds a task with a capability.
    let found = kinds(src);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].1, AuditKind::OrderedScope);
}
