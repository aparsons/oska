// SPDX-License-Identifier: Apache-2.0
//! Use-once values: where one moves, and what cannot touch it afterwards
//! (ADR 0082).
//!
//! A value of a use-once type (a struct or enum declared `affine` or
//! `linear`, or one that holds such a field) has one owner. Using a local
//! of such a type as a value **moves** it: the name cannot be used again
//! (`E0448`). A closure that mentions one captures it, which is refused
//! (`E0449`). A method that takes `self` or `var self`, a field read, an
//! operand and an argument for a `ref` parameter only borrow it.
//!
//! This pass runs over a function body once its types are solved. It
//! follows `if`, `match` and loops: a value moved on one path is moved
//! after the join, and a value moved in a loop body is moved on the next
//! round.

use std::collections::HashSet;

use oska_syntax::ast::{
    Block, Expr, ExprKind, FnDecl, Pattern, PatternKind, Stmt, StmtKind, UseOnce,
};
use oska_syntax::{Diagnostic, Span};

use crate::codes;
use crate::items::{Items, Receiver};
use crate::program::lower::Typing;
use crate::ty::Ty;

/// A tracked local: a name that holds a use-once value.
#[derive(Clone)]
struct Tracked {
    /// Where it moved, once it has.
    moved: Option<Span>,
    /// A `ref` parameter, which cannot be moved at all.
    borrowed: bool,
    /// A `linear` value, which must be consumed on every path (`E0451`).
    linear: bool,
    /// Where the local is declared.
    decl: Span,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// The value is moved by this use.
    Move,
    /// The value is only read in place.
    Borrow,
}

