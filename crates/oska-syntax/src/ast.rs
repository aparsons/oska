// SPDX-License-Identifier: Apache-2.0
//! Syntax tree for Oska source. Every node carries the [`Span`] of source
//! text it was parsed from, so diagnostics and machine-applicable fixes can
//! point at exact byte ranges.
//!
//! The parser builds paths such as `Shape.Circle` or `fs.read_to_string`
//! as plain [`ExprKind::Field`] chains. Name resolution, not the parser,
//! decides which segments are modules, types, variants, or fields.

use crate::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    /// Integer literal, kept as written (digits and `_` separators).
    Int(String),
    /// Float literal, kept as written (digits, `_` separators, a
    /// fraction, an exponent).
    Float(String),
    /// String literal, split into text and interpolation holes.
    Str(Vec<StrPart>),
    /// Sink literal such as `sql"..."`. It never contains holes.
    SinkStr {
        tag: String,
        value: String,
    },
    Bool(bool),
    /// The unit value `()`.
    Unit,
    Name(Ident),
    /// The receiver `self`.
    SelfValue,
    /// `base.name`: a field, method, module member, or enum variant.
    Field {
        base: Box<Expr>,
        name: Ident,
    },
    /// `callee(args)`. A method call is a call whose callee is a `Field`.
    Call {
        callee: Box<Expr>,
        args: Vec<Arg>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// Postfix `?`.
    Try(Box<Expr>),
    /// `start..end`, which excludes `end`.
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
    },
    /// `[a, b, c]`.
    List(Vec<Expr>),
    /// `|params| body`. Whether a closure is capability-bearing is
    /// inferred later, not written here.
    Closure {
        params: Vec<ClosureParam>,
        body: Box<Expr>,
    },
    If {
        cond: Box<Expr>,
        then_block: Block,
        /// Either another `If` or a `Block` expression.
        else_branch: Option<Box<Expr>>,
    },
    Block(Block),
    /// `scope |handle| { ... }`, or `scope(sched) |handle| { ... }`, which
    /// holds `sched` (ADR 0046).
    Scope {
        /// The `Sched` the scope holds, if it names one.
        sched: Option<Box<Expr>>,
        handle: Ident,
        body: Block,
    },
    /// `match scrutinee { arms }`, with one arm per line.
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    /// An **error node** for an expression: an operand the parser found
    /// missing, or a bracket it closed itself (ADR 0066, spec #1222). It
    /// has the same rules as [`ItemKind::Error`]; its span is the token the
    /// parser could not use, or the operator that lacks its operand.
    Error,
}

/// One `match` arm: `pattern if guard => body`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternKind {
    /// `_`.
    Wildcard,
    /// An integer (optionally negated), string, boolean, or `()` literal.
    Literal(Expr),
    /// A bare name, which binds the matched value.
    Binding(Ident),
    /// `Some(x)`, `Shape.Circle(radius: r)`, or a path alone such as
    /// `Shape.Empty`. Mirrors call-style construction (ADR 0004).
    Constructor {
        path: Vec<Ident>,
        args: Vec<PatternArg>,
    },
}

/// A constructor pattern argument with an optional field label:
/// `radius: r`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternArg {
    pub label: Option<Ident>,
    pub pattern: Pattern,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    /// `~`, bitwise not.
    BitNot,
}

impl UnaryOp {
    /// The operator as written in source.
    pub fn text(self) -> &'static str {
        match self {
            Self::Neg => "-",
            Self::Not => "!",
            Self::BitNot => "~",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Implies,
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    /// `&`, bitwise and.
    BitAnd,
    /// `|`, bitwise or.
    BitOr,
    /// `^`, bitwise exclusive or.
    BitXor,
    /// `<<`, shift left.
    Shl,
    /// `>>`, logical shift right.
    Shr,
}

impl BinaryOp {
    /// The operator as written in source.
    pub fn text(self) -> &'static str {
        match self {
            Self::Implies => "implies",
            Self::Or => "||",
            Self::And => "&&",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::Shl => "<<",
            Self::Shr => ">>",
        }
    }

    /// Whether this is a bitwise or shift operator, which needs
    /// parentheses where it meets a different binary operator (`E0108`).
    pub fn is_bitwise(self) -> bool {
        matches!(
            self,
            Self::BitAnd | Self::BitOr | Self::BitXor | Self::Shl | Self::Shr
        )
    }

    /// Whether this is a shift, `<<` or `>>`.
    pub fn is_shift(self) -> bool {
        matches!(self, Self::Shl | Self::Shr)
    }
}

