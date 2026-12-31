// SPDX-License-Identifier: Apache-2.0
//! The **checked program**: what the checker hands to every backend
//! (ADR 0007).
//!
//! It is a lowered tree in which every name and call is already resolved:
//! a local is a slot, a call names the function or intrinsic it reaches.
//! A backend never re-resolves names or dispatch; when it needs something
//! the tree does not say, the tree gains it. The shape is internal to the
//! toolchain and may change freely, unlike the AST JSON export.
//!
//! [`crate::check_module`] lowers a program only when it checks with no
//! diagnostics (`program/lower.rs`), so a backend only ever sees programs
//! that passed the checker.
//!
//! # Types
//!
//! The program is typed (#126), so a backend can lay out values and
//! monomorphize from it alone:
//!
//! - every [`Expr`] has its [`Type`], and every slot has one where it is
//!   bound: a [`Param`], a [`Stmt::Let`], a [`Stmt::For`], a
//!   [`Pattern::Bind`], a closure's parameters. An `ensures` result has
//!   the function's [`Function::ret`]; a `scope` handle is a `Scope`; a
//!   test's `t` is a `TestContext`.
//! - a function keeps its generics ([`Function::generics`]), and every
//!   call, function value, interpolation hole, `Eq` comparison and `?`
//!   conversion records the type arguments of what it reaches.
//! - [`Program::types`] declares every struct and enum a type can name.
//!
//! The interpreter ignores all of it: it dispatches on runtime tags.
//!
//! # Adding a node kind
//!
//! 1. Add a variant to [`ExprKind`] (or [`Stmt`]).
//! 2. If the node needs something the checker decides, such as a call's
//!    target, record it while checking: `Body::record(span,
//!    Resolution::...)` in `body/`, adding a `lower::Resolution` variant
//!    when none fits. When it depends on a type inference may not have
//!    solved yet, such as an operation's integer type, use
//!    `Body::defer(span, ty, Deferred::...)`, which records it once the
//!    body is checked.
//!    Its type is recorded by `Body::expr` already; a new binding records
//!    its slot's type with `Body::typed` at its name, and a new call of a
//!    generic its type arguments with `Body::typed_args`.
//! 3. Lower the AST node in `lower::Lowering::expr` (or `stmt`), which
//!    turns anything it does not know yet into [`ExprKind::Unsupported`].
//! 4. Let [`walk`] reach into it, so every pass over the tree, such as
//!    `oska-run`'s refusal (`E0380`) of a program with an `Unsupported`
//!    node or a call it cannot make, sees what it holds. A pass walks
//!    each of a function's [`Function::code`], its contracts included.
//! 5. Evaluate it in each backend: in `oska-run`, `interp.rs`.
//! 6. Export or refuse it in the core IR (`core_ir.rs`, ADR 0018):
//!    refuse it unless it joins Oska Core, in a new core IR version.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::ControlFlow;
use std::sync::{Arc, OnceLock};

use oska_syntax::ast::BinaryOp;
use oska_syntax::Span;

pub(crate) mod lower;
pub mod secrets;
pub mod specialize;

/// A checked program: its functions, keyed by qualified name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Program {
    /// Every function with a body, keyed by qualified name: `name` for a
    /// free function, `Type.method` for a method or associated function
    /// of an inherent impl, and `<Type as Trait>.method` for a method of
    /// a trait impl (see [`trait_method`]).
    pub functions: BTreeMap<String, Function>,
    /// Every struct and enum a type in the program can name, by the name
    /// [`Type::Named`] uses: the module's own, the prelude's, and those of
    /// the `std` modules it imports. A backend lays values out from these.
    pub types: BTreeMap<String, TypeDecl>,
    /// The module each `use` imports, such as `std.sql`, with the span of
    /// its path, in source order.
    pub imports: Vec<(String, Span)>,
    /// Every `test` block, in source order.
    pub tests: Vec<Test>,
    /// The byte offset each line of the source starts at, from which
    /// [`Program::line_col`] finds the line and column of a span.
    pub line_starts: Vec<usize>,
    /// The span of each name that moves a use-once value out of its
    /// local (ADR 0082): evaluating it takes the value, and leaves the
    /// slot empty.
    pub moves: std::collections::HashSet<Span>,
    /// The byte offset of every byte of the source that continues a
    /// character, in order: each character after the first byte of a
    /// multi-byte one. [`Program::line_col`] skips them, so a column
    /// counts characters.
    pub char_tails: Vec<usize>,
    /// The span of every expression or binding whose type the checker
    /// left unsolved, such as the element type of a `[]` nothing
    /// constrains. Its type reads as `()`: no value of it ever exists.
    /// Empty for every program in the repository's corpus (examples,
    /// guide samples, CLI fixtures).
    pub unsolved: Vec<Span>,
    /// The span of each word `Array` the module writes, in source order.
    /// An array is a list in the checked program (ADR 0071), so a type or
    /// a call does not say that the program uses one; the core IR export
    /// reads this to refuse it, because arrays are outside Oska Core.
    pub arrays: Vec<Span>,
    /// Every struct, enum, trait, `impl` and `const` the module
    /// declares, in source order. A backend needs nothing from this
    /// list: what they declare reaches it as [`Program::types`] and
    /// [`Program::functions`]. A pass that must know what the source
    /// declares, such as the core IR's refusal of anything outside Oska
    /// Core (`core_ir.rs`), reads it here.
    pub declarations: Vec<Declaration>,
    /// Every implementation of `std.mcp`'s `Toolset`, with the built-in
    /// capabilities each of its tools reaches, as the authority report
    /// computes them. An MCP server derives each tool's annotations from
    /// them: the checker writes each implementation's `reached` method
    /// from this list, and `std.mcp`'s `serve` calls it.
    pub toolsets: Vec<Toolset>,
    /// What the `std` functions that implement a cryptographic algorithm
    /// say they implement, by function name: the algorithm policy follows
    /// calls to them (ADR 0061).
    pub algorithms: BTreeMap<String, Algorithm>,
}

