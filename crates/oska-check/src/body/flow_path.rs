// SPDX-License-Identifier: Apache-2.0
//! The **flow path** of a refused value (#1450): the parameter, field or
//! call of this function where it got its flag, each step, and the place it
//! is refused, as the diagnostic's related spans in that order.
//!
//! The path is read back from the refused expression through the body's
//! syntax. A step is taken only into a part whose checked type carries the
//! flag, so no step is guessed, and a call of another function ends the
//! path unless its result's type comes from what it is given. Where no
//! start is found there is no path. Messages hold names, never values.

use std::collections::{HashMap, HashSet};

use oska_syntax::ast::{
    Arg, Block, Expr, ExprKind, FnDecl, Ident, Pattern, PatternKind, Stmt, StmtKind, StrPart,
};
use oska_syntax::{Related, Span};

use crate::infer::Holders;
use crate::program::lower::{Resolution, Resolutions};
use crate::ty::Ty;

/// The syntax of the body a path stays inside.
#[derive(Clone, Copy)]
pub(super) enum Root<'a> {
    Fn(&'a FnDecl),
    Const(&'a Expr),
    Test(&'a Block),
}

/// The most bindings a path is followed back through. A longer chain has
/// no path, which also bounds the recursion.
const MAX_BINDINGS: usize = 200;

/// What the checker found out about the body's expressions.
#[derive(Default)]
pub(super) struct Facts {
    /// The expressions whose type carries the flag.
    carries: HashSet<Span>,
    /// Those whose type is itself declared to hold flagged text, so that a
    /// field of one is where the flag starts.
    holders: HashSet<Span>,
}

impl Facts {
    /// Note the solved type `ty` of the expression at `span`.
    pub(super) fn note(&mut self, span: Span, ty: &Ty, holders: &Holders) {
        if carries(ty, holders) {
            self.carries.insert(span);
        }
        if matches!(ty, Ty::Named(name, ..) if holders.untrusted.contains(name.as_str())) {
            self.holders.insert(span);
        }
    }
}

/// Whether a value of type `ty` can hold untrusted text.
fn carries(ty: &Ty, holders: &Holders) -> bool {
    match ty {
        Ty::Named(name, args, _) => {
            !ty.untrusted_names().is_empty()
                || holders.untrusted.contains(name.as_str())
                || args.iter().any(|arg| carries(arg, holders))
        }
        // A type parameter may be instantiated with untrusted text.
        Ty::Param(_) => true,
        _ => false,
    }
}

/// How a name got a value.
struct Def<'a> {
    values: Vec<&'a Expr>,
    at: Span,
    message: String,
}

/// A name the body binds.
struct Binding<'a> {
    name: &'a Ident,
    /// What to call it where the path starts at the binding itself.
    start: &'static str,
    /// Empty for a parameter.
    defs: Vec<Def<'a>>,
}

/// The body's bindings, and which one each use of a name reads.
#[derive(Default)]
struct Index<'a> {
    bindings: Vec<Binding<'a>>,
    uses: HashMap<Span, usize>,
    /// Each expression by its span, the outermost where two share one.
    exprs: HashMap<Span, &'a Expr>,
    /// The bindings in scope while the body is walked, innermost last.
    scope: Vec<usize>,
}

impl<'a> Index<'a> {
    fn bind(&mut self, name: &'a Ident, start: &'static str, def: Option<Def<'a>>) {
        self.scope.push(self.bindings.len());
        self.bindings.push(Binding {
            name,
            start,
            defs: def.into_iter().collect(),
        });
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        self.scope
            .iter()
            .rev()
            .copied()
            .find(|&i| self.bindings[i].name.name == name)
    }

    fn read(&mut self, ident: &Ident) {
        if let Some(binding) = self.lookup(&ident.name) {
            self.uses.insert(ident.span, binding);
        }
    }

    fn root(&mut self, root: Root<'a>, resolutions: &Resolutions) {
        match root {
            Root::Fn(f) => {
                for param in &f.params {
                    self.bind(&param.name, "parameter", None);
                }
                for clause in &f.requires {
                    self.expr(&clause.cond, resolutions);
                }
                for clause in &f.ensures {
                    let height = self.scope.len();
                    self.bind(&clause.binding, "result", None);
                    self.expr(&clause.cond, resolutions);
                    self.scope.truncate(height);
                }
                if let Some(body) = &f.body {
                    self.block(body, resolutions);
                }
            }
            Root::Const(value) => self.expr(value, resolutions),
            Root::Test(body) => self.block(body, resolutions),
        }
    }