/// A call argument with an optional label: `copy(src: a, dst: b)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arg {
    pub label: Option<Ident>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrPart {
    /// Literal text with escapes resolved. The span covers the raw source
    /// text, escapes included.
    Text { value: String, span: Span },
    /// An interpolation hole: a name or field path, such as `{user.name}`.
    Hole { path: Vec<Ident>, span: Span },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureParam {
    pub name: Ident,
    pub ty: Option<Type>,
}

/// A `{ ... }` block. Its value is the value of its last statement if that
/// statement is an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StmtKind {
    /// `let` (immutable) or `var` (mutable). The initializer is required.
    Let {
        mutable: bool,
        name: Ident,
        ty: Option<Type>,
        value: Expr,
    },
    /// `target = value`. `target` is a name, `self`, or a field chain.
    Assign {
        target: Expr,
        value: Expr,
    },
    Return(Option<Expr>),
    Break,
    Continue,
    For {
        binding: Ident,
        iter: Expr,
        body: Block,
    },
    While {
        cond: Expr,
        body: Block,
    },
    Expr(Expr),
    /// An **error node** for a statement: the line text the parser could
    /// not read (ADR 0066, spec #1222). It has the same rules as
    /// [`ItemKind::Error`]; its statement's span covers the unread text.
    Error {
        /// The variable of a `let` or `var` that failed to parse after its
        /// name, so later uses of it are not reported as unknown.
        binds: Option<Ident>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    /// `a.b.C<T, U>`.
    Path {
        segments: Vec<Ident>,
        args: Vec<Type>,
    },
    /// `()`.
    Unit,
    /// An integer literal in a type argument list: the length in
    /// `Array<U8, 32>` (ADR 0071). The digits as written.
    Length(String),
    /// A length written as arithmetic in a type argument list: the `2 * K`
    /// in `Array<U8, 2 * K + 2>` (ADR 0071). The parser accepts the five
    /// arithmetic operators so the checker can refuse `-`, `/` and `%`
    /// with a clear error; only `+` and `*` make a length.
    LengthExpr {
        op: BinaryOp,
        lhs: Box<Type>,
        rhs: Box<Type>,
    },
    /// `fn(T) -> U`, or `cap fn(T) -> U` when it may capture capabilities.
    /// A missing return type means `()`.
    Fn {
        cap: bool,
        params: Vec<Type>,
        return_type: Option<Box<Type>>,
    },
}

/// A whole source file: its items in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub items: Vec<Item>,
    pub span: Span,
}

impl Module {
    /// Whether the tree holds an [error node](ItemKind::Error). A tree
    /// that does is for reading only: build, run and test refuse it (ADR
    /// 0066).
    pub fn has_error_node(&self) -> bool {
        !self.error_node_spans().is_empty()
    }

