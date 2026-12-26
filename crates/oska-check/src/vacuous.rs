// SPDX-License-Identifier: Apache-2.0
//! **Vacuous contracts** (ADR 0085): under `--release`, a `requires` or
//! `ensures` clause that looks like a promise and says nothing is an
//! error. Three kinds are judged for each clause, at most one diagnostic
//! each, in this order:
//!
//! - the clause is constant `true` or `false` (`E0361`);
//! - it compares a value with itself (`E0362`), unless the value is or
//!   holds a `Float`, since a NaN is not equal to itself;
//! - it is an `ensures` that never uses the result (`E0363`), unless the
//!   result type is `()`, which holds nothing to promise.
//!
//! Then the `requires` clauses not reported are judged together for a
//! contradiction (`contradiction.rs`, `E0364`).
//!
//! A comparison with a call on either side is never of a value with itself:
//! the call may mutate (a `var self` method, `List.pop`).
//!
//! The rule is syntactic and uses no solver. It reads the body checker's
//! types only for the `Float` exception, and accepts a comparison whose
//! type it does not know, or that may be a `Float` in some instance.

use std::collections::{HashMap, HashSet};

use oska_syntax::ast::{
    BinaryOp, Block, Expr, ExprKind, FnDecl, Item, ItemKind, Module, StmtKind, StrPart, TypeKind,
    UnaryOp,
};
use oska_syntax::{Diagnostic, Span};

use crate::codes;
use crate::contradiction;
use crate::items::Items;
use crate::ty::{self, Ty};
use crate::unused_authority;

/// Report every vacuous contract clause in `module`. `types` is the type
/// of each expression, as the body checker solved it.
pub fn module(
    module: &Module,
    items: &Items,
    types: &HashMap<Span, Ty>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut judge = Judge {
        items,
        types,
        diagnostics,
    };
    for item in &module.items {
        judge.item(item);
    }
}

#[derive(Clone, Copy)]
enum Clause {
    Requires,
    Ensures,
}

impl Clause {
    fn keyword(self) -> &'static str {
        match self {
            Clause::Requires => "requires",
            Clause::Ensures => "ensures",
        }
    }
}