    fn block(&mut self, block: &'a Block, resolutions: &Resolutions) {
        let height = self.scope.len();
        for stmt in &block.stmts {
            self.stmt(stmt, resolutions);
        }
        self.scope.truncate(height);
    }

    fn stmt(&mut self, stmt: &'a Stmt, resolutions: &Resolutions) {
        match &stmt.kind {
            StmtKind::Let { name, value, .. } => {
                self.expr(value, resolutions);
                let def = Def {
                    values: vec![value],
                    at: name.span,
                    message: format!("bound to `{}`", name.name),
                };
                self.bind(name, "declared type of", Some(def));
            }
            StmtKind::Assign { target, value } => {
                self.expr(target, resolutions);
                self.expr(value, resolutions);
                if let Some(binding) = root_name(target).and_then(|n| self.lookup(&n.name)) {
                    let name = &self.bindings[binding].name.name;
                    let message = format!("assigned to `{name}`");
                    self.bindings[binding].defs.push(Def {
                        values: vec![value],
                        at: target.span,
                        message,
                    });
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, resolutions);
                }
            }
            StmtKind::For {
                binding,
                iter,
                body,
            } => {
                self.expr(iter, resolutions);
                let height = self.scope.len();
                let def = Def {
                    values: vec![iter],
                    at: binding.span,
                    message: format!("each item is bound to `{}`", binding.name),
                };
                self.bind(binding, "loop variable", Some(def));
                self.block(body, resolutions);
                self.scope.truncate(height);
            }
            StmtKind::While { cond, body } => {
                self.expr(cond, resolutions);
                self.block(body, resolutions);
            }
            StmtKind::Expr(expr) => self.expr(expr, resolutions),
            StmtKind::Break | StmtKind::Continue | StmtKind::Error { .. } => {}
        }
    }

    fn expr(&mut self, expr: &'a Expr, resolutions: &Resolutions) {
        self.exprs.entry(expr.span).or_insert(expr);
        match &expr.kind {
            ExprKind::Name(ident) => self.read(ident),
            ExprKind::Str(parts) => {
                for part in parts {
                    if let StrPart::Hole { path, .. } = part {
                        if let Some(first) = path.first() {
                            self.read(first);
                        }
                    }
                }
            }
            ExprKind::Field { base, .. } => self.expr(base, resolutions),
            ExprKind::Call { callee, args } => {
                self.expr(callee, resolutions);
                for arg in args {
                    self.expr(&arg.value, resolutions);
                }
                self.mutation(expr, callee, args, resolutions);
            }
            ExprKind::Unary { operand, .. } | ExprKind::Try(operand) => {
                self.expr(operand, resolutions);
            }
            ExprKind::Binary { lhs, rhs, .. } => {
                self.expr(lhs, resolutions);
                self.expr(rhs, resolutions);
            }
            ExprKind::Range { start, end } => {
                self.expr(start, resolutions);
                self.expr(end, resolutions);
            }
            ExprKind::List(items) => {
                for item in items {
                    self.expr(item, resolutions);
                }
            }
            ExprKind::Closure { params, body } => {
                let height = self.scope.len();
                for param in params {
                    self.bind(&param.name, "closure parameter", None);
                }
                self.expr(body, resolutions);
                self.scope.truncate(height);
            }
            ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => {
                self.expr(cond, resolutions);
                self.block(then_block, resolutions);
                if let Some(other) = else_branch {
                    self.expr(other, resolutions);
                }
            }
            ExprKind::Block(block) => self.block(block, resolutions),
            ExprKind::Scope { sched, body, .. } => {
                if let Some(sched) = sched {
                    self.expr(sched, resolutions);
                }
                self.block(body, resolutions);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee, resolutions);
                for arm in arms {
                    let height = self.scope.len();
                    self.pattern(&arm.pattern, scrutinee);
                    if let Some(guard) = &arm.guard {
                        self.expr(guard, resolutions);
                    }
                    self.expr(&arm.body, resolutions);
                    self.scope.truncate(height);
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::SinkStr { .. }
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::SelfValue
            | ExprKind::Error => {}
        }
    }

    /// A call of a mutating method, such as `xs.push(x)`, gives the local
    /// it is called on a value too.
    fn mutation(
        &mut self,
        call: &'a Expr,
        callee: &'a Expr,
        args: &'a [Arg],
        resolutions: &Resolutions,
    ) {
        let ExprKind::Field { base, name } = &callee.kind else {
            return;
        };
        if !matches!(
            resolutions.get(&call.span),
            Some(Resolution::MutatingMethod(_))
        ) {
            return;
        }
        if let Some(binding) = root_name(base).and_then(|n| self.lookup(&n.name)) {
            let local = &self.bindings[binding].name.name;
            let message = format!("added to `{local}` by `{}`", name.name);
            self.bindings[binding].defs.push(Def {
                values: args.iter().map(|a| &a.value).collect(),
                at: call.span,
                message,
            });
        }
    }

    /// Bind the names of `pattern`, matched against `scrutinee`. A name
    /// that is a variant, such as `None`, binds a local nothing reads.
    fn pattern(&mut self, pattern: &'a Pattern, scrutinee: &'a Expr) {
        match &pattern.kind {
            PatternKind::Binding(name) => {
                let def = Def {
                    values: vec![scrutinee],
                    at: name.span,
                    message: format!("matched into `{}`", name.name),
                };
                self.bind(name, "pattern binding", Some(def));
            }
            PatternKind::Constructor { args, .. } => {
                for arg in args {
                    self.pattern(&arg.pattern, scrutinee);
                }
            }
            PatternKind::Wildcard | PatternKind::Literal(_) => {}
        }
    }
}