/// A cryptographic algorithm and the parameter set a function implements,
/// as the function's `#[algorithm("ML-KEM", "768")]` names it. A `std`
/// function that takes no parameter set has an empty one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Algorithm {
    pub family: String,
    pub set: String,
}

/// An implementation of `std.mcp`'s `Toolset` and the built-in
/// capabilities its tools reach.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Toolset {
    /// The implementing type, as [`Program::types`] names it.
    pub implementation: String,
    /// Each tool, by name, and the capabilities it reaches; empty when
    /// `call` is not split per tool.
    pub tools: Vec<(String, Vec<String>)>,
    /// The capabilities the whole toolset reaches.
    pub whole: Vec<String>,
}

/// What [`Toolset::capabilities`] lists for a tool that reaches a
/// capability held by a type parameter, which could be any.
pub const UNKNOWN_KIND: &str = "?";

impl Toolset {
    /// The capabilities the tool `name` reaches: its own when the report
    /// splits it out, and otherwise the whole toolset's, never fewer.
    pub fn capabilities(&self, name: &str) -> &[String] {
        self.tools
            .iter()
            .find(|(tool, _)| tool == name)
            .map_or(&self.whole, |(_, capabilities)| capabilities)
    }
}

/// A declaration other than a function, a `use` or a `test`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub kind: DeclarationKind,
    /// The name as written; for an `impl`, its type as written, such as
    /// `Point` or `Wrapper<T>`.
    pub name: String,
    /// The whole item, its attributes included.
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclarationKind {
    Struct,
    Enum,
    Trait,
    Impl,
    Const,
}

impl Program {
    /// The line and column, both counted from 1, of the byte `offset` in
    /// the source. The column counts characters (Unicode scalar values).
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let line = self.line_starts.partition_point(|&start| start <= offset);
        let start = line.checked_sub(1).map_or(0, |i| self.line_starts[i]);
        let tails_before = |at: usize| self.char_tails.partition_point(|&t| t < at);
        let tails = tails_before(offset) - tails_before(start);
        (line.max(1), offset - start - tails + 1)
    }
}

/// A `test` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    /// The name as written, without its quotes.
    pub name: String,
    /// Marked `#[integration]`: it runs only on request, with real
    /// capabilities.
    pub integration: bool,
    /// The body. Slot 0 holds `t`, the `TestContext`; its value, if any,
    /// is dropped.
    pub body: Expr,
    /// The whole item, its attributes included.
    pub span: Span,
}

/// The qualified name of `method` in the impl of `trait_name` for
/// `type_name`, such as `<Point as Display>.to_string`. For a generic
/// trait, `trait_name` carries the impl's arguments, as `From<IoError>`
/// does in `<AppError as From<IoError>>.from`, so that two impls of one
/// trait for one type have different names (see
/// [`crate::items::ImplInfo::trait_ref`]).
pub fn trait_method(type_name: &str, trait_name: &str, method: &str) -> String {
    format!("<{type_name} as {trait_name}>.{method}")
}

/// A function with a body.
///
/// A generic function stays generic: its types name its generic
/// parameters as [`Type::Param`], and each call records what they are
/// instantiated with ([`ExprKind::Call`]'s `type_args`). A backend that
/// monomorphizes substitutes them ([`Type::substitute`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// The qualified name, as [`Program::functions`] keys it.
    pub name: String,
    /// The name as declared in the source, which orders the functions
    /// as written and locates a refusal of the whole function.
    pub span: Span,
    /// The generic parameters, in the order a call's `type_args` give
    /// them: for a method, its impl's first, then its own.
    pub generics: Vec<String>,
    /// For a method or associated function: the impl's type, `Self`,
    /// with the impl's generics as [`Type::Param`]. It is also the
    /// receiver's type. A backend that reaches the function through
    /// [`Callee::Trait`], or as a `Display`, `Eq` or `From`
    /// implementation, finds the impl's type arguments by binding it to
    /// the receiver's type ([`Type::bind`]).
    pub self_ty: Option<Type>,
    /// A method's receiver, `self` or `var self`: the caller passes it
    /// before the parameters, and it takes no slot ([`ExprKind::SelfValue`]
    /// reads it).
    pub receiver: bool,
    /// Whether the receiver is `var self`: a mutating method, which a
    /// [`ExprKind::MutatingCall`] calls on a place.
    pub mutating: bool,
    /// The parameters after the receiver, in order.
    pub params: Vec<Param>,
    /// The result type.
    pub ret: Type,
    /// The result type as written; `None` when the declaration writes
    /// none, so the result is `()`.
    pub ret_annotation: Option<Span>,
    /// The contracts every call of it evaluates.
    pub contracts: Contracts,
    pub body: Expr,
}