/// One branch of an `if` or `match`, run from the same start as the others.
type BranchFn<'b, 'p> = Box<dyn Fn(&mut Pass<'p>) + 'b>;

struct Pass<'a> {
    items: &'a Items,
    typing: &'a Typing,
    /// Every local in scope, innermost last. An untracked local is `None`
    /// and still hides an outer name.
    locals: Vec<(String, Option<Tracked>)>,
    /// How many closures enclose the code being walked.
    closure_depth: usize,
    out: Vec<Diagnostic>,
    /// The spans of the names that move a value, for the backends: a
    /// move takes the value out of its slot, so no second owner is left.
    moves: Vec<Span>,
    seen: HashSet<(&'static str, Span)>,
    /// Every span reported in the first round of the loop being walked,
    /// so that the second round names only what the first did not
    /// (`E0450`).
    first_round: Option<HashSet<Span>>,
}

/// What the pass found in one function.
pub(crate) struct Moves {
    pub diagnostics: Vec<Diagnostic>,
    /// The span of each name that moves a value.
    pub moves: Vec<Span>,
}

/// Check `f`, whose types are in `typing`.
pub(crate) fn check(items: &Items, f: &FnDecl, typing: &Typing) -> Moves {
    let Some(block) = &f.body else {
        return Moves {
            diagnostics: Vec::new(),
            moves: Vec::new(),
        };
    };
    let mut pass = Pass {
        items,
        typing,
        locals: Vec::new(),
        closure_depth: 0,
        out: Vec::new(),
        moves: Vec::new(),
        seen: HashSet::new(),
        first_round: None,
    };
    if let Some(sig) = typing.signatures.get(&f.name.span) {
        for (param, ty) in f.params.iter().zip(&sig.params) {
            let tracked = pass.tracks(ty).then_some(Tracked {
                moved: None,
                borrowed: param.by_ref,
                linear: pass.items.use_once_of(ty) == Some(UseOnce::Linear),
                decl: param.name.span,
            });
            pass.locals.push((param.name.name.clone(), tracked));
        }
    }
    pass.block(block, Use::Move);
    pass.unconsumed(0);
    Moves {
        diagnostics: pass.out,
        moves: pass.moves,
    }
}

impl Pass<'_> {
    fn tracks(&self, ty: &Ty) -> bool {
        self.items.use_once_of(ty).is_some()
    }

    fn report(&mut self, code: &'static str, message: String, span: Span) {
        if self.seen.insert((code, span)) {
            self.out.push(Diagnostic::new(code, message, span));
        }
    }

    fn block(&mut self, block: &Block, tail: Use) {
        let height = self.locals.len();
        let last = block.stmts.len().saturating_sub(1);
        for (i, stmt) in block.stmts.iter().enumerate() {
            self.stmt(stmt, if i == last { tail } else { Use::Borrow });
        }
        self.unconsumed(height);
        self.locals.truncate(height);
    }

    /// Report each `linear` local from index `from` on that no path has
    /// consumed (`E0451`).
    fn unconsumed(&mut self, from: usize) {
        let found: Vec<(String, Span)> = self.locals[from..]
            .iter()
            .filter_map(|(name, t)| {
                let t = t.as_ref()?;
                (t.linear && !t.borrowed && t.moved.is_none()).then(|| (name.clone(), t.decl))
            })
            .collect();
        for (name, decl) in found {
            self.report(
                codes::LINEAR_NOT_CONSUMED,
                format!(
                    "`{name}` is a `linear` value and must be consumed on every path, \
                     but this path ends without using it; pass it on, return it, or call a \
                     method that takes `own self`"
                ),
                decl,
            );
        }
    }

    fn stmt(&mut self, stmt: &Stmt, tail: Use) {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                self.expr(value, Use::Move);
                let tracked = self
                    .typing
                    .types
                    .get(&name.span)
                    .filter(|ty| self.tracks(ty))
                    .map(|ty| Tracked {
                        moved: None,
                        borrowed: false,
                        linear: self.items.use_once_of(ty) == Some(UseOnce::Linear),
                        decl: name.span,
                    });
                self.locals.push((name.name.clone(), tracked));
            }
            StmtKind::Assign { target, value } => {
                self.expr(value, Use::Move);
                // Writing a whole local gives it a value again.
                if let ExprKind::Name(id) = &target.kind {
                    if let Some((_, Some(t))) =
                        self.locals.iter_mut().rev().find(|(n, _)| *n == id.name)
                    {
                        t.moved = None;
                    }
                } else {
                    self.expr(target, Use::Borrow);
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, Use::Move);
                }
                self.unconsumed(0);
            }
            StmtKind::Break | StmtKind::Continue => {}
            StmtKind::For {
                binding,
                iter,
                body,
            } => {
                self.expr(iter, Use::Move);
                self.looped(|pass| {
                    let height = pass.locals.len();
                    pass.locals.push((binding.name.clone(), None));
                    pass.block(body, Use::Borrow);
                    pass.locals.truncate(height);
                });
            }
            StmtKind::While { cond, body } => {
                self.looped(|pass| {
                    pass.expr(cond, Use::Borrow);
                    pass.block(body, Use::Borrow);
                });
            }
            StmtKind::Expr(expr) => self.expr(expr, tail),
            // Unread text (ADR 0066): nothing to track.
            StmtKind::Error { .. } => {}
        }
    }

    /// Walk a loop body twice, so that a move in the first round is seen
    /// by the second.
    fn looped(&mut self, mut body: impl FnMut(&mut Self)) {
        let outer = self.first_round.take();
        body(self);
        let reported: HashSet<Span> = self.seen.iter().map(|(_, span)| *span).collect();
        self.first_round = Some(reported);
        body(self);
        self.first_round = outer;
    }

    /// The state of every tracked local, to restore or join.
    fn snapshot(&self) -> Vec<Option<Span>> {
        self.locals
            .iter()
            .map(|(_, t)| t.as_ref().and_then(|t| t.moved))
            .collect()
    }

    fn restore(&mut self, state: &[Option<Span>]) {
        for ((_, t), moved) in self.locals.iter_mut().zip(state) {
            if let Some(t) = t {
                t.moved = *moved;
            }
        }
    }

    /// Run each branch from the same start, and leave the join.
    fn branches(&mut self, branches: &[&dyn Fn(&mut Self)]) {
        let start = self.snapshot();
        let height = self.locals.len();
        let mut joined = start.clone();
        let mut moved_in = vec![0usize; start.len()];
        for branch in branches {
            self.restore(&start);
            branch(self);
            self.locals.truncate(height);
            for (i, now) in self.snapshot().into_iter().enumerate().take(start.len()) {
                if start[i].is_none() && now.is_some() {
                    moved_in[i] += 1;
                }
                joined[i] = joined[i].or(now);
            }
        }
        // A `linear` value consumed on some paths but not others.
        let split: Vec<(String, Span)> = self
            .locals
            .iter()
            .enumerate()
            .filter_map(|(i, (name, t))| {
                let t = t.as_ref()?;
                (t.linear
                    && moved_in
                        .get(i)
                        .is_some_and(|n| *n > 0 && *n < branches.len()))
                .then(|| (name.clone(), t.decl))
            })
            .collect();
        for (name, decl) in split {
            self.report(
                codes::LINEAR_NOT_CONSUMED,
                format!(
                    "`{name}` is a `linear` value and must be consumed on every path, \
                     but only some branches consume it"
                ),
                decl,
            );
        }
        self.restore(&joined);
    }

    fn name(&mut self, expr: &Expr, name: &str, how: Use) {
        let closure_depth = self.closure_depth;
        let Some((_, Some(t))) = self.locals.iter_mut().rev().find(|(n, _)| n == name) else {
            return;
        };
        if closure_depth > 0 && t.moved.is_none() {
            let message = format!(
                "a closure cannot capture `{name}`, which can be used only once; \
                 pass it to the closure as a parameter, or call the closure with it"
            );
            self.report(codes::USE_ONCE_CAPTURED, message, expr.span);
            return;
        }
        if let Some(at) = t.moved {
            let in_loop = self
                .first_round
                .as_ref()
                .is_some_and(|first| !first.contains(&expr.span));
            if in_loop {
                let message = format!(
                    "`{name}` is moved in the loop body (at byte {}) and so is gone on the next \
                     round; move it before the loop, or bind a new value inside the body",
                    at.start
                );
                self.report(codes::USE_ONCE_IN_LOOP, message, expr.span);
                return;
            }
            let message = format!(
                "`{name}` was moved earlier (at byte {}) and cannot be used again; \
                 a value that can be used only once has one owner",
                at.start
            );
            self.report(codes::USED_AFTER_MOVE, message, expr.span);
            return;
        }
        if how == Use::Move {
            if t.borrowed {
                let message = format!(
                    "`{name}` is a `ref` parameter and cannot be moved; \
                     read it in place, or take it by value instead"
                );
                self.report(codes::REF_PARAMETER_MOVED, message, expr.span);
                return;
            }
            t.moved = Some(expr.span);
            self.moves.push(expr.span);
        }
    }

    fn expr(&mut self, expr: &Expr, how: Use) {
        match &expr.kind {
            ExprKind::Error => {}
            ExprKind::Name(id) => self.name(expr, &id.name, how),
            ExprKind::Field { base, .. } => self.expr(base, Use::Borrow),
            ExprKind::Call { callee, args } => self.call(callee, args),
            ExprKind::Unary { operand, .. } => self.expr(operand, Use::Borrow),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.expr(lhs, Use::Borrow);
                self.expr(rhs, Use::Borrow);
            }
            ExprKind::Try(inner) => self.expr(inner, how),
            ExprKind::Range { start, end } => {
                self.expr(start, Use::Borrow);
                self.expr(end, Use::Borrow);
            }
            ExprKind::List(items) => {
                for item in items {
                    let held = self
                        .typing
                        .types
                        .get(&item.span)
                        .is_some_and(|t| self.tracks(t));
                    if held {
                        self.report(
                            codes::USE_ONCE_COPIED,
                            "a list item would be copied with its list, and a value that can be \
                             used only once is never copied; keep it in a struct that is moved, \
                             or in a variable"
                                .to_string(),
                            item.span,
                        );
                    }
                    self.expr(item, Use::Move);
                }
            }
            ExprKind::Closure { body, .. } => {
                self.closure_depth += 1;
                self.expr(body, Use::Borrow);
                self.closure_depth -= 1;
            }
            ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => {
                self.expr(cond, Use::Borrow);
                let then = |p: &mut Self| p.block(then_block, how);
                match else_branch {
                    Some(other) => {
                        let other = |p: &mut Self| p.expr(other, how);
                        self.branches(&[&then, &other]);
                    }
                    None => self.branches(&[&then, &|_: &mut Self| {}]),
                }
            }
            ExprKind::Block(block) => self.block(block, how),
            ExprKind::Scope {
                sched,
                handle,
                body,
            } => {
                if let Some(sched) = sched {
                    self.expr(sched, Use::Borrow);
                }
                let height = self.locals.len();
                self.locals.push((handle.name.clone(), None));
                self.block(body, how);
                self.locals.truncate(height);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee, Use::Borrow);
                let arms: Vec<BranchFn<'_, '_>> = arms
                    .iter()
                    .map(|arm| {
                        Box::new(move |p: &mut Self| {
                            let height = p.locals.len();
                            bind_pattern(p, &arm.pattern);
                            if let Some(guard) = &arm.guard {
                                p.expr(guard, Use::Borrow);
                            }
                            p.expr(&arm.body, how);
                            p.locals.truncate(height);
                        }) as BranchFn<'_, '_>
                    })
                    .collect();
                let refs: Vec<&dyn Fn(&mut Self)> = arms.iter().map(|b| b.as_ref()).collect();
                self.branches(&refs);
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::SinkStr { .. }
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::SelfValue => {}
        }
    }

    /// A call: a method borrows or consumes its receiver, and each
    /// argument is moved unless its parameter is a `ref`.
    fn call(&mut self, callee: &Expr, args: &[oska_syntax::ast::Arg]) {
        let mut by_ref: Vec<bool> = Vec::new();
        match &callee.kind {
            ExprKind::Field { base, name } => {
                let sig = self
                    .typing
                    .types
                    .get(&base.span)
                    .and_then(Ty::head)
                    .and_then(|head| self.items.inherent.get(head))
                    .and_then(|sigs| sigs.iter().find(|s| s.name == name.name));
                let consumes = sig.is_some_and(|s| s.receiver == Receiver::Own);
                by_ref = sig.map(|s| s.by_ref.clone()).unwrap_or_default();
                self.expr(base, if consumes { Use::Move } else { Use::Borrow });
            }
            ExprKind::Name(id) => {
                if let Some(sig) = self.items.fns.get(&id.name) {
                    by_ref = sig.by_ref.clone();
                }
            }
            _ => self.expr(callee, Use::Borrow),
        }
        // A value lent to a `ref` parameter cannot also be moved by
        // another argument of the same call (`E0454`).
        let lent: Vec<&str> = args
            .iter()
            .enumerate()
            .filter(|(i, _)| by_ref.get(*i).copied().unwrap_or(false))
            .filter_map(|(_, a)| match &a.value.kind {
                ExprKind::Name(id) => Some(id.name.as_str()),
                _ => None,
            })
            .collect();
        for (i, arg) in args.iter().enumerate() {
            let borrowed = by_ref.get(i).copied().unwrap_or(false);
            if !borrowed {
                if let ExprKind::Name(id) = &arg.value.kind {
                    if lent.contains(&id.name.as_str()) {
                        self.report(
                            codes::MOVED_WHILE_BORROWED,
                            format!(
                                "`{}` is lent to a `ref` parameter of this call, so it cannot \
                                 also be moved by another argument",
                                id.name
                            ),
                            arg.value.span,
                        );
                    }
                }
            }
            self.expr(&arg.value, if borrowed { Use::Borrow } else { Use::Move });
        }
    }
}

/// A `match` pattern's bindings hide outer names and are not tracked.
fn bind_pattern(pass: &mut Pass<'_>, pattern: &Pattern) {
    match &pattern.kind {
        PatternKind::Binding(id) => pass.locals.push((id.name.clone(), None)),
        PatternKind::Constructor { args, .. } => {
            for arg in args {
                bind_pattern(pass, &arg.pattern);
            }
        }
        PatternKind::Wildcard | PatternKind::Literal(_) => {}
    }
}