    /// The span of every [error node](ItemKind::Error), in source order, at
    /// the top level or among the methods of an `impl` or `trait`. This is
    /// the one walk; the match names every kind, so a new kind that holds
    /// items must say here whether it can hold an error node.
    pub fn error_node_spans(&self) -> Vec<Span> {
        fn items(list: &[Item], spans: &mut Vec<Span>) {
            for item in list {
                match &item.kind {
                    ItemKind::Error => spans.push(item.span),
                    ItemKind::Impl(decl) => items(&decl.methods, spans),
                    ItemKind::Trait(decl) => items(&decl.methods, spans),
                    ItemKind::Fn(decl) => {
                        for r in &decl.requires {
                            expr(&r.cond, spans);
                        }
                        for e in &decl.ensures {
                            expr(&e.cond, spans);
                        }
                        if let Some(b) = &decl.body {
                            block(b, spans);
                        }
                    }
                    ItemKind::Const(decl) => expr(&decl.value, spans),
                    ItemKind::Test(decl) => block(&decl.body, spans),
                    ItemKind::Use(_) | ItemKind::Struct(_) | ItemKind::Enum(_) => {}
                }
            }
        }
        fn block(b: &Block, spans: &mut Vec<Span>) {
            for s in &b.stmts {
                match &s.kind {
                    StmtKind::Error { .. } => spans.push(s.span),
                    StmtKind::Let { value, .. } => expr(value, spans),
                    StmtKind::Assign { target, value } => {
                        expr(target, spans);
                        expr(value, spans);
                    }
                    StmtKind::Return(value) => {
                        if let Some(v) = value {
                            expr(v, spans);
                        }
                    }
                    StmtKind::For { iter, body, .. } => {
                        expr(iter, spans);
                        block(body, spans);
                    }
                    StmtKind::While { cond, body } => {
                        expr(cond, spans);
                        block(body, spans);
                    }
                    StmtKind::Expr(e) => expr(e, spans),
                    StmtKind::Break | StmtKind::Continue => {}
                }
            }
        }
        fn expr(e: &Expr, spans: &mut Vec<Span>) {
            match &e.kind {
                ExprKind::Int(_)
                | ExprKind::Float(_)
                | ExprKind::Str(_)
                | ExprKind::SinkStr { .. }
                | ExprKind::Bool(_)
                | ExprKind::Unit
                | ExprKind::Name(_)
                | ExprKind::SelfValue => {}
                ExprKind::Error => spans.push(e.span),
                ExprKind::Field { base, .. } => expr(base, spans),
                ExprKind::Call { callee, args } => {
                    expr(callee, spans);
                    for a in args {
                        expr(&a.value, spans);
                    }
                }
                ExprKind::Unary { operand, .. } => expr(operand, spans),
                ExprKind::Binary { lhs, rhs, .. } => {
                    expr(lhs, spans);
                    expr(rhs, spans);
                }
                ExprKind::Try(inner) => expr(inner, spans),
                ExprKind::Range { start, end } => {
                    expr(start, spans);
                    expr(end, spans);
                }
                ExprKind::List(list) => {
                    for x in list {
                        expr(x, spans);
                    }
                }
                ExprKind::Closure { body, .. } => expr(body, spans),
                ExprKind::If {
                    cond,
                    then_block,
                    else_branch,
                } => {
                    expr(cond, spans);
                    block(then_block, spans);
                    if let Some(x) = else_branch {
                        expr(x, spans);
                    }
                }
                ExprKind::Block(b) => block(b, spans),
                ExprKind::Scope { sched, body, .. } => {
                    if let Some(x) = sched {
                        expr(x, spans);
                    }
                    block(body, spans);
                }
                ExprKind::Match { scrutinee, arms } => {
                    expr(scrutinee, spans);
                    for arm in arms {
                        if let Some(g) = &arm.guard {
                            expr(g, spans);
                        }
                        expr(&arm.body, spans);
                    }
                }
            }
        }
        let mut spans = Vec::new();
        items(&self.items, &mut spans);
        spans.sort_by_key(|s| s.start);
        spans
    }
}

/// A top-level declaration. Modules contain only items: there is no
/// module-level code that runs on load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Declared `pub`, `pub(pkg)`, or neither.
    pub visibility: Visibility,
    /// Attributes written before the item, in source order.
    pub attributes: Vec<Attribute>,
    pub kind: ItemKind,
    /// Covers the item's attributes, if any, through its end.
    pub span: Span,
}

/// Who may use an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Visibility {
    /// No marker: only its own module.
    Private,
    /// `pub(pkg)`: every module of its package.
    Package,
    /// `pub`: every module of its package, and part of the package's API.
    Public,
}

impl Item {
    /// Declared `pub`: part of the package's API.
    pub fn is_public(&self) -> bool {
        self.visibility == Visibility::Public
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Fn(FnDecl),
    Use(UseDecl),
    Const(ConstDecl),
    Test(TestDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Impl(ImplDecl),
    Trait(TraitDecl),
    /// An **error node**: source text the parser could not read (ADR
    /// 0066). A tree that holds one is for
    /// reading only: `oskac build`, `run` and `test` refuse it
    /// (`E0171`). Its item's span covers the unread text.
    Error,
}

/// `trait Name<generics> { methods }`. A method either ends after its
/// signature or has a default body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitDecl {
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    /// The methods, in source order. Each is an [`ItemKind::Fn`] item.
    pub methods: Vec<Item>,
    /// The associated lengths, `const EK: Int` (ADR 0071, amendment), in
    /// source order. Each has no value here.
    pub lengths: Vec<AssocLength>,
}

/// An associated length: `const EK: Int` in a trait (no `value`), or
/// `const EK = 1184` in an impl (`value` is the length as a type argument:
/// a literal, an associated length `A.EK`, or a sum or product of them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssocLength {
    pub name: Ident,
    pub value: Option<Type>,
    pub span: Span,
}

/// `impl<generics> Type { methods }`, or `impl<generics> Trait for Type
/// { methods }` for a trait implementation. An `impl` block is never `pub`;
/// each method carries its own visibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplDecl {
    pub generics: Vec<GenericParam>,
    /// The implemented trait, for `impl Trait for Type`.
    pub trait_ref: Option<Type>,
    /// The type the methods belong to.
    pub target: Type,
    /// The methods, in source order. Each is an [`ItemKind::Fn`] item, so it
    /// carries its own `pub` and attributes.
    pub methods: Vec<Item>,
    /// The associated lengths this impl gives, `const EK = 1184`, in source
    /// order (ADR 0071, amendment).
    pub lengths: Vec<AssocLength>,
}