struct Judge<'a> {
    items: &'a Items,
    types: &'a HashMap<Span, Ty>,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl Judge<'_> {
    fn item(&mut self, item: &Item) {
        match &item.kind {
            ItemKind::Fn(f) => self.function(f),
            ItemKind::Impl(imp) => imp.methods.iter().for_each(|m| self.item(m)),
            ItemKind::Trait(t) => t.methods.iter().for_each(|m| self.item(m)),
            ItemKind::Const(_)
            | ItemKind::Test(_)
            | ItemKind::Use(_)
            | ItemKind::Struct(_)
            | ItemKind::Enum(_)
            | ItemKind::Error => {}
        }
    }

    fn function(&mut self, f: &FnDecl) {
        let mut open = Vec::new();
        for r in &f.requires {
            if !self.clause(Clause::Requires, &r.cond, r.span) {
                open.push((&r.cond, r.span));
            }
        }
        self.contradiction(&open);
        let unit = f
            .return_type
            .as_ref()
            .is_none_or(|t| matches!(t.kind, TypeKind::Unit));
        for e in &f.ensures {
            if self.clause(Clause::Ensures, &e.cond, e.span) || unit {
                continue;
            }
            let result = &e.binding.name;
            if !unused_authority::reads(&e.cond, result) {
                let what = if result == "_" {
                    "the result".to_string()
                } else {
                    format!("the result `{result}`")
                };
                self.diagnostics.push(Diagnostic::new(
                    codes::ENSURES_IGNORES_RESULT,
                    format!(
                        "vacuous contract: this `ensures` clause never uses {what}, so it \
                         promises nothing about it; state something about the result, or move \
                         a condition on the inputs to `requires`"
                    ),
                    e.span,
                ));
            }
        }
    }

    fn contradiction(&mut self, clauses: &[(&Expr, Span)]) {
        let Some(span) = contradiction::find(clauses, self.types) else {
            return;
        };
        self.diagnostics.push(Diagnostic::new(
            codes::CONTRADICTORY_REQUIRES,
            "vacuous contract: no input meets the `requires` clauses up to this one, so no \
             call can meet them; change or remove one of the comparisons"
                .to_string(),
            span,
        ));
    }

    /// Judge one clause as a constant or a self-comparison. Returns whether
    /// it was reported.
    fn clause(&mut self, clause: Clause, cond: &Expr, span: Span) -> bool {
        if let Some(value) = constant(cond) {
            let meaning = match (value, clause) {
                (true, _) => "it says nothing",
                (false, Clause::Requires) => "no call can meet it",
                (false, Clause::Ensures) => "no result can meet it",
            };
            let keyword = clause.keyword();
            self.diagnostics.push(Diagnostic::new(
                codes::CONSTANT_CONTRACT,
                format!(
                    "vacuous contract: this `{keyword}` clause is always `{value}`, so \
                     {meaning}; write a condition that depends on a value, or remove the clause"
                ),
                span,
            ));
            return true;
        }
        let Some((op, at)) = self.self_comparison(cond) else {
            return false;
        };
        let value = matches!(op, BinaryOp::Eq | BinaryOp::Le | BinaryOp::Ge);
        self.diagnostics.push(Diagnostic::new(
            codes::SELF_COMPARISON_CONTRACT,
            format!(
                "vacuous contract: this `{}` compares a value with itself, so it is always \
                 `{value}`; compare the value with a different one, or remove the comparison",
                op.text()
            ),
            at,
        ));
        true
    }

    /// The first comparison of a value with itself in `expr`.
    fn self_comparison(&self, expr: &Expr) -> Option<(BinaryOp, Span)> {
        if let ExprKind::Binary { op, lhs, rhs } = &expr.kind {
            if is_comparison(*op) && same(lhs, rhs) && !self.may_hold_float(lhs) {
                return Some((*op, expr.span));
            }
        }
        children(expr)
            .into_iter()
            .find_map(|child| self.self_comparison(child))
    }

    /// Whether the value of `expr` is or holds a `Float`, or may.
    fn may_hold_float(&self, expr: &Expr) -> bool {
        self.types
            .get(&expr.span)
            .is_none_or(|ty| self.holds_float(ty, false, &mut HashSet::new()))
    }

    /// `declared` says `ty` is a field's declared type, whose type
    /// parameters are the type arguments of the value, judged with them.
    /// Elsewhere a type parameter may be a `Float`.
    fn holds_float(&self, ty: &Ty, declared: bool, seen: &mut HashSet<String>) -> bool {
        match ty {
            Ty::Named(name, args, _) => {
                if name.as_str() == ty::FLOAT
                    || args.iter().any(|a| self.holds_float(a, declared, seen))
                {
                    return true;
                }
                if !seen.insert(name.to_string()) {
                    return false;
                }
                let structs = self.items.structs.get(name.as_str());
                let enums = self.items.enums.get(name.as_str());
                structs
                    .map(|s| &s.fields)
                    .into_iter()
                    .chain(
                        enums
                            .into_iter()
                            .flat_map(|e| e.variants.iter().map(|v| &v.1)),
                    )
                    .flat_map(|info| info.fields.iter().map(|(_, field)| field))
                    .any(|field| self.holds_float(field, true, seen))
            }
            Ty::Unit | Ty::Fn { .. } => false,
            Ty::Param(_) => !declared,
            Ty::Var(_) | Ty::Never | Ty::Error => true,
        }
    }
}

pub(crate) fn is_comparison(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
    )
}