/// The name a place such as `a` or `a.b.c` starts with.
fn root_name(expr: &Expr) -> Option<&Ident> {
    match &expr.kind {
        ExprKind::Name(ident) => Some(ident),
        ExprKind::Field { base, .. } => root_name(base),
        _ => None,
    }
}

/// The last expression of `block`, which is its value.
fn tail(block: &Block) -> Option<&Expr> {
    match &block.stmts.last()?.kind {
        StmtKind::Expr(expr) => Some(expr),
        _ => None,
    }
}

fn step(message: impl Into<String>, span: Span) -> Related {
    Related {
        message: message.into(),
        span,
        location: None,
    }
}

fn source(what: &str, name: &str, span: Span) -> Vec<Related> {
    vec![step(format!("untrusted from {what} `{name}`"), span)]
}

fn then(mut path: Vec<Related>, message: impl Into<String>, span: Span) -> Vec<Related> {
    path.push(step(message, span));
    path
}

/// One body's flow paths.
pub(super) struct Paths<'a, 'f> {
    index: Index<'a>,
    facts: &'f Facts,
    /// For a call whose result's type comes from what it is given: the
    /// spans of the receiver and arguments it comes from.
    inputs: &'f HashMap<Span, Vec<Span>>,
}

impl<'a, 'f> Paths<'a, 'f> {
    pub(super) fn new(
        root: Root<'a>,
        facts: &'f Facts,
        inputs: &'f HashMap<Span, Vec<Span>>,
        resolutions: &Resolutions,
    ) -> Self {
        let mut index = Index::default();
        index.root(root, resolutions);
        Paths {
            index,
            facts,
            inputs,
        }
    }

    /// The path of the value refused at `sink`, ending there; empty when
    /// no start is found.
    pub(super) fn to(&self, sink: Span) -> Vec<Related> {
        let Some(&expr) = self.index.exprs.get(&sink) else {
            return Vec::new();
        };
        match self.trace(expr, &mut HashSet::new()) {
            Some(path) => then(path, "refused here", sink),
            None => Vec::new(),
        }
    }

    /// The path up to `expr`, if it carries the flag and a start is found.
    /// `seen` holds the bindings followed so far: each is followed once,
    /// which ends cycles and bounds the work.
    fn trace(&self, expr: &'a Expr, seen: &mut HashSet<usize>) -> Option<Vec<Related>> {
        if !self.facts.carries.contains(&expr.span) {
            return None;
        }
        match &expr.kind {
            ExprKind::Name(ident) => self.binding(ident, expr.span, seen),
            ExprKind::SelfValue => Some(vec![step("untrusted from `self`", expr.span)]),
            ExprKind::Field { base, name } => {
                let from_base = (!self.facts.holders.contains(&base.span))
                    .then(|| self.trace(base, seen))
                    .flatten();
                Some(match from_base {
                    Some(path) => then(path, format!("the field `{}`", name.name), expr.span),
                    None => source("the field", &name.name, expr.span),
                })
            }
            ExprKind::Call { callee, args } => Some(self.call(expr, callee, args, seen)),
            ExprKind::Str(parts) => parts.iter().find_map(|part| match part {
                StrPart::Hole { path, .. } => self.hole(path, seen),
                StrPart::Text { .. } => None,
            }),
            ExprKind::Unary { operand, .. } => self.trace(operand, seen),
            ExprKind::Binary { op, lhs, rhs } => {
                let path = self.trace(lhs, seen).or_else(|| self.trace(rhs, seen))?;
                Some(then(path, format!("through `{}`", op.text()), expr.span))
            }
            ExprKind::Try(operand) => {
                let path = self.trace(operand, seen)?;
                Some(then(path, "taken by `?`", expr.span))
            }
            ExprKind::List(items) => {
                let path = items.iter().find_map(|item| self.trace(item, seen))?;
                Some(then(path, "an item of this list", expr.span))
            }
            ExprKind::If {
                then_block,
                else_branch,
                ..
            } => self.branch(then_block, seen).or_else(|| {
                let other = else_branch.as_deref()?;
                match &other.kind {
                    ExprKind::Block(block) => self.branch(block, seen),
                    _ => self.trace(other, seen),
                }
            }),
            ExprKind::Block(block) | ExprKind::Scope { body: block, .. } => {
                self.trace(tail(block)?, seen)
            }
            ExprKind::Match { arms, .. } => arms.iter().find_map(|arm| {
                let path = self.trace(&arm.body, seen)?;
                Some(then(path, "the value of this `match` arm", arm.body.span))
            }),
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::SinkStr { .. }
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Range { .. }
            | ExprKind::Closure { .. }
            | ExprKind::Error => None,
        }
    }

