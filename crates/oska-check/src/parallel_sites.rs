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
    let mut stores: Vec<AuditSite> = Vec::new();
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
                    if let Some(kind) = store_mode_site(callee, args) {
                        stores.push(AuditSite {
                            function: function.to_string(),
                            kind,
                            span: expr.span,
                            location: None,
                            item: None,
                        });
                    }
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
    let scopes = scopes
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
                item: None,
            })
        })
        .collect::<Vec<_>>();
    scopes.into_iter().chain(stores).collect()
}

/// The store mode a call of `store.open_with_mode` or
/// `store.open_retaining_with_mode` asks for (ADR 0055): the mode's name when
/// the argument is a literal `StoreMode` variant, else computed. A call of
/// `store.open` or `store.open_retaining` asks for nothing and is the
/// default, Sealed, so it has no site.
fn store_mode_site(callee: &Callee, args: &[Expr]) -> Option<AuditKind> {
    let Callee::Function(name) = callee else {
        return None;
    };
    if !name.contains("store") {
        return None;
    }
    // The mode is the argument after the checkpoint capability, and after the retention policy when there is one.
    let at = match name.rsplit('.').next() {
        Some("open_with_mode") => 5,
        Some("open_retaining_with_mode") => 6,
        _ => return None,
    };
    let mode = args.get(at)?;
    Some(match &mode.kind {
        ExprKind::Construct { ctor, .. } if ctor.ty.ends_with("StoreMode") => {
            match ctor.variant.as_deref() {
                Some("Sealed") => AuditKind::StoreModeSealed,
                Some("Authenticated") => AuditKind::StoreModeAuthenticated,
                Some("Plain") => AuditKind::StoreModePlain,
                _ => AuditKind::StoreModeComputed,
            }
        }
        _ => AuditKind::StoreModeComputed,
    })
}
