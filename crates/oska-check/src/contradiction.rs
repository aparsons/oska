// SPDX-License-Identifier: Apache-2.0
//! **Contradictory `requires` clauses** (ADR 0085): under `--release`, the
//! `requires` clauses of one function that no integers can satisfy are an
//! error (`E0364`).
//!
//! No solver is used. A *place* is a name, `self`, or a field of one, of an
//! integer type. Each clause becomes a list of alternatives, each giving
//! every place it mentions the values the place may hold: a comparison of a
//! place with an integer literal narrows them, and `&&`, `||`, `!` and
//! `implies` combine them. Anything else is taken to allow every value,
//! negated or not, so the alternatives only ever allow too much, and an
//! empty list proves that no input meets the clauses.
//!
//! A call may change what a later read gives, as a `var self` method does.
//! So a call is never a place, a place named in a call (or in a block, an
//! `if`, a `match` or a `scope`) is not judged, and where any `requires`
//! clause holds one of these, no field is judged: the field may be reached
//! under another name.

use std::collections::{BTreeMap, HashMap, HashSet};

use oska_syntax::ast::{BinaryOp, Expr, ExprKind, UnaryOp};
use oska_syntax::Span;

use crate::ty::Ty;
use crate::vacuous::{children, integer, is_comparison};

/// The most alternatives kept. A clause that would pass it is left out,
/// which accepts more.
const ALTERNATIVES: usize = 64;

/// The values a place may hold: sorted, disjoint, inclusive intervals,
/// never empty.
type Values = Vec<(i128, i128)>;

/// One way to meet the clauses: the values of each place it narrows.
type Alternative = BTreeMap<String, Values>;

/// The span of the first clause of `clauses` that, with those before it,
/// no input meets.
pub fn find(clauses: &[(&Expr, Span)], types: &HashMap<Span, Ty>) -> Option<Span> {
    let mut scan = Scan::default();
    for (cond, _) in clauses {
        scan.expr(cond, false);
    }
    let solver = Solver { types, scan };
    let mut all = vec![Alternative::new()];
    for (cond, span) in clauses {
        let clause = solver.alternatives(cond, true);
        let Some(next) = both(&all, &clause) else {
            continue;
        };
        all = next;
        if all.is_empty() {
            return Some(*span);
        }
    }
    None
}

/// What the clauses hold that may change a place.
#[derive(Default)]
struct Scan {
    /// Whether any clause holds a call, a block, an `if`, a `match` or a
    /// `scope`.
    impure: bool,
    /// The names written inside one.
    touched: HashSet<String>,
}

impl Scan {
    fn expr(&mut self, expr: &Expr, inside: bool) {
        let impure = matches!(
            expr.kind,
            ExprKind::Call { .. }
                | ExprKind::Block(_)
                | ExprKind::If { .. }
                | ExprKind::Match { .. }
                | ExprKind::Scope { .. }
        );
        self.impure |= impure;
        let inside = inside || impure;
        if inside {
            match &expr.kind {
                ExprKind::Name(name) => {
                    self.touched.insert(name.name.clone());
                }
                ExprKind::SelfValue => {
                    self.touched.insert("self".to_string());
                }
                _ => {}
            }
        }
        for child in children(expr) {
            self.expr(child, inside);
        }
    }
}

struct Solver<'a> {
    types: &'a HashMap<Span, Ty>,
    scan: Scan,
}

