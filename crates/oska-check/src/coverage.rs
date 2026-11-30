// SPDX-License-Identifier: Apache-2.0
//! The **table of coverable lines** (ADR 0030): for each function of the
//! checked program, the file it is in and the lines that can run. Both
//! backends read this one table to count coverage, so they report the
//! same lines. [`crate::Locator::coverage_table`] builds it.
//!
//! A line is coverable when a statement starts on it, when a block's
//! value expression starts on it, or when a `match` arm that is not a
//! block starts on it. A closure's lines belong to the function that
//! contains it. A function with no such line, such as an empty one, is
//! still in the table, with no lines.

use std::ops::ControlFlow;

use oska_syntax::Span;

use crate::program::{walk, Expr, ExprKind, Function, Stmt, Visit};

/// Every function of a checked program and its coverable lines, in the
/// order of [`crate::program::Program::functions`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageTable {
    pub functions: Vec<CoverableFunction>,
}

impl CoverageTable {
    /// The entry of the function `name`, as the program keys it.
    pub fn function(&self, name: &str) -> Option<&CoverableFunction> {
        self.functions.iter().find(|f| f.name == name)
    }
}

/// One function: where it is and which lines can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverableFunction {
    /// The qualified name, as the program keys it.
    pub name: String,
    /// The file the function is declared in, as a report names it:
    /// package-relative, such as `src/util/text.osk`, or `std/json.osk`
    /// for a `std` module written in Oska.
    pub file: String,
    /// Whether the function is the toolchain's own, in a `std` module, so
    /// that a report can leave it out.
    pub std: bool,
    /// The lines of `file` that can run, counted from 1, in order, each
    /// once.
    pub lines: Vec<usize>,
}

/// The byte offsets where a coverable unit of `function` starts, in the
/// text the program's spans are offsets into.
pub(crate) fn starts(function: &Function) -> Vec<usize> {
    let mut found = Vec::new();
    let mut add = |span: Span| found.push(span.start);
    let _ = walk(&function.body, &mut |visit| {
        if let Visit::Expr(expr) = visit {
            units(expr, &mut add);
        }
        ControlFlow::<()>::Continue(())
    });
    found
}

/// The coverable units `expr` itself holds, not those of its parts.
fn units(expr: &Expr, add: &mut impl FnMut(Span)) {
    match &expr.kind {
        ExprKind::Block { stmts, value } => {
            for stmt in stmts {
                add(match stmt {
                    Stmt::Expr(e) => e.span,
                    Stmt::Let { span, .. }
                    | Stmt::Assign { span, .. }
                    | Stmt::Return { span, .. }
                    | Stmt::While { span, .. }
                    | Stmt::For { span, .. } => *span,
                    Stmt::Break(span) | Stmt::Continue(span) => *span,
                });
            }
            if let Some(value) = value {
                add(value.span);
            }
        }
        ExprKind::Match { arms, .. } => {
            for arm in arms {
                if !matches!(arm.body.kind, ExprKind::Block { .. }) {
                    add(arm.body.span);
                }
            }
        }
        _ => {}
    }
}