/// A function's contracts. Every call evaluates them, in every build, in
/// a frame of their own: the arguments that take a slot in it, as
/// [`Contracts::params`] says, and the receiver. Contracts are pure
/// (`E0280`), so evaluating them has no effect.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Contracts {
    /// Whether each parameter after the receiver takes a slot in the
    /// clauses' frame, numbered from 0 as the declaration that wrote the
    /// clauses numbers them. That is the function's own declaration,
    /// whose numbering its body shares, unless the clauses come from
    /// elsewhere, such as a trait method's for its impls.
    pub params: Vec<bool>,
    /// The `requires` clauses, in source order. They are evaluated after
    /// the arguments and before the body, and the call panics with
    /// `P0006` at the first that is false.
    pub requires: Vec<Clause>,
    /// The `ensures` clauses, in source order. They are evaluated
    /// whenever the call returns, on every path, and the call panics with
    /// `P0007` at the first that is false.
    pub ensures: Vec<Ensures>,
}

impl Function {
    /// Everything a call of it evaluates: its contracts' conditions, then
    /// its body. A pass over the program, such as a backend's refusal of
    /// what it cannot run, walks each of them.
    pub fn code(&self) -> impl Iterator<Item = &Expr> {
        self.contracts
            .conditions()
            .chain(std::iter::once(&self.body))
    }
}

impl Contracts {
    /// Whether there is no clause to evaluate.
    pub fn is_empty(&self) -> bool {
        self.requires.is_empty() && self.ensures.is_empty()
    }

    /// The condition of every clause, in the order a call evaluates
    /// them.
    pub fn conditions(&self) -> impl Iterator<Item = &Expr> {
        self.requires
            .iter()
            .chain(self.ensures.iter().map(|ensures| &ensures.clause))
            .map(|clause| &clause.cond)
    }
}

/// A contract clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    /// The condition, a `Bool`.
    pub cond: Expr,
    /// The condition as written, which a violation's message quotes.
    pub text: String,
    /// The whole clause, its keyword included.
    pub span: Span,
}

/// An `ensures |r| cond` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ensures {
    /// The condition, its text and its span, keyword and `|r|` included.
    pub clause: Clause,
    /// Whether `r` takes a slot in the clauses' frame, the next after the
    /// parameters that take one. `|_|` takes none.
    pub binds: bool,
}

/// A function parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    /// The declared type, such as `Stdout`, or for a closure's parameter
    /// the type the checker inferred.
    pub ty: Type,
    /// Whether the parameter takes a local slot. A parameter named `_`
    /// takes none: its argument is evaluated and dropped.
    pub binds: bool,
    /// Whether the parameter is `ref`: a read in place, no move (ADR
    /// 0082). The core IR export refuses it, as Oska Core's model has no
    /// borrow rule yet.
    pub by_ref: bool,
    /// The type as written; `None` for a closure's parameter whose type
    /// the checker inferred.
    pub annotation: Option<Span>,
}

/// An expression, with its type and the span of the source it was
/// lowered from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub kind: ExprKind,
    /// The type the checker inferred for it. [`Type::Never`] when it
    /// never produces a value, such as a block that ends in `return`.
    pub ty: Type,
    pub span: Span,
}