impl Solver<'_> {
    /// The ways for `expr` to be `wanted`. Too many are replaced by the
    /// one that allows everything.
    fn alternatives(&self, expr: &Expr, wanted: bool) -> Vec<Alternative> {
        let anything = || vec![Alternative::new()];
        match &expr.kind {
            ExprKind::Bool(value) if *value == wanted => anything(),
            ExprKind::Bool(_) => Vec::new(),
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } => self.alternatives(operand, !wanted),
            ExprKind::Binary { op, lhs, rhs } => match op {
                BinaryOp::And | BinaryOp::Or | BinaryOp::Implies => {
                    // `a implies b` is `!a || b`.
                    let left = self.alternatives(lhs, wanted != (*op == BinaryOp::Implies));
                    let right = self.alternatives(rhs, wanted);
                    // `&&` wanted true needs both; `||` and `implies` need
                    // both when wanted false.
                    if (*op == BinaryOp::And) == wanted {
                        both(&left, &right).unwrap_or_else(anything)
                    } else if left.len() + right.len() <= ALTERNATIVES {
                        left.into_iter().chain(right).collect()
                    } else {
                        anything()
                    }
                }
                op if is_comparison(*op) => self.comparison(*op, lhs, rhs, wanted),
                _ => anything(),
            },
            _ => anything(),
        }
    }

    fn comparison(&self, op: BinaryOp, lhs: &Expr, rhs: &Expr, wanted: bool) -> Vec<Alternative> {
        let (place, op, constant) = match (integer(lhs), integer(rhs)) {
            (None, Some(c)) => (lhs, op, c),
            (Some(c), None) => (rhs, mirrored(op), c),
            _ => return vec![Alternative::new()],
        };
        let range = self.types.get(&place.span).and_then(Ty::integer_range);
        let (Some((min, max)), Some(name)) = (range, self.place(place)) else {
            return vec![Alternative::new()];
        };
        let op = if wanted { op } else { negated(op) };
        let values = values(op, constant, min, max);
        if values.is_empty() {
            Vec::new()
        } else {
            vec![Alternative::from([(name, values)])]
        }
    }

    /// The place `expr` reads, when nothing in the clauses may change it.
    fn place(&self, expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Name(name) => self.stable(&name.name),
            ExprKind::SelfValue => self.stable("self"),
            ExprKind::Field { base, name } if !self.scan.impure => {
                Some(format!("{}.{}", self.place(base)?, name.name))
            }
            _ => None,
        }
    }

    fn stable(&self, name: &str) -> Option<String> {
        (!self.scan.touched.contains(name)).then(|| name.to_string())
    }
}

/// `c op x` as `x op' c`.
fn mirrored(op: BinaryOp) -> BinaryOp {
    match op {
        BinaryOp::Lt => BinaryOp::Gt,
        BinaryOp::Le => BinaryOp::Ge,
        BinaryOp::Gt => BinaryOp::Lt,
        BinaryOp::Ge => BinaryOp::Le,
        other => other,
    }
}

fn negated(op: BinaryOp) -> BinaryOp {
    match op {
        BinaryOp::Eq => BinaryOp::Ne,
        BinaryOp::Ne => BinaryOp::Eq,
        BinaryOp::Lt => BinaryOp::Ge,
        BinaryOp::Le => BinaryOp::Gt,
        BinaryOp::Gt => BinaryOp::Le,
        BinaryOp::Ge => BinaryOp::Lt,
        other => other,
    }
}

/// The values `x` of `min..=max` for which `x op c` holds.
fn values(op: BinaryOp, c: i128, min: i128, max: i128) -> Values {
    let below = (min, c.saturating_sub(1));
    let above = (c.saturating_add(1), max);
    let intervals = match op {
        BinaryOp::Eq => vec![(c, c)],
        BinaryOp::Ne => vec![below, above],
        BinaryOp::Lt => vec![below],
        BinaryOp::Le => vec![(min, c)],
        BinaryOp::Gt => vec![above],
        BinaryOp::Ge => vec![(c, max)],
        _ => vec![(min, max)],
    };
    intersect(&intervals, &[(min, max)])
}

fn intersect(a: &[(i128, i128)], b: &[(i128, i128)]) -> Values {
    let mut out: Values = a
        .iter()
        .flat_map(|x| b.iter().map(move |y| (x.0.max(y.0), x.1.min(y.1))))
        .filter(|(lo, hi)| lo <= hi)
        .collect();
    out.sort_unstable();
    out
}

/// The alternatives that meet one of `a` and one of `b`, or `None` when
/// there are too many.
fn both(a: &[Alternative], b: &[Alternative]) -> Option<Vec<Alternative>> {
    let mut out = Vec::new();
    for left in a {
        'next: for right in b {
            let mut merged = left.clone();
            for (place, values) in right {
                let values = match merged.get(place) {
                    Some(held) => intersect(held, values),
                    None => values.clone(),
                };
                if values.is_empty() {
                    continue 'next;
                }
                merged.insert(place.clone(), values);
            }
            if out.len() == ALTERNATIVES {
                return None;
            }
            out.push(merged);
        }
    }
    Some(out)
}