/// The value `expr` has whatever its names hold, when its literals and
/// `!`, `&&`, `||` and `implies` alone decide it.
fn constant(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::Bool(value) => Some(*value),
        ExprKind::Unary {
            op: UnaryOp::Not,
            operand,
        } => constant(operand).map(|v| !v),
        ExprKind::Binary { op, lhs, rhs } => {
            let (left, right) = (constant(lhs), constant(rhs));
            match op {
                BinaryOp::And => match (left, right) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                },
                BinaryOp::Or => match (left, right) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                },
                BinaryOp::Implies => match (left, right) {
                    (Some(false), _) | (_, Some(true)) => Some(true),
                    (Some(true), Some(false)) => Some(false),
                    _ => None,
                },
                BinaryOp::Eq => compare(lhs, rhs).map(|o| o.is_eq()),
                BinaryOp::Ne => compare(lhs, rhs).map(|o| o.is_ne()),
                BinaryOp::Lt => compare(lhs, rhs).map(|o| o.is_lt()),
                BinaryOp::Le => compare(lhs, rhs).map(|o| o.is_le()),
                BinaryOp::Gt => compare(lhs, rhs).map(|o| o.is_gt()),
                BinaryOp::Ge => compare(lhs, rhs).map(|o| o.is_ge()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// How two constants compare: two integer literals, two string literals
/// with no hole, `()` with `()`, or two constant conditions.
fn compare(lhs: &Expr, rhs: &Expr) -> Option<std::cmp::Ordering> {
    if let (Some(a), Some(b)) = (integer(lhs), integer(rhs)) {
        return Some(a.cmp(&b));
    }
    if let (Some(a), Some(b)) = (string(lhs), string(rhs)) {
        return Some(a.cmp(&b));
    }
    if matches!((&lhs.kind, &rhs.kind), (ExprKind::Unit, ExprKind::Unit)) {
        return Some(std::cmp::Ordering::Equal);
    }
    Some(constant(lhs)?.cmp(&constant(rhs)?))
}

/// The value of an integer literal, negated or not.
pub(crate) fn integer(expr: &Expr) -> Option<i128> {
    match &expr.kind {
        ExprKind::Int(text) => text.replace('_', "").parse().ok(),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } => integer(operand)?.checked_neg(),
        _ => None,
    }
}

/// The value of a string literal with no hole.
fn string(expr: &Expr) -> Option<String> {
    let ExprKind::Str(parts) = &expr.kind else {
        return None;
    };
    parts
        .iter()
        .map(|part| match part {
            StrPart::Text { value, .. } => Some(value.as_str()),
            StrPart::Hole { .. } => None,
        })
        .collect()
}

/// Whether `a` and `b` are written as the same value. A form not listed
/// here is taken to differ. A call is not listed: a method may mutate its
/// receiver, so the same call may give another value.
fn same(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Int(x), ExprKind::Int(y)) => x.replace('_', "") == y.replace('_', ""),
        (ExprKind::Bool(x), ExprKind::Bool(y)) => x == y,
        (ExprKind::Unit, ExprKind::Unit) | (ExprKind::SelfValue, ExprKind::SelfValue) => true,
        (ExprKind::Name(x), ExprKind::Name(y)) => x.name == y.name,
        (ExprKind::Str(x), ExprKind::Str(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_part(x, y))
        }
        (
            ExprKind::Field { base, name },
            ExprKind::Field {
                base: other,
                name: field,
            },
        ) => name.name == field.name && same(base, other),
        (
            ExprKind::Unary { op, operand },
            ExprKind::Unary {
                op: other,
                operand: value,
            },
        ) => op == other && same(operand, value),
        (
            ExprKind::Binary { op, lhs, rhs },
            ExprKind::Binary {
                op: other,
                lhs: left,
                rhs: right,
            },
        ) => op == other && same(lhs, left) && same(rhs, right),
        (ExprKind::Try(x), ExprKind::Try(y)) => same(x, y),
        (
            ExprKind::Range { start, end },
            ExprKind::Range {
                start: from,
                end: to,
            },
        ) => same(start, from) && same(end, to),
        (ExprKind::List(x), ExprKind::List(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        _ => false,
    }
}

fn same_part(a: &StrPart, b: &StrPart) -> bool {
    match (a, b) {
        (StrPart::Text { value: x, .. }, StrPart::Text { value: y, .. }) => x == y,
        (StrPart::Hole { path: x, .. }, StrPart::Hole { path: y, .. }) => {
            x.iter().map(|i| &i.name).eq(y.iter().map(|i| &i.name))
        }
        _ => false,
    }
}

/// The expressions written directly inside `expr`.
pub(crate) fn children(expr: &Expr) -> Vec<&Expr> {
    fn block<'a>(b: &'a Block, out: &mut Vec<&'a Expr>) {
        for stmt in &b.stmts {
            match &stmt.kind {
                StmtKind::Let { value, .. } => out.push(value),
                StmtKind::Assign { target, value } => out.extend([target, value]),
                StmtKind::Return(value) => out.extend(value),
                StmtKind::For { iter, body, .. } => {
                    out.push(iter);
                    block(body, out);
                }
                StmtKind::While { cond, body } => {
                    out.push(cond);
                    block(body, out);
                }
                StmtKind::Expr(e) => out.push(e),
                StmtKind::Break | StmtKind::Continue | StmtKind::Error { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::SinkStr { .. }
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Name(_)
        | ExprKind::SelfValue
        | ExprKind::Error => {}
        ExprKind::Field { base, .. } => out.push(&**base),
        ExprKind::Call { callee, args } => {
            out.push(callee);
            out.extend(args.iter().map(|a| &a.value));
        }
        ExprKind::Unary { operand, .. } => out.push(operand),
        ExprKind::Binary { lhs, rhs, .. } => out.extend([&**lhs, &**rhs]),
        ExprKind::Try(inner) => out.push(inner),
        ExprKind::Range { start, end } => out.extend([&**start, &**end]),
        ExprKind::List(items) => out.extend(items),
        ExprKind::Closure { body, .. } => out.push(body),
        ExprKind::If {
            cond,
            then_block,
            else_branch,
        } => {
            out.push(cond);
            block(then_block, &mut out);
            out.extend(else_branch.as_deref());
        }
        ExprKind::Block(b) => block(b, &mut out),
        ExprKind::Scope { sched, body, .. } => {
            out.extend(sched.as_deref());
            block(body, &mut out);
        }
        ExprKind::Match { scrutinee, arms } => {
            out.push(scrutinee);
            for arm in arms {
                out.extend(&arm.guard);
                out.push(&arm.body);
            }
        }
    }
    out
}