/// What an expression does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    /// `()`.
    Unit,
    /// A string literal without interpolation.
    Str(String),
    /// An interpolated string: its parts, concatenated.
    Interpolated(Vec<Part>),
    /// An integer literal, negated when written with a leading `-`, of
    /// the integer type the checker gave it.
    Int(i128, IntType),
    /// A float literal, negated when written with a leading `-`: the
    /// bits of its value, rounded to nearest, ties to even.
    Float(u64),
    /// A float operator: `+ - * /` give a `Float`, and the comparisons
    /// (`== != < <= > >=`, as IEEE 754 defines them: a NaN is unordered,
    /// so every comparison with one is false but `!=`) give a `Bool`.
    /// Every result that is a NaN is the canonical NaN, and no operator
    /// fuses with another (ADR 0027). `op` is never `%`.
    FloatBinary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// Unary `-` on a `Float`: the same number with the opposite sign,
    /// `-0.0` for `0.0`, and the canonical NaN for a NaN.
    FloatNeg(Box<Expr>),
    Bool(bool),
    /// A binary operator. `int` is the operands' integer type for
    /// arithmetic (`+ - * / %`), whose result is checked against it, and
    /// for the bitwise and shift operators (`& | ^ << >>`, on `U8`, `U32`
    /// and `U64`, whose shift amount must be below the type's width), and
    /// `None` otherwise. `&&`, `||`, and `implies` evaluate `rhs` only
    /// when they need it. `==` and `!=` compare values of built-in types.
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        int: Option<IntType>,
    },
    /// Unary `-` on an integer of type `int`.
    Neg {
        operand: Box<Expr>,
        int: IntType,
    },
    /// `!`.
    Not(Box<Expr>),
    /// `~`, bitwise not, on an integer of type `int`: `U8`, `U32` or
    /// `U64`.
    BitNot {
        operand: Box<Expr>,
        int: IntType,
    },
    /// A choice without a branch: `cond`, `if_true` and `if_false` are
    /// all evaluated, in that order,
    /// and the value is `if_true` when `cond` holds, otherwise
    /// `if_false`. The two have one type: `Bool`, `U8`, `U32`, `U64` or
    /// `Bytes`. Two `Bytes` of different lengths panic (`P0042`), which
    /// depends on their public lengths only.
    ///
    /// The checker never makes one: a checked program calls
    /// `Secret.ct_select`, and only [`secrets::expand`] turns that into a
    /// `Select`, for a backend that runs secret operations as public ones.
    Select {
        cond: Box<Expr>,
        if_true: Box<Expr>,
        if_false: Box<Expr>,
    },
    /// A local, by slot. Slots are numbered from 0 in each function's
    /// frame, in the order locals are bound: the binding parameters first.
    Local(usize),
    /// `self`, the receiver of the method being run.
    SelfValue,
    /// A list literal, `[a, b, c]`.
    List(Vec<Expr>),
    /// A struct or enum variant built from its fields, in declaration
    /// order. A fieldless variant has none.
    Construct {
        ctor: Construct,
        fields: Vec<Expr>,
    },
    /// Field `index` of a struct, counted in declaration order.
    Field {
        base: Box<Expr>,
        index: usize,
    },
    /// A closure, `|params| body`. Evaluating it captures, by value, the
    /// slots the body reads from the enclosing frame, and the receiver
    /// when it reads `self`.
    Closure(Arc<Closure>),
    /// A call of a function value, such as a closure held in a local.
    CallValue {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    /// A call. A method's receiver is its first argument. `type_args`
    /// instantiate the callee's generics, in the order of its
    /// [`Function::generics`] (for an intrinsic, of its prelude
    /// declaration's: the impl's, then its own). For a
    /// [`Callee::Trait`], they are the method's own generics only.
    Call {
        callee: Callee,
        type_args: Vec<Type>,
        args: Vec<Expr>,
    },
    /// A call of a **mutating method** (`var self`) on a place, such as
    /// `xs.push(x)` or `self.items.push(x)`. The arguments are evaluated
    /// first; then the receiver is taken out of `receiver`, so that a
    /// value nothing else shares is changed in place, and the method's
    /// final `self` is written back to it.
    MutatingCall {
        callee: Callee,
        /// As a [`ExprKind::Call`]'s.
        type_args: Vec<Type>,
        receiver: Place,
        args: Vec<Expr>,
    },
    /// A block: its statements in order, then its value.
    Block {
        stmts: Vec<Stmt>,
        value: Option<Box<Expr>>,
    },
    /// `start..end`: the integers from `start`, up to but excluding
    /// `end`.
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
    },
    /// `if`, with `else` or without. The branches are blocks, or another
    /// `if` for `else if`.
    If {
        cond: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Option<Box<Expr>>,
    },
    /// `operand?`: the success value of a `Result` (`Ok`) or an `Option`
    /// (`Some`). On `None` the function returns `None`. On `Err(e)` it
    /// returns `Err(e)`, or `Err(convert(e))` when the checker chose a
    /// `From` implementation to convert the error with, such as
    /// `<AppError as From<IoError>>.from`.
    Try {
        operand: Box<Expr>,
        convert: Option<Callee>,
        /// The type arguments of `convert`, as a [`ExprKind::Call`]'s.
        type_args: Vec<Type>,
    },
    /// A function used as a value, such as `double` in `let f = double`.
    /// Calling the value calls the function, instantiated with
    /// `type_args` as a [`ExprKind::Call`]'s are.
    FnValue {
        callee: Callee,
        type_args: Vec<Type>,
    },
    /// `match`: the first arm whose pattern matches the scrutinee, and
    /// whose guard then holds, gives the value. The checker guarantees
    /// one does.
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<Arm>,
    },
    /// `scope |s| { ... }`. The handle `s` takes the next slot, for the
    /// body to see. The body is a block.
    Scope(Box<Expr>),
    /// `scope(sched) |s| { ... }`: a scope that holds the `Sched` that
    /// `sched` evaluates to (ADR 0046). A task that captures a
    /// capability may run in parallel in it; in a `Scope` it may not.
    SchedScope {
        sched: Box<Expr>,
        body: Box<Expr>,
    },
    /// The value of a length that names a generic parameter or an
    /// associated length (`A.EK`), an `Int`. [`specialize`] replaces it
    /// with a number in every instance a program runs, so a backend
    /// meets it only in a generic function it never runs.
    Length(Type),
    /// Something the checked program cannot express yet, named as a
    /// refusal names it, such as "a `From`-bound conversion". A backend
    /// refuses a program that has one.
    Unsupported(String),
}

/// A statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// An expression evaluated for its effect.
    Expr(Expr),
    /// `let` or `var`: evaluate `value` and, when `binds`, push it as the
    /// next slot, of type `ty`. A binding named `_` takes no slot.
    Let {
        binds: bool,
        /// Written `var`: an [`Stmt::Assign`] or a mutating method may
        /// change it.
        mutable: bool,
        ty: Type,
        /// The type as written, `None` when the checker inferred it.
        annotation: Option<Span>,
        value: Expr,
        /// The whole statement.
        span: Span,
    },
    /// `place = value`.
    Assign {
        place: Place,
        value: Expr,
        /// The whole statement.
        span: Span,
    },
    /// `return`, with `()` when no value is written.
    Return {
        value: Option<Expr>,
        /// The whole statement, which a violated `ensures` names as the
        /// return that broke it.
        span: Span,
    },
    /// `break`, with the keyword's span.
    Break(Span),
    /// `continue`, with the keyword's span.
    Continue(Span),
    /// `while cond { body }`.
    While {
        cond: Expr,
        body: Expr,
        /// The whole statement.
        span: Span,
    },
    /// `for binding in iter { body }`, over a range or a `List`: each
    /// element, of type `ty`, is pushed as the next slot when `binds`,
    /// for the body to see.
    For {
        binds: bool,
        ty: Type,
        iter: Expr,
        body: Expr,
        /// The whole statement.
        span: Span,
    },
}

