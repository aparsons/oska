// SPDX-License-Identifier: Apache-2.0
//! Audit sites for parallel tasks (ADR 0046), read from the checked
//! program: each `scope(sched)`, and each `scope` with no `Sched` that
//! spawns a task that holds a capability, which therefore runs in spawn
//! order. The checker has already recorded which closures hold a
//! capability (`Closure::bearing`); this only reports it.

use std::ops::ControlFlow;

use oska_syntax::Span;

use crate::program::{walk, Callee, Expr, ExprKind, Program, Visit};
use crate::{AuditKind, AuditSite};

/// The parallel-task sites of `program`, functions and tests alike.
pub(crate) fn of(program: &Program) -> Vec<AuditSite> {
    let mut sites = Vec::new();
    for function in program.functions.values() {
        sites.extend(in_body(&function.name, &function.body));
    }
    for test in &program.tests {
        let label = format!("test \"{}\"", test.name);
        sites.extend(in_body(&label, &test.body));
    }
    sites
}

struct Scope {
    span: Span,
    sched: bool,
    /// A task that holds a capability was spawned in it.
    ordered: bool,
}

fn in_body(function: &str, body: &Expr) -> Vec<AuditSite> {
    let mut scopes: Vec<Scope> = Vec::new();
    // Each bearing spawned closure, by the span of the closure.
    let mut bearing: Vec<Span> = Vec::new();
    let _ = walk::<()>(body, &mut |visit| {
        if let Visit::Expr(expr) = visit {
            match &expr.kind {
                ExprKind::Scope(_) => scopes.push(Scope {
                    span: expr.span,
                    sched: false,
                    ordered: false,
                }),
                ExprKind::SchedScope { .. } => scopes.push(Scope {
                    span: expr.span,
                    sched: true,
                    ordered: false,
                }),
                ExprKind::Call { callee, args, .. } => {
                    let spawns =
                        matches!(callee, Callee::Intrinsic(n) if n.as_str() == "Scope.spawn");
                    if spawns {
                        for arg in args {
                            if let ExprKind::Closure(closure) = &arg.kind {
                                if closure.bearing {
                                    bearing.push(arg.span);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    // A task belongs to the innermost scope that holds it.
    for task in bearing {
        let owner = scopes
            .iter_mut()
            .filter(|s| s.span.start <= task.start && task.end <= s.span.end)
            .min_by_key(|s| s.span.end - s.span.start);
        if let Some(owner) = owner {
            owner.ordered = true;
        }
    }
    scopes
        .into_iter()
        .filter_map(|scope| {
            let kind = match (scope.sched, scope.ordered) {
                (true, _) => AuditKind::SchedScope,
                (false, true) => AuditKind::OrderedScope,
                (false, false) => return None,
            };
            Some(AuditSite {
                function: function.to_string(),
                kind,
                span: scope.span,
                location: None,
            })
        })
        .collect()
}
