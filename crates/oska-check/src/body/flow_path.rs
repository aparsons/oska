// SPDX-License-Identifier: Apache-2.0
//! The **flow path** of a refused value (#1450, #1451, #1452): the
//! parameter, field or call of this function where it got its flag, each
//! step, and the place it is refused, as the diagnostic's related spans in
//! that order. The flag is trust, a classification at the level refused or
//! above, or secrecy.
//!
//! The path is read back from the refused expression through the body's
//! syntax. A name is followed only to the definitions and mutations that
//! can reach that use of it, in the order the body runs. A step is taken only into a part whose checked type carries the
//! flag, so no step is guessed, and a call of another function ends the
//! path unless its result's type comes from what it is given. A path is
//! exact or absent: where no start is found, or more than one source could
//! apply and the syntax does not say which, there is none. Messages hold
//! names, never values.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use oska_syntax::ast::{
    Arg, BinaryOp, Block, Expr, ExprKind, FnDecl, Ident, Pattern, PatternKind, Stmt, StmtKind,
    StrPart,
};
use oska_syntax::{Related, Span};

use crate::infer::Holders;
use crate::program::lower::{Resolution, Resolutions};
use crate::program::Callee;
use crate::ty::{self, Class, Ty};

/// The flag a path follows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Flag {
    Untrusted,
    /// Classified at this level or higher.
    Classified(Class),
    /// A `Secret`, or a value that holds one.
    Secret,
}

/// The level `class` has to reach to carry `Classified(level)`.
fn reaches(class: Class, level: Class) -> bool {
    class.level().unwrap_or(0) >= level.level().unwrap_or(0)
}

/// The classification levels a call's declaration writes, which come from
/// the declaration and not from what the call is given.
#[derive(Default)]
pub(super) struct Declared {
    /// The highest level written in the result.
    pub(super) result: Class,
    /// Each argument whose parameter writes a level, with the highest.
    pub(super) args: Vec<(Span, Class)>,
    /// Whether a `Secret` is written in the result.
    pub(super) secret_result: bool,
    /// The arguments whose parameter writes a `Secret`.
    pub(super) secret_args: Vec<Span>,
}

/// What the checker found out about the body's calls and field reads.
#[derive(Default)]
pub(super) struct Calls {
    /// For a call whose result's type comes from what it is given: the
    /// spans of the receiver and arguments it comes from.
    pub(super) result_sources: HashMap<Span, Vec<Span>>,
    /// The calls of `Declassify.lower`, which write the result's level.
    pub(super) lowered: HashSet<Span>,
    pub(super) declared: HashMap<Span, Declared>,
    /// The declared type of each field read, by the field name's span.
    pub(super) fields: HashMap<Span, Ty>,
}