/// A closure's code.
///
/// Its body numbers slots as the enclosing frame does where the closure
/// was written, then its parameters from [`Closure::height`] on. A
/// closure value carries only the slots in [`Closure::captures`]; a call
/// puts each back at its number, below `height`, and pushes each argument
/// after them. The other slots below `height` are never read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closure {
    /// The parameters, with their types: one named `_` takes no slot.
    /// The closure's result type is that of [`Closure::body`].
    pub params: Vec<Param>,
    /// The slots of the enclosing frame the body reads, a closure inside
    /// it included, in ascending order: what the checker found it
    /// captures.
    pub captures: Vec<usize>,
    /// Whether the body reads `self`, the enclosing method's receiver.
    pub captures_self: bool,
    /// How many slots were in scope where the closure was written: the
    /// first parameter's slot.
    pub height: usize,
    /// Whether the closure is a `cap fn`: it captures a capability, so it
    /// may have effects. A closure that is not may run on another thread
    /// beside its spawner (ADR 0046); one that is runs in spawn order
    /// unless its scope holds `Sched`.
    pub bearing: bool,
    pub body: Expr,
}

/// A `match` arm. The pattern's bindings are pushed as slots, in
/// source order, for the guard and the body to see. A constructor
/// pattern's fields have the types its scrutinee's type gives them
/// through [`Program::types`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
}

/// A pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pattern {
    /// `_`: matches anything, and binds nothing.
    Wildcard,
    /// A name: matches anything, and pushes it as the next slot, of
    /// this type.
    Bind(Type),
    /// A literal (an integer, string, `Bool`, or `()`): matches an equal
    /// value.
    Literal(Expr),
    /// A struct, which always matches its type, or an enum variant: then
    /// each field, in declaration order, matches its pattern.
    Construct {
        ctor: Construct,
        fields: Vec<Pattern>,
    },
}

/// Something that can be assigned to, or that a mutating method
/// changes. Writing inside a value that is shared copies it first, so
/// changing a copy never changes the original (ADR 0001).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// A local, by slot.
    Local(usize),
    /// `self`, in a mutating method.
    SelfValue,
    /// Field `index` of the struct at `base`.
    Field { base: Box<Place>, index: usize },
}

/// A part of an interpolated string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// A hole: its value, turned to text by `display`, the `Display`
    /// implementation the checker chose: `Int.to_string`, or a user
    /// type's `<Point as Display>.to_string`.
    Hole {
        value: Box<Expr>,
        display: Callee,
        /// The type arguments of `display`, as a [`ExprKind::Call`]'s:
        /// those of a generic impl, such as `T` of `impl<T: Display>
        /// Display for Wrapper<T>`.
        type_args: Vec<Type>,
    },
}

/// What a constructor builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Construct {
    /// The struct or enum's name, such as `Point` or `Option`.
    pub ty: String,
    /// The variant, for an enum, such as `Some`.
    pub variant: Option<String>,
}

/// A type in the checked program, as the checker inferred it.
///
/// It is the checker's type with what only checking needs left out: the
/// trust of text (ADR 0006) and whether a function type is a `cap fn`. A
/// value of `Untrusted<String>` is a `String`, and a `cap fn` is a
/// function value like any other.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    /// `()`.
    Unit,
    Bool,
    /// An integer type: `Int`, or a sized one.
    Int(IntType),
    /// `Float`: IEEE 754 binary64, whose results are pinned down to the
    /// bits (ADR 0027).
    Float,
    /// Text, trusted or not.
    String,
    /// Any other named type with its arguments: a struct or enum, the
    /// module's own or the prelude's, such as `Option<Int>` or `Point`,
    /// whose shape [`Program::types`] gives; or a built-in whose
    /// representation each backend knows, such as `List<T>`, `Range<T>`,
    /// a capability, `Scope` or `Task<T>`. The name is the key the
    /// program uses for the type everywhere, as [`Construct::ty`] does:
    /// in a package, `pkg.<module>.<Name>` for a module other than the
    /// entry's.
    Named {
        name: String,
        args: Vec<Type>,
    },
    /// A function value, `fn(params) -> ret`, or `cap fn(params) -> ret`
    /// when `cap`: a closure, a `cap fn`, or a function used as a value. A
    /// plain `fn` carries no authority: the checker lets no closure that
    /// captures a capability-bearing value be one. Backends do not read
    /// `cap`; the core IR export does.
    Fn {
        cap: bool,
        params: Vec<Type>,
        ret: Box<Type>,
    },
    /// A generic parameter of the enclosing function (see
    /// [`Function::generics`]).
    Param(String),
    /// The type of an expression that never produces a value, such as a
    /// call of `panic` or a block that ends in `return`.
    Never,
}