    /// The path through the value of one branch of an `if`.
    fn branch(&self, block: &'a Block, seen: &mut HashSet<usize>) -> Option<Vec<Related>> {
        let value = tail(block)?;
        let path = self.trace(value, seen)?;
        Some(then(path, "the value of this `if` branch", value.span))
    }

    /// The path up to the use of `ident` at `at`.
    fn binding(&self, ident: &Ident, at: Span, seen: &mut HashSet<usize>) -> Option<Vec<Related>> {
        let id = *self.index.uses.get(&ident.span)?;
        if seen.len() >= MAX_BINDINGS || !seen.insert(id) {
            return None;
        }
        let binding = &self.index.bindings[id];
        let name = &binding.name.name;
        if binding.defs.is_empty() {
            let what = format!("the {}", binding.start);
            return Some(source(&what, name, binding.name.span));
        }
        // What the name got before this use first, then the rest, which a
        // loop may bring round to it.
        let (before, after): (Vec<_>, Vec<_>) =
            binding.defs.iter().partition(|def| def.at.start < at.start);
        before.into_iter().chain(after).find_map(|def| {
            let path = def.values.iter().find_map(|v| self.trace(v, seen))?;
            Some(then(path, def.message.clone(), def.at))
        })
    }

    /// The path up to an interpolation hole, `{name}` or `{name.field}`.
    fn hole(&self, path: &[Ident], seen: &mut HashSet<usize>) -> Option<Vec<Related>> {
        let (first, fields) = path.split_first()?;
        let mut span = first.span;
        let whole = Span {
            start: first.span.start,
            end: path.last()?.span.end,
        };
        if !self.facts.carries.contains(&whole) {
            return None;
        }
        let mut steps = match self.facts.carries.contains(&span) {
            true if first.name == "self" => Some(vec![step("untrusted from `self`", span)]),
            true => self.binding(first, span, seen),
            false => None,
        };
        for field in fields {
            let base = span;
            span.end = field.span.end;
            if !self.facts.carries.contains(&span) {
                steps = None;
                continue;
            }
            let from_base = steps.filter(|_| !self.facts.holders.contains(&base));
            steps = Some(match from_base {
                Some(path) => then(path, format!("the field `{}`", field.name), span),
                None => source("the field", &field.name, span),
            });
        }
        Some(then(steps?, "interpolated into a string", whole))
    }

    /// The path up to the call `expr`: through what it is given when its
    /// result's type comes from that, else starting at the call.
    fn call(
        &self,
        expr: &'a Expr,
        callee: &'a Expr,
        args: &'a [Arg],
        seen: &mut HashSet<usize>,
    ) -> Vec<Related> {
        let (receiver, name) = match &callee.kind {
            ExprKind::Field { base, name } => (Some(&**base), Some(&name.name)),
            ExprKind::Name(ident) => (None, Some(&ident.name)),
            _ => (None, None),
        };
        let path = self.inputs.get(&expr.span).and_then(|inputs| {
            receiver
                .into_iter()
                .chain(args.iter().map(|a| &a.value))
                .filter(|value| inputs.contains(&value.span))
                .find_map(|value| self.trace(value, seen))
        });
        match (path, name) {
            (Some(path), Some(name)) => then(path, format!("through `{name}`"), expr.span),
            (Some(path), None) => then(path, "through this call", expr.span),
            (None, Some(name)) => source("this call of", name, expr.span),
            (None, None) => vec![step("untrusted from this call", expr.span)],
        }
    }
}