/// The syntax of the body a path stays inside.
#[derive(Clone, Copy)]
pub(super) enum Root<'a> {
    Fn(&'a FnDecl),
    Const(&'a Expr),
    Test(&'a Block),
}

/// The most definitions a path is followed back through. A longer chain
/// has no path, which also bounds the recursion.
const MAX_DEFS: usize = 200;

/// The most loops inside one another that are followed. Each may be walked
/// twice, so a body nested deeper has no paths.
const MAX_LOOP_DEPTH: usize = 8;

/// What the checker found out about the body's expressions.
pub(super) struct Facts {
    flag: Flag,
    /// The expressions whose type carries the flag.
    carries: HashSet<Span>,
    /// Those holding a function whose result carries the flag.
    yields: HashSet<Span>,
}

impl Facts {
    pub(super) fn new(flag: Flag) -> Facts {
        Facts {
            flag,
            carries: HashSet::new(),
            yields: HashSet::new(),
        }
    }

    /// Note the solved type `ty` of the expression at `span`, where
    /// `holds` says whether a type holds a `Secret`.
    pub(super) fn note_secret(&mut self, span: Span, ty: &Ty, holds: &dyn Fn(&Ty) -> bool) {
        if holds(ty) {
            self.carries.insert(span);
        }
        if yields_secret(ty, holds) {
            self.yields.insert(span);
        }
    }

    /// Note the solved type `ty` of the expression at `span`.
    pub(super) fn note(&mut self, span: Span, ty: &Ty, holders: &Holders) {
        if carries(ty, holders, self.flag) {
            self.carries.insert(span);
        }
        if yields(ty, holders, self.flag) {
            self.yields.insert(span);
        }
    }
}

/// Whether a type named `name` is itself declared to hold flagged text.
fn held(name: &str, holders: &Holders, flag: Flag) -> bool {
    match flag {
        Flag::Untrusted => holders.untrusted.contains(name),
        Flag::Classified(level) => holders.class.get(name).is_some_and(|c| reaches(*c, level)),
        // Secrecy is noted by `Facts::note_secret`.
        Flag::Secret => false,
    }
}

/// Whether the type `ty` is written with a `Secret` in it.
pub(super) fn names_secret(ty: &Ty) -> bool {
    matches!(ty, Ty::Named(name, args, _) if name == ty::SECRET || args.iter().any(names_secret))
}

/// Whether `ty` is, or is given, a function whose result holds a `Secret`.
fn yields_secret(ty: &Ty, holds: &dyn Fn(&Ty) -> bool) -> bool {
    match ty {
        Ty::Fn { ret, .. } => holds(ret) || yields_secret(ret, holds),
        Ty::Named(_, args, _) => args.iter().any(|arg| yields_secret(arg, holds)),
        _ => false,
    }
}

/// Whether the type `ty` writes the flag itself.
fn writes(ty: &Ty, flag: Flag) -> bool {
    match flag {
        Flag::Untrusted => !ty.untrusted_names().is_empty(),
        Flag::Classified(level) => ty.classes().iter().any(|c| reaches(*c, level)),
        Flag::Secret => names_secret(ty),
    }
}

/// Whether a value of type `ty` can hold text with the flag.
fn carries(ty: &Ty, holders: &Holders, flag: Flag) -> bool {
    match ty {
        Ty::Named(name, args, _) => {
            writes(ty, flag)
                || held(name, holders, flag)
                || args.iter().any(|arg| carries(arg, holders, flag))
        }
        // A type parameter may be instantiated with untrusted text.
        Ty::Param(_) => flag == Flag::Untrusted,
        _ => false,
    }
}

/// Whether `ty` is, or is given, a function whose result carries the flag.
fn yields(ty: &Ty, holders: &Holders, flag: Flag) -> bool {
    match ty {
        Ty::Fn { ret, .. } => carries(ret, holders, flag) || yields(ret, holders, flag),
        Ty::Named(_, args, _) => args.iter().any(|arg| yields(arg, holders, flag)),
        _ => false,
    }
}

/// How a name got a value.
enum Def<'a> {
    /// A parameter, or another name with no value in the body.
    Start,
    /// A declared mutating method is called on it or a part of it, so it
    /// may hold anything.
    Overwrite,
    Value(Value<'a>),
}

struct Value<'a> {
    values: Vec<&'a Expr>,
    at: Span,
    message: String,
    /// An assignment to a field, which replaces only part of the value.
    partial: bool,
    /// The arguments of a mutating method, which may also write what a
    /// function among them returns.
    mutation: bool,
    /// A `let` with a written type, which may itself give the flag.
    annotated: bool,
}

/// A name the body binds.
struct Binding<'a> {
    name: &'a Ident,
    /// What to call it where the path starts at the binding itself.
    start: &'static str,
}

/// The definitions of one binding at one point of the body.
#[derive(Clone, Default, PartialEq)]
struct Reach {
    /// Those that may have given what it holds here.
    live: BTreeSet<usize>,
    /// Those a later assignment may have replaced on the way here.
    killed: BTreeSet<usize>,
}

impl Reach {
    fn add(&mut self, other: &Reach) {
        self.live.extend(&other.live);
        self.killed.extend(&other.killed);
    }
}

/// Each binding's definitions at one point, or `None` where no run of the
/// body gets there.
type State = Option<BTreeMap<usize, Reach>>;