impl Type {
    /// This type with each generic parameter named in `subst` replaced by
    /// its type: how a backend specializes a generic function's types
    /// for one instantiation.
    pub fn substitute(&self, subst: &[(String, Type)]) -> Type {
        match self {
            Type::Param(name) => subst
                .iter()
                .find(|(n, _)| n == name)
                .map_or_else(|| self.clone(), |(_, ty)| ty.clone()),
            Type::Named { name, args } => Type::Named {
                name: name.clone(),
                args: args.iter().map(|a| a.substitute(subst)).collect(),
            },
            Type::Fn { cap, params, ret } => Type::Fn {
                cap: *cap,
                params: params.iter().map(|p| p.substitute(subst)).collect(),
                ret: Box::new(ret.substitute(subst)),
            },
            Type::Unit | Type::Bool | Type::Int(_) | Type::Float | Type::String | Type::Never => {
                self.clone()
            }
        }
    }

    /// Bind the generic parameters in this type, a pattern such as an
    /// impl's [`Function::self_ty`] `Wrapper<T>`, to the parts of
    /// `actual` they stand for, such as `Int` in `Wrapper<Int>`: each
    /// parameter not yet in `bound` is pushed with its type. Whether
    /// `actual` has the pattern's shape.
    pub fn bind(&self, actual: &Type, bound: &mut Vec<(String, Type)>) -> bool {
        match (self, actual) {
            (Type::Param(name), _) => match bound.iter().find(|(n, _)| n == name) {
                Some((_, ty)) => ty == actual,
                None => {
                    bound.push((name.clone(), actual.clone()));
                    true
                }
            },
            (
                Type::Named { name, args },
                Type::Named {
                    name: actual_name,
                    args: actual_args,
                },
            ) => {
                name == actual_name
                    && args.len() == actual_args.len()
                    && args.iter().zip(actual_args).all(|(p, a)| p.bind(a, bound))
            }
            (
                Type::Fn { params, ret, .. },
                Type::Fn {
                    params: actual_params,
                    ret: actual_ret,
                    ..
                },
            ) => {
                params.len() == actual_params.len()
                    && params
                        .iter()
                        .zip(actual_params)
                        .all(|(p, a)| p.bind(a, bound))
                    && ret.bind(actual_ret, bound)
            }
            _ => self == actual,
        }
    }

    /// Whether it names no generic parameter: a type a value can have
    /// once a generic function is specialized.
    pub fn is_concrete(&self) -> bool {
        match self {
            Type::Param(_) => false,
            Type::Named { args, .. } => args.iter().all(Type::is_concrete),
            Type::Fn { params, ret, .. } => {
                params.iter().all(Type::is_concrete) && ret.is_concrete()
            }
            Type::Unit | Type::Bool | Type::Int(_) | Type::Float | Type::String | Type::Never => {
                true
            }
        }
    }
}

/// Renders a type as it is written in Oska source, such as `Option<Int>`
/// or `fn(String) -> Bool`.
impl std::fmt::Display for Type {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let list = |f: &mut std::fmt::Formatter<'_>, items: &[Type]| {
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{item}")?;
            }
            Ok(())
        };
        match self {
            Type::Unit => write!(f, "()"),
            Type::Bool => write!(f, "Bool"),
            Type::Int(int) => write!(f, "{}", int.name()),
            Type::Float => write!(f, "Float"),
            Type::String => write!(f, "String"),
            Type::Named { name, args } => {
                write!(f, "{name}")?;
                if !args.is_empty() {
                    write!(f, "<")?;
                    list(f, args)?;
                    write!(f, ">")?;
                }
                Ok(())
            }
            Type::Fn { cap, params, ret } => {
                if *cap {
                    write!(f, "cap ")?;
                }
                write!(f, "fn(")?;
                list(f, params)?;
                write!(f, ")")?;
                if **ret != Type::Unit {
                    write!(f, " -> {ret}")?;
                }
                Ok(())
            }
            Type::Param(name) => write!(f, "{name}"),
            Type::Never => write!(f, "!"),
        }
    }
}

/// A struct or enum declaration: what a backend lays its values out
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeDecl {
    /// The generic parameters, in the order a [`Type::Named`]'s `args`
    /// give them.
    pub generics: Vec<String>,
    pub kind: TypeDeclKind,
    /// Whether the declaration carries an `affine` or `linear` marker
    /// (ADR 0082). Oska Core's model has no move rule for such a type,
    /// so the core IR export refuses it (ADR 0018).
    pub use_once: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeDeclKind {
    /// A struct's fields, in declaration order.
    Struct(Vec<Field>),
    /// An enum's variants, in declaration order, each with its fields.
    Enum(Vec<Variant>),
}

/// A field of a struct or variant. Its type names the declaration's
/// generics as [`Type::Param`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The name; `None` for a positional field.
    pub name: Option<String>,
    pub ty: Type,
}

/// An enum's variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
}

/// An integer type: `Int`, or a sized one. The one list of the
/// language's integer types and their ranges, for the checker and every
/// backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntType {
    Int,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
}

impl IntType {
    /// Every integer type, `Int` first.
    pub const ALL: [IntType; 9] = [
        IntType::Int,
        IntType::I8,
        IntType::I16,
        IntType::I32,
        IntType::I64,
        IntType::U8,
        IntType::U16,
        IntType::U32,
        IntType::U64,
    ];