/// `test "a descriptive name" { body }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestDecl {
    /// The name as written: always an [`ExprKind::Str`] literal.
    pub name: Expr,
    pub body: Block,
}

/// `const NAME: T = expr`. The type and value are required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstDecl {
    pub name: Ident,
    pub ty: Type,
    pub value: Expr,
}

/// `use a.b` imports the module `b`; `use a.b.{X, y}` imports the names
/// `X` and `y` from `a.b`. There are no glob or renaming imports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseDecl {
    /// The dotted path, without the brace group.
    pub path: Vec<Ident>,
    /// The names in the brace group, or `None` without one.
    pub names: Option<Vec<Ident>>,
}

/// `#[name]` or `#[name(args)]`. The set of names is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: Ident,
    /// Empty when the attribute has no parentheses.
    pub args: Vec<Arg>,
    pub span: Span,
}

/// `fn name<generics>(params) -> ret requires ... ensures |r| ... { body }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnDecl {
    pub name: Ident,
    pub generics: Vec<GenericParam>,
    /// The `self` or `var self` receiver, which can only come first.
    pub receiver: Option<SelfParam>,
    /// The parameters after the receiver.
    pub params: Vec<Param>,
    /// A missing return type means `()`.
    pub return_type: Option<Type>,
    /// `requires` clauses, in source order.
    pub requires: Vec<Requires>,
    /// `ensures |r| ...` clauses, in source order.
    pub ensures: Vec<Ensures>,
    /// Absent only for a trait method without a default body.
    pub body: Option<Block>,
}

/// A method's receiver: `self`, `var self` for a mutating method, or
/// `own self` for a method that consumes the value (ADR 0082).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfParam {
    /// `true` for `var self`.
    pub mutable: bool,
    /// `true` for `own self`.
    pub consuming: bool,
    pub span: Span,
}

/// The use-once marker of a type declaration (ADR 0082).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseOnce {
    /// `affine`: the value may be dropped, and its `drop` then runs.
    Affine,
    /// `linear`: the value must be consumed on every path.
    Linear,
}

/// A generic parameter with its inline bounds: `T: Eq + Hash`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericParam {
    pub name: Ident,
    /// A length parameter, `const N: Int` (ADR 0071), which has no bounds.
    pub is_const: bool,
    /// Empty when the parameter is unbounded.
    pub bounds: Vec<Type>,
    pub span: Span,
}

/// A `requires cond` clause. The span covers the keyword and condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requires {
    pub cond: Expr,
    pub span: Span,
}

/// An `ensures |binding| cond` clause, where `binding` names the return
/// value. The span covers the keyword and condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ensures {
    pub binding: Ident,
    pub cond: Expr,
    pub span: Span,
}

/// A function parameter, `name: Type`. Capabilities are ordinary
/// parameters, so a function's authority can be read from these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// `ref name: T`: a read-only borrow for the length of the call.
    pub by_ref: bool,
    pub name: Ident,
    pub ty: Type,
    pub span: Span,
}

/// `struct Name { fields }` or `struct Name(fields)`, optionally `cap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructDecl {
    /// Declared `cap struct`: the type may hold capabilities.
    pub cap: bool,
    /// `affine` or `linear` before `struct` (ADR 0082).
    pub use_once: Option<UseOnce>,
    pub name: Ident,
    /// Empty when the type is not generic.
    pub generics: Vec<GenericParam>,
    pub fields: Fields,
}

/// The fields of a struct or enum variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fields {
    /// `{ a: T, b: U }`. Every field has a name.
    Named(Vec<Field>),
    /// `(T, U)`. No field has a name.
    Positional(Vec<Field>),
    /// No fields at all, as in the variant `None`. Only enum variants
    /// take this form.
    Unit,
}

/// A declared field: `pub name: Type`, or just `Type` when positional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// Declared `pub`. Fields are private by default.
    pub public: bool,
    /// Present for named fields, absent for positional ones.
    pub name: Option<Ident>,
    pub ty: Type,
    pub span: Span,
}

/// `enum Name { variants }`, optionally `cap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDecl {
    /// Declared `cap enum`: the type may hold capabilities.
    pub cap: bool,
    /// `affine` or `linear` before `enum` (ADR 0082).
    pub use_once: Option<UseOnce>,
    pub name: Ident,
    /// Empty when the type is not generic.
    pub generics: Vec<GenericParam>,
    pub variants: Vec<Variant>,
}

/// An enum variant: `Some(T)`, `Circle { radius: Int }`, or `None`. Its
/// fields never carry `pub`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: Ident,
    pub fields: Fields,
    pub span: Span,
}