/// The state where two ways through the body meet.
fn join(a: State, b: State) -> State {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            for (binding, reach) in b {
                a.entry(binding).or_default().add(&reach);
            }
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

/// The states that leave a loop's body early.
#[derive(Default)]
struct Jumps {
    breaks: State,
    continues: State,
}

/// The body's bindings, and which definitions each use of a name reads.
#[derive(Default)]
struct Index<'a> {
    bindings: Vec<Binding<'a>>,
    defs: Vec<Def<'a>>,
    /// Each binding by its name's span, and each definition by where it
    /// is, so that a loop walked again adds none.
    binding_at: HashMap<Span, usize>,
    def_at: HashMap<Span, usize>,
    /// The binding each use of a name reads, and what reaches it.
    uses: HashMap<Span, (usize, Reach)>,
    /// Each expression by its span, the outermost where two share one.
    exprs: HashMap<Span, &'a Expr>,
    /// The bindings in scope while the body is walked, innermost last.
    scope: Vec<usize>,
    /// What reaches the point the walk is at.
    state: State,
    /// The loops around that point, innermost last.
    loops: Vec<Jumps>,
    /// Loops were nested too deep to follow, so there are no paths.
    too_deep: bool,
    /// The path of each interpolation hole, by the hole's span.
    holes: HashMap<Span, &'a [Ident]>,
    /// The values written into `self` or a part of it.
    self_writes: Vec<&'a Expr>,
    /// Those among them given to a mutating method.
    self_mutations: Vec<&'a Expr>,
    /// A declared mutating method is called on `self` or a part of it.
    self_overwritten: bool,
}

impl<'a> Index<'a> {
    /// The definition at `at`, made by `def` the first time.
    fn def(&mut self, at: Span, def: impl FnOnce() -> Def<'a>) -> usize {
        *self.def_at.entry(at).or_insert_with(|| {
            self.defs.push(def());
            self.defs.len() - 1
        })
    }

    /// Bring `name` into scope, holding what `def`, at `at`, gives it.
    fn bind(&mut self, name: &'a Ident, start: &'static str, at: Span, def: Def<'a>) {
        let binding = *self.binding_at.entry(name.span).or_insert_with(|| {
            self.bindings.push(Binding { name, start });
            self.bindings.len() - 1
        });
        let def = self.def(at, || def);
        self.scope.push(binding);
        if let Some(state) = &mut self.state {
            let reach = Reach {
                live: BTreeSet::from([def]),
                killed: BTreeSet::new(),
            };
            state.insert(binding, reach);
        }
    }