    /// Its name, such as `Int` or `U8`: also its runtime type tag.
    pub fn name(self) -> &'static str {
        match self {
            IntType::Int => "Int",
            IntType::I8 => "I8",
            IntType::I16 => "I16",
            IntType::I32 => "I32",
            IntType::I64 => "I64",
            IntType::U8 => "U8",
            IntType::U16 => "U16",
            IntType::U32 => "U32",
            IntType::U64 => "U64",
        }
    }

    /// The integer type named `name`.
    pub fn named(name: &str) -> Option<IntType> {
        IntType::ALL.into_iter().find(|t| t.name() == name)
    }

    /// Whether it is a sized integer type, `I8` to `U64`, rather than
    /// `Int`.
    pub fn is_sized(self) -> bool {
        self != IntType::Int
    }

    /// The number of bits in a value of the type.
    pub fn bits(self) -> u32 {
        match self {
            IntType::I8 | IntType::U8 => 8,
            IntType::I16 | IntType::U16 => 16,
            IntType::I32 | IntType::U32 => 32,
            IntType::Int | IntType::I64 | IntType::U64 => 64,
        }
    }

    /// The smallest value of the type.
    pub fn min(self) -> i128 {
        match self {
            IntType::Int | IntType::I64 => i64::MIN.into(),
            IntType::I8 => i8::MIN.into(),
            IntType::I16 => i16::MIN.into(),
            IntType::I32 => i32::MIN.into(),
            IntType::U8 | IntType::U16 | IntType::U32 | IntType::U64 => 0,
        }
    }

    /// The largest value of the type.
    pub fn max(self) -> i128 {
        match self {
            IntType::Int | IntType::I64 => i64::MAX.into(),
            IntType::I8 => i8::MAX.into(),
            IntType::I16 => i16::MAX.into(),
            IntType::I32 => i32::MAX.into(),
            IntType::U8 => u8::MAX.into(),
            IntType::U16 => u16::MAX.into(),
            IntType::U32 => u32::MAX.into(),
            IntType::U64 => u64::MAX.into(),
        }
    }
}

/// What a call reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Callee {
    /// A function in [`Program::functions`], by qualified name.
    Function(String),
    /// A body-less prelude function, which each backend implements, by
    /// qualified name: `Type.method` for a method, such as
    /// `Stdout.println`. A prelude type's implementation of a prelude
    /// trait is named the same way, such as `Int.to_string`.
    Intrinsic(IntrinsicName),
    /// A trait's method called on a value whose type only the runtime
    /// knows: in generic code, a value of a type parameter. The receiver
    /// is the first argument. A backend finds the implementation from the
    /// receiver's runtime type tag: the function `<Tag as Trait>.method`
    /// when the program has one (see [`trait_method`]), and otherwise the
    /// intrinsic `Tag.method` of a prelude implementation. Only a trait
    /// without generics is called this way.
    Trait { trait_name: String, method: String },
}

impl Callee {
    /// A call of the intrinsic `name`.
    pub fn intrinsic(name: impl Into<String>) -> Callee {
        Callee::Intrinsic(IntrinsicName::new(name))
    }
}

/// The qualified name of the intrinsic a [`Callee::Intrinsic`] reaches,
/// with a place for the backend that runs the call to keep what it found
/// for the name. The interpreter looks the name up on a call site's first
/// call and keeps its own number for the intrinsic here, so it does not
/// look the name up again on every call (#502). It is the backend's, not
/// the program's: two names are equal when their text is, kept or not.
#[derive(Debug, Clone)]
pub struct IntrinsicName {
    name: String,
    /// The name the program wrote, when the intrinsic runs as another: an
    /// `Array` method runs as the `List` method of the same name, because
    /// an array is a list at run time (ADR 0071). The name is then the
    /// `List` one, which both backends implement, and the call still
    /// answers to the written one in comparisons.
    written: Option<String>,
    resolved: OnceLock<u32>,
}

impl IntrinsicName {
    pub fn new(name: impl Into<String>) -> IntrinsicName {
        let written: String = name.into();
        match written.strip_prefix("Array.") {
            Some(method) => IntrinsicName {
                name: format!("List.{method}"),
                written: Some(written),
                resolved: OnceLock::new(),
            },
            None => IntrinsicName {
                name: written,
                written: None,
                resolved: OnceLock::new(),
            },
        }
    }

    fn answers_to(&self, other: &str) -> bool {
        self.name == other || self.written.as_deref() == Some(other)
    }

    pub fn as_str(&self) -> &str {
        &self.name
    }

    /// The number `resolve` gives for the name: `resolve` runs on the
    /// first call only, and every later call returns what it gave then.
    pub fn resolve_with(&self, resolve: impl FnOnce(&str) -> u32) -> u32 {
        *self.resolved.get_or_init(|| resolve(&self.name))
    }

    /// The number [`IntrinsicName::resolve_with`] kept, once it has run.
    pub fn resolved(&self) -> Option<u32> {
        self.resolved.get().copied()
    }
}

impl std::ops::Deref for IntrinsicName {
    type Target = str;