    /// Give `binding` what `def`, at `at`, gives it, replacing what it
    /// held when `replaces`.
    fn give(&mut self, binding: usize, at: Span, replaces: bool, def: impl FnOnce() -> Def<'a>) {
        let def = self.def(at, def);
        if let Some(state) = &mut self.state {
            let reach = state.entry(binding).or_default();
            if replaces {
                reach.killed.append(&mut reach.live);
            }
            reach.live.insert(def);
        }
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
            let reach = self.state.as_ref().and_then(|s| s.get(&binding));
            let (_, seen) = self
                .uses
                .entry(ident.span)
                .or_insert_with(|| (binding, Reach::default()));
            if let Some(reach) = reach {
                seen.add(reach);
            }
        }
    }

    /// Walk what may or may not run.
    fn maybe(&mut self, walk: impl FnOnce(&mut Self)) {
        let before = self.state.clone();
        walk(self);
        self.state = join(before, self.state.take());
    }

    /// Walk a loop until what reaches its start stops growing. `cond` is a
    /// `while` condition, and `each` a `for` binding and what it is over.
    fn repeat(
        &mut self,
        cond: Option<&'a Expr>,
        each: Option<(&'a Ident, &'a Expr)>,
        body: &'a Block,
        resolutions: &Resolutions,
    ) {
        let too_deep = self.loops.len() >= MAX_LOOP_DEPTH;
        self.too_deep |= too_deep;
        let mut head = self.state.clone();
        loop {
            self.state = head.clone();
            if let Some(cond) = cond {
                self.expr(cond, resolutions);
            }
            let tested = self.state.clone();
            self.loops.push(Jumps::default());
            let height = self.scope.len();
            if let Some((binding, iter)) = each {
                let def = Def::Value(Value {
                    values: vec![iter],
                    at: binding.span,
                    message: format!("each item is bound to `{}`", binding.name),
                    partial: false,
                    mutation: false,
                    annotated: false,
                });
                self.bind(binding, "loop variable", binding.span, def);
            }
            self.block(body, resolutions);
            self.scope.truncate(height);
            let jumps = self.loops.pop().unwrap_or_default();
            let end = join(self.state.take(), jumps.continues);
            let next = join(head.clone(), end);
            if too_deep || next == head {
                // `while true` is left only by a `break`, where it has one.
                let endless = matches!(cond.map(|c| &c.kind), Some(ExprKind::Bool(true)));
                self.state = match jumps.breaks {
                    Some(breaks) if endless => Some(breaks),
                    breaks => join(tested, breaks),
                };
                return;
            }
            head = next;
        }
    }

    fn root(&mut self, root: Root<'a>, resolutions: &Resolutions) {
        self.state = Some(BTreeMap::new());
        match root {
            Root::Fn(f) => {
                for param in &f.params {
                    self.bind(&param.name, "parameter", param.name.span, Def::Start);
                }
                for clause in &f.requires {
                    self.expr(&clause.cond, resolutions);
                }
                for clause in &f.ensures {
                    let height = self.scope.len();
                    self.bind(&clause.binding, "result", clause.binding.span, Def::Start);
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
            StmtKind::Let {
                name, ty, value, ..
            } => {
                self.expr(value, resolutions);
                let def = Def::Value(Value {
                    values: vec![value],
                    at: name.span,
                    message: format!("bound to `{}`", name.name),
                    partial: false,
                    mutation: false,
                    annotated: ty.is_some(),
                });
                self.bind(name, "declared type of", name.span, def);
            }
            StmtKind::Assign { target, value } => {
                self.expr(target, resolutions);
                self.expr(value, resolutions);
                if let Some(binding) = root_name(target).and_then(|n| self.lookup(&n.name)) {
                    let name = &self.bindings[binding].name.name;
                    let message = format!("assigned to `{name}`");
                    let partial = matches!(target.kind, ExprKind::Field { .. });
                    self.give(binding, target.span, !partial, || {
                        Def::Value(Value {
                            values: vec![value],
                            at: target.span,
                            message,
                            partial,
                            mutation: false,
                            annotated: false,
                        })
                    });
                } else if on_self(target) {
                    self.self_writes.push(value);
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, resolutions);
                }
                self.state = None;
            }
            StmtKind::For {
                binding,
                iter,
                body,
            } => {
                self.expr(iter, resolutions);
                self.repeat(None, Some((binding, iter)), body, resolutions);
            }
            StmtKind::While { cond, body } => self.repeat(Some(cond), None, body, resolutions),
            StmtKind::Expr(expr) => self.expr(expr, resolutions),
            StmtKind::Break => {
                let state = self.state.take();
                if let Some(jumps) = self.loops.last_mut() {
                    jumps.breaks = join(jumps.breaks.take(), state);
                }
            }
            StmtKind::Continue => {
                let state = self.state.take();
                if let Some(jumps) = self.loops.last_mut() {
                    jumps.continues = join(jumps.continues.take(), state);
                }
            }
            StmtKind::Error { .. } => {}
        }
    }

    fn expr(&mut self, expr: &'a Expr, resolutions: &Resolutions) {
        self.exprs.entry(expr.span).or_insert(expr);
        match &expr.kind {
            ExprKind::Name(ident) => self.read(ident),
            ExprKind::Str(parts) => {
                for part in parts {
                    if let StrPart::Hole { path, span } = part {
                        self.holes.insert(*span, path);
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
            ExprKind::Binary { op, lhs, rhs } => {
                self.expr(lhs, resolutions);
                match op {
                    BinaryOp::And | BinaryOp::Or | BinaryOp::Implies => {
                        self.maybe(|index| index.expr(rhs, resolutions));
                    }
                    _ => self.expr(rhs, resolutions),
                }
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
                self.maybe(|index| {
                    for param in params {
                        let at = param.name.span;
                        index.bind(&param.name, "closure parameter", at, Def::Start);
                    }
                    index.expr(body, resolutions);
                });
                self.scope.truncate(height);
            }
            ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => {
                self.expr(cond, resolutions);
                let before = self.state.clone();
                self.block(then_block, resolutions);
                let then = std::mem::replace(&mut self.state, before);
                if let Some(other) = else_branch {
                    self.expr(other, resolutions);
                }
                self.state = join(then, self.state.take());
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
                // What reaches the next arm: the guards before it have run.
                let mut tried = self.state.clone();
                let mut after = None;
                for arm in arms {
                    let height = self.scope.len();
                    self.state = tried.clone();
                    self.pattern(&arm.pattern, scrutinee);
                    if let Some(guard) = &arm.guard {
                        self.expr(guard, resolutions);
                        tried = join(tried, self.state.clone());
                    }
                    self.expr(&arm.body, resolutions);
                    self.scope.truncate(height);
                    after = join(after, self.state.take());
                }
                self.state = after;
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

    /// A call of a built-in mutating method, such as `xs.push(x)`, gives
    /// the local it is called on a value too. A declared one may write
    /// anything into it.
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
        let Some(Resolution::MutatingMethod(method)) = resolutions.get(&call.span) else {
            return;
        };
        if !built_in(method) {
            if let Some(binding) = root_name(base).and_then(|n| self.lookup(&n.name)) {
                self.give(binding, call.span, false, || Def::Overwrite);
            } else if on_self(base) {
                self.self_overwritten = true;
            }
            return;
        }
        if let Some(binding) = root_name(base).and_then(|n| self.lookup(&n.name)) {
            let local = &self.bindings[binding].name.name;
            let message = format!("added to `{local}` by `{}`", name.name);
            self.give(binding, call.span, false, || {
                Def::Value(Value {
                    values: args.iter().map(|a| &a.value).collect(),
                    at: call.span,
                    message,
                    partial: false,
                    mutation: true,
                    annotated: false,
                })
            });
        } else if on_self(base) {
            self.self_writes.extend(args.iter().map(|a| &a.value));
            self.self_mutations.extend(args.iter().map(|a| &a.value));
        }
    }

    /// Bind the names of `pattern`, matched against `scrutinee`. A name
    /// that is a variant, such as `None`, binds a local nothing reads.
    fn pattern(&mut self, pattern: &'a Pattern, scrutinee: &'a Expr) {
        match &pattern.kind {
            PatternKind::Binding(name) => {
                let def = Def::Value(Value {
                    values: vec![scrutinee],
                    at: name.span,
                    message: format!("matched into `{}`", name.name),
                    partial: false,
                    mutation: false,
                    annotated: false,
                });
                self.bind(name, "pattern binding", name.span, def);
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

/// Whether a method is the language's own, which writes only what it is
/// given: an intrinsic, or one whose body is in `std.core`.
fn built_in(method: &Callee) -> bool {
    match method {
        Callee::Intrinsic(_) => true,
        Callee::Function(name) => name.starts_with("pkg.std.core."),
        _ => false,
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

/// Whether a place such as `self.a.b` is part of `self`.
fn on_self(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::SelfValue => true,
        ExprKind::Field { base, .. } => on_self(base),
        _ => false,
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

fn then(mut path: Vec<Related>, message: impl Into<String>, span: Span) -> Vec<Related> {
    path.push(step(message, span));
    path
}

/// One body's flow paths.
pub(super) struct Paths<'a, 'f> {
    index: Index<'a>,
    facts: &'f Facts,
    calls: &'f Calls,
    resolutions: &'f Resolutions,
}

type Path = Vec<Related>;

/// What one search for a path has seen.
#[derive(Default)]
struct Walk {
    /// The definitions followed so far. Each is followed once, which ends
    /// cycles and bounds the work; what it gave has been counted.
    seen: HashSet<usize>,
    /// Set once a source cannot be told apart or followed: then there is
    /// no path.
    unsure: bool,
}

/// The path of the one item that has one. A second one leaves it unsure.
fn only<T>(
    items: impl IntoIterator<Item = T>,
    walk: &mut Walk,
    mut trace: impl FnMut(T, &mut Walk) -> Option<Path>,
) -> Option<Path> {
    let mut found = None;
    for item in items {
        if let Some(path) = trace(item, walk) {
            walk.unsure |= found.is_some();
            found.get_or_insert(path);
        }
    }
    found
}

impl<'a, 'f> Paths<'a, 'f> {
    pub(super) fn new(
        root: Root<'a>,
        facts: &'f Facts,
        calls: &'f Calls,
        resolutions: &'f Resolutions,
    ) -> Self {
        let mut index = Index::default();
        index.root(root, resolutions);
        Paths {
            index,
            facts,
            calls,
            resolutions,
        }
    }

    /// How the step where a path starts begins.
    fn origin(&self) -> String {
        match self.facts.flag {
            Flag::Untrusted => "untrusted".to_string(),
            Flag::Classified(level) => format!("classified `{}`", level.name()),
            Flag::Secret => "secret".to_string(),
        }
    }

    fn source(&self, what: &str, name: &str, span: Span) -> Path {
        vec![step(
            format!("{} from {what} `{name}`", self.origin()),
            span,
        )]
    }

    /// The path of the value at `value`, an expression or an interpolation
    /// hole, refused at `sink` and ending there; empty when there is no
    /// exact one.
    pub(super) fn to(&self, value: Span, sink: Span) -> Path {
        let mut walk = Walk::default();
        let path = match (self.index.exprs.get(&value), self.index.holes.get(&value)) {
            (Some(&expr), _) => self.trace(expr, &mut walk),
            (None, Some(hole)) => self.hole_value(hole, &mut walk).map(|(path, _)| path),
            (None, None) => None,
        };
        match path {
            Some(path) if !walk.unsure && !self.index.too_deep => then(path, "refused here", sink),
            _ => Vec::new(),
        }
    }

    /// The path up to `expr`, if it carries the flag and a start is found.
    fn trace(&self, expr: &'a Expr, walk: &mut Walk) -> Option<Path> {
        if !self.facts.carries.contains(&expr.span) {
            return None;
        }
        match &expr.kind {
            ExprKind::Name(ident) => self.binding(ident, expr.span, walk),
            ExprKind::SelfValue => Some(self.self_value(expr.span, walk)),
            ExprKind::Field { base, name } => match self.resolutions.get(&name.span) {
                Some(Resolution::Field(_)) => {
                    self.written(base, walk);
                    self.field(name, expr.span, || self.trace(base, walk))
                }
                _ => self.named_value(&[expr.span, name.span], walk),
            },
            ExprKind::Call { callee, args } => self.call(expr, callee, args, walk),
            ExprKind::Str(parts) => only(parts, walk, |part, walk| match part {
                StrPart::Hole { path, .. } => self.hole(path, walk),
                StrPart::Text { .. } => None,
            }),
            ExprKind::Unary { operand, .. } => self.trace(operand, walk),
            ExprKind::Binary { op, lhs, rhs } => {
                let path = only([lhs, rhs], walk, |side, walk| self.trace(side, walk))?;
                Some(then(path, format!("through `{}`", op.text()), expr.span))
            }
            ExprKind::Try(operand) => {
                let path = self.trace(operand, walk)?;
                Some(then(path, "taken by `?`", expr.span))
            }
            ExprKind::List(items) => {
                let path = only(items, walk, |item, walk| self.trace(item, walk))?;
                Some(then(path, "an item of this list", expr.span))
            }
            ExprKind::If {
                then_block,
                else_branch,
                ..
            } => {
                let other = else_branch.as_deref();
                only([None, other], walk, |other, walk| match other {
                    None => self.branch(then_block, walk),
                    Some(Expr {
                        kind: ExprKind::Block(block),
                        ..
                    }) => self.branch(block, walk),
                    Some(other) => self.trace(other, walk),
                })
            }
            ExprKind::Block(block) | ExprKind::Scope { body: block, .. } => {
                self.trace(tail(block)?, walk)
            }
            ExprKind::Match { arms, .. } => only(arms, walk, |arm, walk| {
                let path = self.trace(&arm.body, walk)?;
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
    fn branch(&self, block: &'a Block, walk: &mut Walk) -> Option<Path> {
        let value = tail(block)?;
        let path = self.trace(value, walk)?;
        Some(then(path, "the value of this `if` branch", value.span))
    }

    /// A name that is no local of the body: a fieldless variant holds
    /// nothing, and where anything else got its flag is not followed.
    fn named_value(&self, spans: &[Span], walk: &mut Walk) -> Option<Path> {
        let variant = spans
            .iter()
            .any(|span| matches!(self.resolutions.get(span), Some(Resolution::Construct(_))));
        walk.unsure |= !variant;
        None
    }

    /// The path that starts at `self`, unless something was written into it.
    fn self_value(&self, span: Span, walk: &mut Walk) -> Path {
        walk.unsure |= self.self_written();
        vec![step(format!("{} from `self`", self.origin()), span)]
    }

    fn any_carries(&self, values: &[&Expr]) -> bool {
        values.iter().any(|v| self.facts.carries.contains(&v.span))
    }

    fn any_yields(&self, values: &[&Expr]) -> bool {
        values.iter().any(|v| self.facts.yields.contains(&v.span))
    }

    /// Whether something flagged may have been written into `self`.
    fn self_written(&self) -> bool {
        self.index.self_overwritten
            || self.any_carries(&self.index.self_writes)
            || self.any_yields(&self.index.self_mutations)
    }

    /// Leave the walk unsure when a field of the local that `base` starts
    /// with was assigned a flagged value, or a declared mutating method may
    /// have written it.
    fn written(&self, base: &Expr, walk: &mut Walk) {
        if on_self(base) {
            walk.unsure |= self.self_written();
        }
        let used = root_name(base).and_then(|n| self.index.uses.get(&n.span));
        if let Some((_, reach)) = used {
            walk.unsure |= self.field_written(reach);
        }
    }

    /// Whether a field may hold, at a use `reach` gets to, what the value
    /// there was not first given.
    fn field_written(&self, reach: &Reach) -> bool {
        reach.live.iter().any(|&def| match &self.index.defs[def] {
            Def::Start => false,
            Def::Overwrite => true,
            Def::Value(d) => d.partial && self.any_carries(&d.values),
        })
    }

    /// The path up to the read of the field `field` at `span`: it starts at
    /// the field when its declared type writes the flag, else goes on from
    /// the path to the base. A declared type with a type parameter starts
    /// nothing, since the flag may be the argument's.
    fn field(
        &self,
        field: &Ident,
        span: Span,
        from_base: impl FnOnce() -> Option<Path>,
    ) -> Option<Path> {
        let name = &field.name;
        let declared = self.calls.fields.get(&field.span);
        if declared.is_some_and(|ty| !ty.has_param() && writes(ty, self.facts.flag)) {
            return Some(self.source("the field", name, span));
        }
        Some(then(from_base()?, format!("the field `{name}`"), span))
    }

    /// The path up to the use of `ident` at `at`, from the definitions
    /// that reach it.
    fn binding(&self, ident: &Ident, at: Span, walk: &mut Walk) -> Option<Path> {
        let Some((id, reach)) = self.index.uses.get(&ident.span) else {
            return self.named_value(&[at], walk);
        };
        let binding = &self.index.bindings[*id];
        let several = reach.live.len() + reach.killed.len() > 1;
        let path = only(&reach.live, walk, |&def, walk| {
            self.definition(binding, def, several, walk)
        });
        // A value that was replaced on the way here and that the path does
        // not go through is a second source the reader could mean.
        if path.is_some() {
            for &def in &reach.killed {
                let other = self.definition(binding, def, several, walk);
                walk.unsure |= other.is_some();
            }
        }
        path
    }

    /// The path up to what the definition `def` of `binding` gives.
    fn definition(
        &self,
        binding: &Binding<'a>,
        def: usize,
        several: bool,
        walk: &mut Walk,
    ) -> Option<Path> {
        if !walk.seen.insert(def) {
            return None;
        }
        if walk.seen.len() > MAX_DEFS {
            walk.unsure = true;
            return None;
        }
        let def = match &self.index.defs[def] {
            Def::Start => {
                let what = format!("the {}", binding.start);
                let name = &binding.name;
                return Some(self.source(&what, &name.name, name.span));
            }
            Def::Overwrite => {
                walk.unsure = true;
                return None;
            }
            Def::Value(def) => def,
        };
        if def.partial {
            walk.unsure |= self.any_carries(&def.values);
            return None;
        }
        walk.unsure |= def.mutation && self.any_yields(&def.values);
        // Its written type is a second source beside the assignments
        // when the first value does not carry the flag.
        walk.unsure |= def.annotated && several && !self.any_carries(&def.values);
        let path = only(&def.values, walk, |v, walk| self.trace(v, walk))?;
        Some(then(path, def.message.clone(), def.at))
    }

    /// The path up to an interpolation hole, `{name}` or `{name.field}`.
    fn hole(&self, path: &[Ident], walk: &mut Walk) -> Option<Path> {
        let (steps, whole) = self.hole_value(path, walk)?;
        Some(then(steps, "interpolated into a string", whole))
    }

    /// The path up to the value an interpolation hole reads, and its span.
    fn hole_value(&self, path: &[Ident], walk: &mut Walk) -> Option<(Path, Span)> {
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
            true if first.name == "self" => Some(self.self_value(span, walk)),
            true => self.binding(first, span, walk),
            false => None,
        };
        if let (false, Some((_, reach))) = (fields.is_empty(), self.index.uses.get(&first.span)) {
            walk.unsure |= self.field_written(reach);
        }
        if !fields.is_empty() && first.name == "self" {
            walk.unsure |= self.self_written();
        }
        for field in fields {
            span.end = field.span.end;
            steps = match self.facts.carries.contains(&span) {
                true => self.field(field, span, || steps.take()),
                false => None,
            };
        }
        Some((steps?, whole))
    }

    /// The path up to the call `expr`: through what it is given when its
    /// result's type comes from that, else starting at the call. There is
    /// none through a function it is given or calls, whose result may come
    /// from anywhere it captured, nor through a constructor of several
    /// values, since what is taken out of it may be any of them.
    fn call(
        &self,
        expr: &'a Expr,
        callee: &'a Expr,
        args: &'a [Arg],
        walk: &mut Walk,
    ) -> Option<Path> {
        let (receiver, name) = match &callee.kind {
            ExprKind::Field { base, name } => (Some(&**base), Some(&name.name)),
            ExprKind::Name(ident) => (None, Some(&ident.name)),
            _ => (None, None),
        };
        let start = || match name {
            Some(name) => self.source("this call of", name, expr.span),
            None => vec![step(format!("{} from this call", self.origin()), expr.span)],
        };
        let resolution = self.resolutions.get(&expr.span);
        if matches!(resolution, Some(Resolution::CallValue)) {
            walk.unsure = true;
            return None;
        }
        // A body-less prelude function makes its secret from the secrets it
        // is given, and where it is given none, it is where one starts.
        let primitive = self.facts.flag == Flag::Secret
            && matches!(
                resolution,
                Some(
                    Resolution::Method(Callee::Intrinsic(_))
                        | Resolution::MutatingMethod(Callee::Intrinsic(_))
                        | Resolution::Call(Callee::Intrinsic(_))
                )
            );
        // A level or a `Secret` the call writes is its own, whatever it is
        // given.
        let declared = self.calls.declared.get(&expr.span);
        let written_result = match self.facts.flag {
            Flag::Untrusted => false,
            Flag::Classified(level) => {
                self.calls.lowered.contains(&expr.span)
                    || declared.is_some_and(|d| reaches(d.result, level))
            }
            Flag::Secret => !primitive && declared.is_some_and(|d| d.secret_result),
        };
        if written_result {
            return Some(start());
        }
        let sources = self.calls.result_sources.get(&expr.span);
        if sources.is_none() && self.facts.flag != Flag::Secret {
            return Some(start());
        }
        let values = || receiver.into_iter().chain(args.iter().map(|a| &a.value));
        if values().any(|v| self.facts.yields.contains(&v.span))
            || (matches!(resolution, Some(Resolution::Construct(_))) && args.len() > 1)
        {
            walk.unsure = true;
            return None;
        }
        let carrying = |v: &&Expr| self.facts.carries.contains(&v.span);
        let through = |path| match name {
            Some(name) => then(path, format!("through `{name}`"), expr.span),
            None => then(path, "through this call", expr.span),
        };
        if primitive {
            if !values().any(|v| carrying(&v)) {
                return Some(start());
            }
            let given = values().filter(carrying);
            return only(given, walk, |v, walk| self.trace(v, walk)).map(through);
        }
        let Some(sources) = sources else {
            return Some(start());
        };
        // For a classification or a secret, a value the result's type does
        // not come from by its declaration could still be where the flag
        // came from.
        let fixed = |v: &Expr| {
            let written = declared.is_some_and(|d| match self.facts.flag {
                Flag::Untrusted => false,
                Flag::Classified(level) => d
                    .args
                    .iter()
                    .any(|(span, class)| *span == v.span && reaches(*class, level)),
                Flag::Secret => d.secret_args.contains(&v.span),
            });
            written || !sources.contains(&v.span)
        };
        if self.facts.flag != Flag::Untrusted && values().any(|v| carrying(&v) && fixed(v)) {
            walk.unsure = true;
            return None;
        }
        let given = values().filter(|v| sources.contains(&v.span));
        only(given, walk, |v, walk| self.trace(v, walk)).map(through)
    }
}