    fn deref(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for IntrinsicName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

impl PartialEq for IntrinsicName {
    fn eq(&self, other: &IntrinsicName) -> bool {
        self.name == other.name
    }
}

impl Eq for IntrinsicName {}

impl PartialEq<str> for IntrinsicName {
    fn eq(&self, other: &str) -> bool {
        self.answers_to(other)
    }
}

impl PartialEq<&str> for IntrinsicName {
    fn eq(&self, other: &&str) -> bool {
        self.answers_to(other)
    }
}

impl PartialEq<String> for IntrinsicName {
    fn eq(&self, other: &String) -> bool {
        self.answers_to(other)
    }
}

/// What a [`walk`] meets.
#[derive(Debug, Clone, Copy)]
pub enum Visit<'p> {
    /// An expression, before anything inside it.
    Expr(&'p Expr),
    /// What a node calls, with the span the call is reported at: a call's
    /// callee, a `?`'s conversion, a function used as a value, or an
    /// interpolation hole's `Display`.
    Callee(&'p Callee, Span),
}

/// Visit `expr` and everything inside it, in the order it is evaluated:
/// each expression before its parts, a node's callee before its
/// arguments, and the statements, patterns, guards, and closure bodies
/// within. Stops at the first [`ControlFlow::Break`], and returns it.
///
/// Every pass over the checked program walks it with this, so a new node
/// kind is reached everywhere by adding it here.
pub fn walk<'p, B>(
    expr: &'p Expr,
    visit: &mut impl FnMut(Visit<'p>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    visit(Visit::Expr(expr))?;
    match &expr.kind {
        ExprKind::Unit
        | ExprKind::Str(_)
        | ExprKind::Int(..)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Local(_)
        | ExprKind::SelfValue
        | ExprKind::Length(_)
        | ExprKind::Unsupported(_) => ControlFlow::Continue(()),
        ExprKind::Interpolated(parts) => {
            for part in parts {
                if let Part::Hole { value, display, .. } = part {
                    visit(Visit::Callee(display, value.span))?;
                    walk(value, visit)?;
                }
            }
            ControlFlow::Continue(())
        }
        ExprKind::Binary { lhs, rhs, .. }
        | ExprKind::FloatBinary { lhs, rhs, .. }
        | ExprKind::Range {
            start: lhs,
            end: rhs,
        } => {
            walk(lhs, visit)?;
            walk(rhs, visit)
        }
        ExprKind::Select {
            cond,
            if_true,
            if_false,
        } => {
            walk(cond, visit)?;
            walk(if_true, visit)?;
            walk(if_false, visit)
        }
        ExprKind::Neg { operand, .. }
        | ExprKind::BitNot { operand, .. }
        | ExprKind::Not(operand)
        | ExprKind::FloatNeg(operand)
        | ExprKind::Scope(operand)
        | ExprKind::Field { base: operand, .. } => walk(operand, visit),
        ExprKind::SchedScope { sched, body } => {
            walk(sched, visit)?;
            walk(body, visit)
        }
        ExprKind::Try {
            operand, convert, ..
        } => {
            if let Some(convert) = convert {
                visit(Visit::Callee(convert, expr.span))?;
            }
            walk(operand, visit)
        }
        ExprKind::FnValue { callee: target, .. } => visit(Visit::Callee(target, expr.span)),
        ExprKind::Construct { fields: items, .. } | ExprKind::List(items) => walk_all(items, visit),
        ExprKind::Closure(closure) => walk(&closure.body, visit),
        ExprKind::CallValue { callee, args } => {
            walk(callee, visit)?;
            walk_all(args, visit)
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            walk(cond, visit)?;
            walk(then_branch, visit)?;
            match else_branch {
                Some(else_branch) => walk(else_branch, visit),
                None => ControlFlow::Continue(()),
            }
        }
        ExprKind::Call { callee, args, .. } | ExprKind::MutatingCall { callee, args, .. } => {
            visit(Visit::Callee(callee, expr.span))?;
            walk_all(args, visit)
        }
        ExprKind::Match { scrutinee, arms } => {
            walk(scrutinee, visit)?;
            for arm in arms {
                walk_pattern(&arm.pattern, visit)?;
                if let Some(guard) = &arm.guard {
                    walk(guard, visit)?;
                }
                walk(&arm.body, visit)?;
            }
            ControlFlow::Continue(())
        }
        ExprKind::Block { stmts, value } => {
            for stmt in stmts {
                walk_stmt(stmt, visit)?;
            }
            match value {
                Some(value) => walk(value, visit),
                None => ControlFlow::Continue(()),
            }
        }
    }
}

fn walk_all<'p, B>(
    exprs: &'p [Expr],
    visit: &mut impl FnMut(Visit<'p>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    for expr in exprs {
        walk(expr, visit)?;
    }
    ControlFlow::Continue(())
}

fn walk_pattern<'p, B>(
    pattern: &'p Pattern,
    visit: &mut impl FnMut(Visit<'p>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    match pattern {
        Pattern::Wildcard | Pattern::Bind(_) => ControlFlow::Continue(()),
        Pattern::Literal(literal) => walk(literal, visit),
        Pattern::Construct { fields, .. } => {
            for field in fields {
                walk_pattern(field, visit)?;
            }
            ControlFlow::Continue(())
        }
    }
}

fn walk_stmt<'p, B>(
    stmt: &'p Stmt,
    visit: &mut impl FnMut(Visit<'p>) -> ControlFlow<B>,
) -> ControlFlow<B> {
    match stmt {
        Stmt::Expr(value) | Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
            walk(value, visit)
        }
        Stmt::Return { value, .. } => match value {
            Some(value) => walk(value, visit),
            None => ControlFlow::Continue(()),
        },
        Stmt::Break(_) | Stmt::Continue(_) => ControlFlow::Continue(()),
        Stmt::While { cond, body, .. } => {
            walk(cond, visit)?;
            walk(body, visit)
        }
        Stmt::For { iter, body, .. } => {
            walk(iter, visit)?;
            walk(body, visit)
        }
    }
}
