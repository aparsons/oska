// SPDX-License-Identifier: Apache-2.0
//! Checking function bodies: local, bidirectional type inference.
//!
//! Each body gets a fresh [`Body`] with its own inference context, so
//! nothing is inferred across function boundaries. Every expression is
//! checked by [`Body::expr`], which takes an optional expected type and
//! returns the expression's type:
//!
//! - [`Body::check`] checks an expression against a type it must have,
//!   reporting a single mismatch (`E0220`) when it doesn't.
//! - [`Body::infer`] finds an expression's type with no expectation.
//!
//! An expression that fails gets [`Ty::Error`], which unifies with
//! everything, so one mistake produces one diagnostic.
//!
//! Extension points for later stages:
//!
//! - **Calls and methods:** in `body/calls.rs`. Every callee becomes a
//!   `Callable`, applied by [`Body::apply`]. Method calls
//!   ([`Body::method_call`]) try the type's own `impl`, then its traits;
//!   on a generic parameter, only its bounds' traits.
//! - **Audit sites:** in `body/audit.rs`. Each method call is checked
//!   against the table of audited prelude methods (`.assume_trusted()`,
//!   `.expose()`),
//!   and a match is recorded at the call.
//! - **`?` and the `Result` discipline:** in `body/results.rs`.
//!   [`Body::try_expr`] converts errors when the function's error type
//!   implements `From<E>` ([`Body::converts_from`]), and
//!   [`Body::expr_stmt`] sees every expression whose value is discarded.
//! - **Patterns and `match`:** in `body/patterns.rs`. Patterns are checked
//!   against the scrutinee's type, then lowered for the usefulness check
//!   (`usefulness.rs`) that finds missing and unreachable arms.
//! - **Traits:** [`Body::implements`] answers whether a type implements a
//!   trait, through a generic parameter's bounds or an `impl`.
//! - **Closures:** [`Body::closure`]. Locals are a stack, so a closure's
//!   captures are the names it resolves below the stack height at which
//!   the closure's parameters were pushed (plus `self`). Each closure
//!   being checked has a frame recording them; a closure that captures a
//!   capability-bearing value is a `cap fn`. Unification itself enforces
//!   that a `cap fn` never flows into a plain `fn` (`infer.rs`), so every
//!   route a value takes is covered; [`Body::mismatch`] reports it.
//!   A closure that captures a `Scope` handle, or a value holding one, is
//!   **scoped** the same way: unification keeps it out of unscoped `fn`
//!   slots (returns, fields, user function parameters), and a `scope`
//!   block rejects a value, or an outer `var`, that ends up holding one
//!   (`E0292`). An outer `var` that could already hold a handle is
//!   checked by what is written to it: a write that mentions a local of
//!   the block holding a `Scope` is an escape ([`Body::mentioning`]).

use oska_syntax::ast::{
    BinaryOp, Block, ClosureParam, Expr, ExprKind, FnDecl, Ident, ItemKind, Module, StmtKind,
    StrPart, Type, UnaryOp,
};
use oska_syntax::{Applicability, Diagnostic, Edit, Span};

use crate::authority::{self, capability_bearing};
use crate::codes;
use crate::collect::Decls;
use crate::decl_rules;
use crate::infer::{Infer, Mismatch};
use crate::items::FnSig;
use crate::items::{Bound, GenericKey, ImplInfo, Items, Lower};
use crate::prelude::{self, StdModule};
use crate::program::lower::{Resolution, Resolutions, Signature, Typing};
use crate::program::{self, Callee, Construct};
use crate::resolve;
use crate::suggest;
use crate::ty::{self, Cap, Class, Label, Trust, Ty};
use crate::{Attenuation, AuditSite, FnOrTest, TestName};

pub(crate) mod attenuation;
mod audit;
mod calls;
mod ceiling;
mod derived;
mod flow_path;
mod patterns;
mod privacy;
mod purity;
mod removed;
mod results;
mod secrets;
mod sinks;

use secrets::Operands;

/// What checking bodies finds: diagnostics, the audit sites a reviewer
/// must see (`body/audit.rs`), and what each name and call resolved to,
/// from which the checked program is lowered (`program/lower.rs`).
#[derive(Debug, Default)]
pub struct Findings {
    pub diagnostics: Vec<Diagnostic>,
    pub audit: Vec<AuditSite>,
    /// The capability attenuations (`body/attenuation.rs`).
    pub attenuations: Vec<Attenuation>,
    pub resolutions: Resolutions,
    /// The type of every expression and binding, and the type arguments
    /// of every generic call, for the checked program.
    pub typing: Typing,
    /// What bodies assume of their type parameters, and how they
    /// instantiate type parameters, for `instantiation.rs`.
    pub assumed: Vec<crate::instantiation::Assumed>,
    pub instances: Vec<crate::instantiation::Instance>,
    /// The function or test whose body is being checked, named as the
    /// authority report names it. Empty outside both.
    pub function: FnOrTest,
    /// Which module each part of the source is in; none for a single
    /// file (`link.rs`).
    pub modules: crate::link::Modules,
    /// The module of the item being checked.
    pub module: String,
    /// Every struct field some code reads, as `(struct key, field
    /// index)`: by a field access other than `let _ = value.field`, or
    /// through a `match` pattern, by reading the name the pattern binds
    /// it to or by matching it against a nested pattern. Unused authority in `cap struct` fields
    /// (`unused_authority.rs`) is a field missing here.
    pub field_reads: std::collections::HashSet<(String, usize)>,
    /// The build's embedded-asset names (`CheckOptions::embedded_assets`,
    /// ADR 0060), which `std.embedded.asset`'s literal argument is
    /// checked against (`body/calls.rs`).
    pub embedded_assets: Vec<String>,
}

/// Check every function, method, constant, and test body in `module`. A
/// test body sees `t`, and nothing else beyond pure code.
pub fn module(src: &str, module: &Module, decls: &Decls, items: &Items, out: &mut Findings) {
    for item in &module.items {
        out.module = out.modules.at(item.span.start).to_string();
        match &item.kind {
            ItemKind::Fn(f) => {
                out.function = FnOrTest::Fn(out.modules.function_name(
                    item.span.start,
                    None,
                    &f.name.name,
                ));
                function(src, f, Lower::new(decls), items, out);
            }
            ItemKind::Impl(imp) => {
                let lower = Lower::new(decls).with_generics(&imp.generics);
                let target = lower.ty(&imp.target);
                let lower = lower.with_self(target);
                for method in &imp.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        out.function = FnOrTest::Fn(authority::impl_method_name(
                            &out.modules,
                            items,
                            item,
                            imp,
                            method,
                            f,
                        ));
                        function(src, f, lower.clone(), items, out);
                    }
                }
            }
            ItemKind::Trait(t) => {
                // Inside its own trait, `Self` implements the trait.
                let lower = Lower::new(decls)
                    .with_generics(&t.generics)
                    .with_self(Ty::Param(ty::SELF.into()))
                    .with_key(ty::SELF, GenericKey(t.name.span))
                    .with_bound(Bound {
                        param: ty::SELF.to_string(),
                        trait_name: t.name.name.clone(),
                        args: t
                            .generics
                            .iter()
                            .map(|g| Ty::Param(g.name.name.as_str().into()))
                            .collect(),
                    });
                for method in &t.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        out.function = FnOrTest::Fn(out.modules.function_name(
                            method.span.start,
                            Some(&t.name.name),
                            &f.name.name,
                        ));
                        function(src, f, lower.clone(), items, out);
                    }
                }
            }
            ItemKind::Const(c) => {
                out.function = FnOrTest::default();
                let lower = Lower::new(decls);
                let ty = lower.ty(&c.ty);
                let mut body = Body::new(src, items, lower, Ty::Unit, out);
                body.check(&c.value, &ty);
                body.finish(flow_path::Root::Const(&c.value));
            }
            ItemKind::Test(test) => {
                // The report names a test by its name (#150), or by its
                // line when the name has no text.
                out.function = FnOrTest::Test(
                    match crate::items::literal_text(&test.name).filter(|name| !name.is_empty()) {
                        Some(name) => TestName::Named(name),
                        None => TestName::Unnamed {
                            line: out.modules.line_at(src, item.span.start),
                        },
                    },
                );
                let mut body = Body::new(src, items, Lower::new(decls), Ty::Unit, out);
                body.bind("t", Ty::named(ty::TEST_CONTEXT), Binding::Param);
                // A test produces no value: its last expression is a
                // statement like the others.
                body.block(&test.body, None, false);
                body.finish(flow_path::Root::Test(&test.body));
            }
            // The checker says nothing about the text of an error node.
            ItemKind::Struct(_) | ItemKind::Enum(_) | ItemKind::Use(_) | ItemKind::Error => {}
        }
    }
}

/// Check one function body against its signature. `lower` has the
/// enclosing impl's or trait's generics and `Self` in scope.
fn function(src: &str, f: &FnDecl, lower: Lower, items: &Items, out: &mut Findings) {
    if f.body.is_none() && f.requires.is_empty() && f.ensures.is_empty() {
        return;
    }
    let lower = lower.with_generics(&f.generics);
    let sig = lower.signature(f, &[], lower.self_ty.clone());
    out.typing.signatures.insert(
        f.name.span,
        Signature {
            self_ty: lower.self_ty.clone(),
            params: sig.params.iter().map(|(_, ty)| ty.clone()).collect(),
            ret: sig.ret.clone(),
        },
    );
    let mut body = Body::new(src, items, lower, sig.ret.clone(), out);
    if let Some(receiver) = &f.receiver {
        body.receiver = Some(SelfBinding {
            ty: sig.self_ty.clone().unwrap_or(Ty::Error),
            mutable: receiver.mutable,
            span: receiver.span,
        });
    }
    for (name, ty) in &sig.params {
        body.bind(name, ty.clone(), Binding::Param);
    }
    let ret = sig.ret.clone();
    for clause in &f.requires {
        body.contract("requires", &clause.cond);
    }
    for clause in &f.ensures {
        let height = body.locals.len();
        body.typed(clause.binding.span, &ret);
        body.bind(&clause.binding.name, ret.clone(), Binding::Param);
        body.contract("ensures", &clause.cond);
        body.locals.truncate(height);
    }
    if let Some(block) = &f.body {
        body.block(block, Some(&ret), true);
    }
    body.finish(flow_path::Root::Fn(f));
    let found = crate::moves::check(items, f, &out.typing);
    out.diagnostics.extend(found.diagnostics);
    out.typing.moves.extend(found.moves);
}

/// How a local was introduced, which decides whether it can be mutated.
#[derive(Debug, Clone, Copy)]
enum Binding {
    /// `let`, with the span of the `let` keyword for the fix to `var`.
    Let(Span),
    Var,
    Param,
    /// A `for` loop variable.
    Loop,
    /// Bound by a `match` pattern or a `scope` handle.
    Pattern,
}

#[derive(Debug)]
struct Local {
    name: String,
    ty: Ty,
    binding: Binding,
    /// The struct field a `match` pattern bound this local to, as
    /// `(struct key, field index)`: reading the local reads the field.
    field: Option<(String, usize)>,
}

/// The method's receiver, `self` or `var self`.
#[derive(Debug)]
struct SelfBinding {
    ty: Ty,
    mutable: bool,
    span: Span,
}

/// How a call's argument labels are checked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Labels {
    /// A function call: labels are optional and must match the parameter.
    Optional,
    /// Construction of named fields: every label is required, in order.
    Required,
    /// Construction of positional fields: no labels.
    None,
}

/// A callable thing, already instantiated: its parameters (with names,
/// when it has them), result type, and how labels are checked.
struct Callable {
    description: String,
    params: Vec<(Option<String>, Ty)>,
    ret: Ty,
    labels: Labels,
    /// The callee's bounds, instantiated: each type must implement its
    /// bound's trait. (The bound's `param` names the generic it came
    /// from.)
    obligations: Vec<(Ty, Bound)>,
    /// A pure function as declared: no parameter, the receiver included,
    /// is capability-bearing. Constructors are pure; a closure is pure
    /// unless it is a `cap fn`. A generic callee can still be impure at a
    /// call, once its parameters are instantiated (see [`Body::apply`]).
    pure: bool,
    /// For a method: the type of its receiver, instantiated.
    receiver: Option<Ty>,
    /// For a `#[follows_trust]` operation or a generic callee: the trust
    /// variable that every text type in its result has. The receiver and
    /// text arguments of a `#[follows_trust]` operation join into it, and
    /// so do the `type_args` of a generic one.
    joined: Option<Label>,
    /// For a generic callee: what its generics (and, for a trait method
    /// called qualified, its `Self`) are instantiated with. Once the
    /// arguments are checked, the trust of every text type in them joins
    /// into `joined`, so a generic never launders untrusted text: `T`'s
    /// text can come back out as a fixed `String` only through `T`'s
    /// operations, such as `Display.to_string` or interpolation.
    type_args: Vec<Ty>,
    /// What a call reaches, for the checked program: the function or
    /// intrinsic when the callable is one, `None` for a constructor or a
    /// closure.
    target: Option<Callee>,
    /// What a constructor builds, for the checked program.
    construct: Option<Construct>,
    /// What the callee's generics are instantiated with, in the order of
    /// its signature's generics, for the checked program. Unlike
    /// `type_args`, it holds nothing else.
    instance: Vec<Ty>,
    /// For a body-less prelude or `std` function: its name. Its `Int`
    /// parameters are known by name (see [`Body::argument`]), which a
    /// module's own function of the same name does not share.
    intrinsic: Option<String>,
    /// The type of the first argument, when it was checked already: a
    /// qualified call of a method with one `impl` per type argument, as
    /// `Secret.rotl(k, 3)`, checks its receiver to choose the `impl`.
    checked_first: Option<Ty>,
    /// A method of the prelude's `Map` (`"Map"`) or `Set` (`"Set"`): its `Eq`
    /// and `Hash` bounds on the key or item type are `E0266`.
    map_key: Option<&'static str>,
}

/// What `base.name` names when `base` is not a value.
enum QualifiedPath {
    /// A module's export, by its key (see [`Decls::prelude_key`]).
    Export(String),
    /// A member of the type with this key: a variant, an associated
    /// function, or a method.
    Member(String),
    /// Nothing, already reported.
    Reported,
}

/// The state of checking one body.
pub struct Body<'c, 'd, 'a> {
    /// The module's source, for fixes that match its layout.
    src: &'c str,
    items: &'c Items,
    lower: Lower<'d, 'a>,
    infer: Infer,
    /// What checking the bodies has found so far.
    out: &'c mut Findings,
    /// Locals in scope, innermost last. Shadowing pushes a new one.
    locals: Vec<Local>,
    receiver: Option<SelfBinding>,
    /// The type `return` must produce: the function's or the innermost
    /// closure's.
    ret: Ty,
    loop_depth: usize,
    /// Unannotated `let` and `var` bindings, checked for unsolved types at
    /// the end of the body.
    inferred_lets: Vec<(Ident, Ty)>,
    /// The closures being checked, innermost last.
    closures: Vec<ClosureFrame>,
    /// The `scope` blocks being checked, innermost last.
    scope_blocks: Vec<ScopeBlock>,
    /// The locals each value being written mentions, innermost last: a
    /// local resolved while one is open is added to every one
    /// ([`Body::mentioning`]).
    mentions: Vec<Vec<usize>>,
    /// Where this body's diagnostics start in `out`.
    first_diagnostic: usize,
    /// What flow paths need to know about each call.
    calls: flow_path::Calls,
    /// Each refused classification: where, and the level refused.
    refused_levels: Vec<(Span, crate::ty::Class)>,
    /// For each secret error whose value is known: the error's span and
    /// the value's, for its flow path.
    refused_secrets: Vec<(Span, Span)>,
    /// Checking a contract clause, where only pure functions may be
    /// called.
    in_contract: bool,
    /// The name of the field that `let _ = value.field` discards while
    /// its value is checked: discarding a field is not reading it.
    discarded_field: Option<Span>,
    /// Inferring the target of an assignment, where no method call can
    /// be written.
    in_target: bool,
    /// A method name from another language that was just reported: the
    /// index of the diagnostic and the Oska method, which is suggested
    /// only if the call's arguments fit it.
    foreign_call: Option<(usize, FnSig)>,
    /// Resolutions that depend on a type inference may not have solved
    /// yet, recorded by [`Body::finish`] once the whole body is checked.
    deferred: Vec<(Span, Ty, Deferred)>,
    /// The type of each expression and binding checked, by span, and the
    /// type arguments of each generic call: recorded once the body's
    /// types are solved, in [`Body::finish`].
    typed: Vec<(Span, Ty)>,
    typed_args: Vec<(Span, Vec<Ty>)>,
    /// The `Secret.new` calls whose `let` writes `Secret<Float>`: the
    /// resolver already reported that type (`E0357`), so the call is not
    /// reported again.
    secret_float_written: Vec<Span>,
    /// Closures that captured nothing capability-bearing, but captured a
    /// value whose type was not yet solved. [`Body::finish`] makes each a
    /// `cap fn` if a capture turned out capability-bearing.
    open_closures: Vec<OpenClosure>,
    /// What the body assumes of its type parameters and how it
    /// instantiates others, and what its contracts reach, settled once its
    /// types are solved (`body/purity.rs`).
    uses: purity::Uses,
    /// The types whose derived `Hash` is being decided, so that a recursive
    /// type does not decide itself forever.
    deriving: std::cell::RefCell<Vec<Ty>>,
}

/// A closure whose capability flag waits for its captures' types.
struct OpenClosure {
    /// Its capability variable.
    cap: Cap,
    span: Span,
    /// Each captured name (`self` for the receiver) with its type.
    captures: Vec<(String, Ty)>,
}

/// A resolution recorded once the body's types are solved.
#[derive(Debug, Clone, Copy)]
enum Deferred {
    /// Integer arithmetic: the operands' integer type.
    Int,
    /// `==` or `!=`: whether the operands are of a built-in type.
    Equality,
    /// `<`, `<=`, `>` or `>=` on an `Option` or `List`: its `Ord.cmp`.
    Order,
    /// An interpolation hole: the `Display` implementation of its type.
    Display,
    /// `Secret.new`: the secret it makes, which must be one of the types
    /// code may make a secret of.
    SecretNew,
}

/// A `scope` block being checked, and what it may have stored outside
/// itself.
struct ScopeBlock {
    /// The index of its handle in the locals: a local at or above it
    /// belongs to the block, one below it outlives the block.
    handle: usize,
    /// Each write, inside the block, to a `var` from outside it (or to
    /// `self`) of a value that mentions a local of the block: the `var`'s
    /// name, and the local's type. When that type holds a `Scope`, the
    /// block's handle may outlive it.
    kept: Vec<(String, Ty)>,
}

/// A closure being checked, and what it captures so far.
struct ClosureFrame {
    /// The number of locals in scope where the closure starts: a local
    /// below this height is a capture.
    height: usize,
    /// Each captured name (`self` for the receiver) with its type.
    captures: Vec<(String, Ty)>,
    /// The slot of each captured local, for the checked program.
    slots: Vec<usize>,
    /// Whether it captures `self`.
    receiver: bool,
}

impl<'c, 'd, 'a> Body<'c, 'd, 'a> {
    fn new(
        src: &'c str,
        items: &'c Items,
        lower: Lower<'d, 'a>,
        ret: Ty,
        out: &'c mut Findings,
    ) -> Self {
        Body {
            src,
            items,
            lower,
            infer: Infer::default(),
            first_diagnostic: out.diagnostics.len(),
            calls: Default::default(),
            refused_levels: Vec::new(),
            refused_secrets: Vec::new(),
            out,
            locals: Vec::new(),
            receiver: None,
            ret,
            loop_depth: 0,
            inferred_lets: Vec::new(),
            closures: Vec::new(),
            scope_blocks: Vec::new(),
            mentions: Vec::new(),
            in_contract: false,
            discarded_field: None,
            in_target: false,
            foreign_call: None,
            deferred: Vec::new(),
            typed: Vec::new(),
            typed_args: Vec::new(),
            secret_float_written: Vec::new(),
            open_closures: Vec::new(),
            uses: purity::Uses::default(),
            deriving: std::cell::RefCell::default(),
        }
    }

    /// Resolve a type written in the body: an unknown name (`E0200`) and
    /// misuse of `Untrusted<...>` (`E0320`), as in a signature.
    fn check_written(&mut self, written: &Type) {
        resolve::written_type(
            written,
            self.lower.decls(),
            &self.lower.generics,
            &self.lower.const_generics,
            self.lower
                .bounds
                .iter()
                .map(|b| (b.param.clone(), b.trait_name.clone()))
                .collect(),
            self.lower.self_ty.is_some() || self.lower.generics.iter().any(|g| g == ty::SELF),
            &mut self.out.diagnostics,
        );
    }

    fn decls(&self) -> &'d Decls<'a> {
        self.lower.decls()
    }

    /// Record what the node at `span` resolved to, for the checked
    /// program.
    fn record(&mut self, span: Span, resolution: Resolution) {
        self.out.resolutions.insert(span, resolution);
    }

    fn error(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        self.out
            .diagnostics
            .push(Diagnostic::new(code, message, span));
    }

    /// Record that the expression or binding at `span` has type `ty`,
    /// once it is solved.
    fn typed(&mut self, span: Span, ty: &Ty) {
        self.typed.push((span, ty.clone()));
    }

    /// Record that the call or function value at `span` instantiates its
    /// callee's generics with `args`, once they are solved.
    fn typed_args(&mut self, span: Span, args: Vec<Ty>) {
        self.typed_args.push((span, args));
    }

    /// Record the types and type arguments, now that the body's types
    /// are solved. One that is still not solved is left out, and the
    /// checked program lists it as unsolved.
    fn record_types(&mut self) {
        for (span, ty) in std::mem::take(&mut self.typed) {
            let ty = self.infer.resolve(&ty);
            if !ty.has_vars() {
                self.out.typing.types.insert(span, ty);
            }
        }
        for (span, args) in std::mem::take(&mut self.typed_args) {
            let args: Vec<Ty> = args.iter().map(|a| self.infer.resolve(a)).collect();
            if !args.iter().any(Ty::has_vars) {
                self.out.typing.type_args.insert(span, args);
            }
        }
    }

    /// Record what the node at `span` resolves to once `ty` is solved.
    fn defer(&mut self, span: Span, ty: &Ty, what: Deferred) {
        self.deferred.push((span, ty.clone(), what));
    }

    /// Record the deferred resolutions, now that the body's types are
    /// solved. A type the checked program cannot handle yet records
    /// nothing, so the node lowers to `Unsupported`.
    fn record_deferred(&mut self) {
        for (span, ty, what) in std::mem::take(&mut self.deferred) {
            let ty = self.infer.resolve(&ty);
            let resolution = match what {
                Deferred::Int => ty.integer_type().map(Resolution::Int),
                Deferred::Equality => {
                    let builtin = ty == Ty::Unit
                        || ty.is_integer()
                        || matches!(ty.head(), Some(ty::BOOL | ty::STRING));
                    if builtin {
                        Some(Resolution::Equality)
                    } else {
                        // The checker has required `Eq` of the operands.
                        self.trait_callee(&ty, ty::EQ, "eq")
                            .map(Resolution::EqualityVia)
                    }
                }
                // The checker has required `Ord` of the operands.
                Deferred::Order => self
                    .trait_callee(&ty, ty::ORD, "cmp")
                    .map(Resolution::OrderVia),
                // The checker has required `Display` of the hole.
                Deferred::Display => self
                    .trait_callee(&ty, ty::DISPLAY, "to_string")
                    .map(Resolution::Display),
                Deferred::SecretNew => {
                    if !self.secret_float_written.contains(&span) {
                        self.secret_made(&ty, span);
                    }
                    None
                }
            };
            if let Some(resolution) = resolution {
                // A `Display` or `Eq` impl may be generic.
                let via = match &resolution {
                    Resolution::Display(Callee::Function(_)) => Some(ty::DISPLAY),
                    Resolution::EqualityVia(Callee::Function(_)) => Some(ty::EQ),
                    _ => None,
                };
                if let Some((_, Some(args))) = via.and_then(|t| self.impl_of(&ty, t, &[])) {
                    self.typed_args(span, args);
                }
                self.record(span, resolution);
            }
        }
    }

    /// What a call of the method `method` of `trait_name`, which a value
    /// of type `ty` implements, reaches in the checked program:
    ///
    /// - on a generic parameter, the impl for the value's runtime type
    ///   tag ([`Callee::Trait`]);
    /// - on a prelude type, for a prelude trait, the intrinsic
    ///   `Type.method`, such as `Int.to_string`;
    /// - otherwise the module's impl, `<Type as Trait>.method`.
    ///
    /// `None` for a generic trait, whose impl the name of the trait does
    /// not identify, and for a type with no name.
    fn trait_callee(&self, ty: &Ty, trait_name: &str, method: &str) -> Option<Callee> {
        let generic = self
            .items
            .traits
            .get(trait_name)
            .is_none_or(|t| !t.generics.is_empty());
        if generic {
            return None;
        }
        let in_prelude = |name: &str| self.decls().get(name).is_none_or(|d| d.in_prelude);
        match ty {
            Ty::Param(_) => Some(Callee::Trait {
                trait_name: trait_name.to_string(),
                method: method.to_string(),
            }),
            Ty::Named(head, _, _) if in_prelude(head) && in_prelude(trait_name) => {
                Some(Callee::intrinsic(format!("{head}.{method}")))
            }
            // A derived `Hash` has no impl to call: it is reached by the type's
            // runtime tag, as a generic parameter's is.
            Ty::Named(_, _, _) if trait_name == ty::HASH && self.hash_is_derived(ty) => {
                Some(Callee::Trait {
                    trait_name: trait_name.to_string(),
                    method: method.to_string(),
                })
            }
            Ty::Named(head, _, _) => Some(Callee::Function(program::trait_method(
                head, trait_name, method,
            ))),
            _ => None,
        }
    }

    /// Report bindings whose types inference could not work out, and
    /// record the deferred resolutions.
    fn finish(&mut self, root: flow_path::Root) {
        self.close_closures();
        self.settle_uses();
        self.record_deferred();
        self.flow_paths(root);
        self.record_types();
        for (name, ty) in std::mem::take(&mut self.inferred_lets) {
            let ty = self.infer.resolve(&ty);
            if ty.has_vars() {
                self.error(
                    codes::CANNOT_INFER,
                    format!(
                        "cannot infer the type of `{}` (`{ty}`); add a type annotation",
                        name.name
                    ),
                    name.span,
                );
            }
        }
    }

    /// Give each of the body's trust, classification and secret errors its
    /// flow path.
    fn flow_paths(&mut self, root: flow_path::Root) {
        // The diagnostic, the flag, and the span of the refused value.
        let mut wanted: Vec<(usize, flow_path::Flag, Span)> = Vec::new();
        let diagnostics = self.out.diagnostics.iter().enumerate();
        for (at, diagnostic) in diagnostics.skip(self.first_diagnostic) {
            if !crate::has_flow_path(diagnostic.code) {
                continue;
            }
            let wants = if diagnostic.code == codes::UNTRUSTED_TEXT {
                Some((flow_path::Flag::Untrusted, diagnostic.span))
            } else if crate::is_secret_use(diagnostic.code) {
                let mut values = self
                    .refused_secrets
                    .iter()
                    .filter(|(span, _)| *span == diagnostic.span)
                    .map(|(_, value)| *value);
                let value = values.next();
                value
                    .filter(|first| values.all(|other| other == *first))
                    .map(|value| (flow_path::Flag::Secret, value))
            } else {
                self.refused_levels
                    .iter()
                    .find(|(span, _)| *span == diagnostic.span)
                    .map(|(_, level)| (flow_path::Flag::Classified(*level), diagnostic.span))
            };
            let Some((flag, value)) = wants else { continue };
            wanted.push((at, flag, value));
        }
        let holders = self.items.holders();
        while let Some(&(_, flag, _)) = wanted.first() {
            let mut facts = flow_path::Facts::new(flag);
            for (span, ty) in &self.typed {
                let ty = self.infer.settled(ty);
                if flag == flow_path::Flag::Secret {
                    facts.note_secret(*span, &ty, &|ty| self.holds_secret(ty));
                } else {
                    facts.note(*span, &ty, &holders);
                }
            }
            let paths = flow_path::Paths::new(root, &facts, &self.calls, &self.out.resolutions);
            let found: Vec<_> = wanted
                .iter()
                .filter(|(_, f, _)| *f == flag)
                .map(|&(at, _, value)| (at, paths.to(value, self.out.diagnostics[at].span)))
                .collect();
            for (at, path) in found {
                self.out.diagnostics[at].related = path;
            }
            wanted.retain(|(_, f, _)| *f != flag);
        }
    }

    // ---- Contracts ------------------------------------------------------

    /// A `requires` or `ensures` condition: it must be `Bool`, and while
    /// it is checked only pure functions may be called.
    fn contract(&mut self, keyword: &str, cond: &Expr) {
        let outer = std::mem::replace(&mut self.in_contract, true);
        let ty = self.infer(cond);
        self.in_contract = outer;
        if self.is_secret(&ty) {
            let what = format!("a `{keyword}` condition");
            self.secret_branch(&what, cond.span, Some(cond.span), None);
            return;
        }
        if !self.infer.unify(&ty, &Ty::bool()) {
            let ty = self.infer.resolve(&ty);
            self.error(
                codes::CONTRACT_NOT_BOOL,
                format!("a `{keyword}` condition must be `Bool`, found `{ty}`"),
                cond.span,
            );
        }
    }

    /// Report `exit` (`?` or `return`, at `span`) when it would leave a
    /// contract: one is being checked, and no closure of its own is open
    /// to take the exit (`E0282`). Its `operand` is still checked, so
    /// there is one diagnostic. Returns whether it was reported.
    pub(super) fn refuse_leaving_contract(
        &mut self,
        exit: &str,
        span: Span,
        operand: Option<&Expr>,
    ) -> bool {
        if !self.in_contract || !self.closures.is_empty() {
            return false;
        }
        self.error(
            codes::LEAVES_CONTRACT,
            format!(
                "a contract is a condition, not a function body: {exit} has nothing to leave here"
            ),
            span,
        );
        if let Some(operand) = operand {
            self.infer(operand);
        }
        true
    }

    // ---- Locals ---------------------------------------------------------

    fn bind(&mut self, name: &str, ty: Ty, binding: Binding) {
        if name != "_" {
            self.locals.push(Local {
                name: name.to_string(),
                ty,
                binding,
                field: None,
            });
        }
    }

    /// A local's name must start lowercase (ADR 0005). A pattern's
    /// uppercase names are variants, so this is for `let`, `var`, and `for`.
    fn require_lowercase(&mut self, name: &Ident) {
        if name.name.starts_with(|c: char| c.is_ascii_uppercase()) {
            self.error(
                codes::NOT_LOWERCASE,
                format!(
                    "variable name `{}` must start with a lowercase letter",
                    name.name
                ),
                name.span,
            );
        }
    }

    fn local(&self, name: &str) -> Option<&Local> {
        self.locals.iter().rev().find(|l| l.name == name)
    }

    /// `expr` is a type in value position, such as `Shape` in
    /// `Shape.Circle` or `sql.Db` in `sql.Db.connect`, and not shadowed by
    /// a local.
    fn type_name(&self, expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Name(ident) if self.local(&ident.name).is_none() => self
                .decls()
                .visible(&ident.name)
                .map(|_| ident.name.clone()),
            ExprKind::Field { base, name } => {
                let module = self.module_name(base)?;
                let key = self.decls().prelude_key(&name.name);
                (module.exports_name(&name.name) && self.decls().get(key).is_some())
                    .then(|| key.to_string())
            }
            _ => None,
        }
    }

    /// `expr` is a module name that a plain `use` binds, such as `sql`
    /// after `use std.sql`, and not shadowed by a local.
    fn module_name(&self, expr: &Expr) -> Option<&'static StdModule> {
        let ExprKind::Name(ident) = &expr.kind else {
            return None;
        };
        if self.local(&ident.name).is_some() {
            return None;
        }
        self.decls().bound_module(&ident.name)
    }

    /// `name` is declared by an imported module that the user module
    /// reaches only qualified: report it, with a fix that qualifies it.
    fn require_unqualified(&mut self, ident: &Ident) -> bool {
        // ADR 0052: the limit functions are named only by std modules.
        if crate::prelude::STD_ONLY.contains(&ident.name.as_str())
            && !crate::link::is_std_path(&self.out.module)
        {
            self.unknown_value(ident);
            return false;
        }
        match self.decls().qualified_only(&ident.name) {
            Some(module) => {
                let diagnostic = self
                    .decls()
                    .refuse_unqualified(module, ident.span, &ident.name);
                self.out.diagnostics.push(diagnostic);
                false
            }
            None => true,
        }
    }

    /// `module.name` where `module` does not export `name`: report it.
    fn require_export(&mut self, module: &StdModule, name: &Ident) -> bool {
        if module.exports_name(&name.name) {
            return true;
        }
        let diagnostic = suggest::not_exported(module, &name.name, name.span);
        self.out.diagnostics.push(diagnostic);
        false
    }

    // ---- Expressions ----------------------------------------------------

    /// Check `expr` against `expected`, reporting a mismatch. Returns the
    /// expression's type, or [`Ty::Error`] after a mismatch.
    pub fn check(&mut self, expr: &Expr, expected: &Ty) -> Ty {
        let ty = self.expr(expr, Some(expected));
        self.expect(&ty, expected, expr.span)
    }

    /// The type of `expr`, with no expectation.
    pub fn infer(&mut self, expr: &Expr) -> Ty {
        self.expr(expr, None)
    }

    /// The names of the highest classification in `actual` and the lowest
    /// in `expected`, for the error that names both.
    fn class_names(&self, actual: &Ty, expected: &Ty) -> (&'static str, &'static str) {
        let level = |class: &Class| class.level().unwrap_or(0);
        let held = actual.classes().into_iter().max_by_key(level);
        let ceiling = expected.classes().into_iter().min_by_key(level);
        (
            held.unwrap_or_default().name(),
            ceiling.unwrap_or_default().name(),
        )
    }

    /// Unify `actual` with `expected`, reporting `E0220` at `span` when
    /// they differ.
    pub(super) fn expect(&mut self, actual: &Ty, expected: &Ty, span: Span) -> Ty {
        match self.infer.flow(actual, expected) {
            Ok(()) => actual.clone(),
            Err(mismatch) => {
                self.mismatch(mismatch, actual, expected, span);
                Ty::Error
            }
        }
    }

    /// Report that `actual` cannot flow into `expected`: `E0270` when only
    /// the `cap` rule stops it, `E0300` when only the trust rule does,
    /// `E0341` for text where a sink literal is required, `E0237`
    /// for an integer where a `Float` is required, `E0220` otherwise.
    pub(super) fn mismatch(&mut self, mismatch: Mismatch, actual: &Ty, expected: &Ty, span: Span) {
        // An expected type that held an unsolved length variable before it
        // was settled was fixed by an earlier argument of the same call.
        let length_was_solved = expected.has_vars();
        let expected = self.infer.settled(expected);
        let actual = self.infer.settled(actual);
        let literal = expected.head().and_then(prelude::sink_literal_typed);
        if let (Some(literal), true) = (literal, actual.is_text()) {
            let tag = literal.tag;
            self.error(
                codes::TEXT_AS_SINK_LITERAL,
                format!(
                    "expected `{expected}`, found `{actual}`: it can only be written as a \
                     `{tag}\"...\"` literal, so it can't be built from text; pass values \
                     separately, as parameters"
                ),
                span,
            );
            return;
        }
        if let (Mismatch::Types, Some((found, wanted))) =
            (&mismatch, array_length_clash(&actual, &expected))
        {
            if found.has_vars() || wanted.has_vars() {
                self.error(
                    codes::ARRAY_LENGTH,
                    format!(
                        "expected `{expected}`, found `{actual}`: the length `{wanted}` \
                         cannot be solved from `{found}`; a length is solved from a sum or \
                         product only when it has one unknown, so write the type where the \
                         value is bound, as in `let x: Array<U8, 4> = ...`, to fix it"
                    ),
                    span,
                );
                return;
            }
            if length_was_solved {
                let message = format!(
                    "expected `{expected}`, found `{actual}`: the length parameter was \
                     fixed to `{wanted}` by an earlier argument or by the annotation of \
                     this call, but this array has length `{found}`; the length is part \
                     of the type, so pass arrays of the same length, or write a separate \
                     length parameter for each argument"
                );
                self.error(codes::ARRAY_LENGTH, message, span);
                return;
            }
            let message = match (found.length_value(), wanted.length_value()) {
                (Some(found), Some(wanted)) => format!(
                    "expected `{expected}`, found `{actual}`: the array has {found} \
                     item{}, but {wanted} {} required, and the length is part of the \
                     type; give the value exactly {wanted} item{}, or change the length \
                     where the type is written to {found}",
                    plural(found),
                    if wanted == 1 { "is" } else { "are" },
                    plural(wanted),
                ),
                _ => format!(
                    "expected `{expected}`, found `{actual}`: the array has length \
                     `{found}`, but length `{wanted}` is required, and the length is part \
                     of the type; change the length where either type is written so that \
                     both are the same"
                ),
            };
            self.error(codes::ARRAY_LENGTH, message, span);
            return;
        }
        match mismatch {
            Mismatch::CapLost => self.error(
                codes::CAPTURING_CLOSURE,
                format!(
                    "expected `{expected}`, found `{actual}`: a `cap fn` can carry authority, \
                     so it cannot be used as a plain `fn`"
                ),
                span,
            ),
            Mismatch::ScopeLost => self.error(
                codes::SCOPE_ESCAPES,
                format!(
                    "expected `{expected}`, found a closure that captures a `Scope` handle, \
                     which cannot outlive its `scope` block: it cannot be returned, stored in \
                     a field, or passed to a function of yours; pass the `Scope` as a \
                     parameter instead"
                ),
                span,
            ),
            Mismatch::TrustLost => {
                // Bytes are named as bytes, and anything else as text.
                let untrusted = actual.untrusted_names();
                let bytes = !untrusted.is_empty()
                    && untrusted.iter().all(|name| *name == crate::builtins::BYTES);
                let (what, are) = match bytes {
                    true => ("bytes", "are"),
                    false => ("text", "is"),
                };
                self.error(
                    codes::UNTRUSTED_TEXT,
                    format!(
                        "expected `{expected}`, found `{actual}`: untrusted {what} cannot be \
                         used where trusted {what} {are} required; check it with a validator, \
                         or vouch for it with `.assume_trusted()`"
                    ),
                    span,
                )
            }
            Mismatch::ClassLost => {
                // The value is named as written; the classifications are
                // the highest the value holds and the lowest the slot takes.
                let value = self.src.get(span.start..span.end).unwrap_or("this value");
                let (held, ceiling) = self.class_names(&actual, &expected);
                if let Some(level) = crate::ty::Class::named(held) {
                    self.refused_levels.push((span, level));
                }
                self.error(
                    codes::CLASSIFICATION_LOST,
                    format!(
                        "expected `{expected}`, found `{actual}`: `{value}` is `{held}` and \
                         cannot be used where `{ceiling}` is required; classification flows \
                         up, never down, so use it in a slot that is `{held}` or higher"
                    ),
                    span,
                )
            }
            Mismatch::Types if expected.is_float() && actual.is_integer() => self.error(
                codes::IMPLICIT_INT_TO_FLOAT,
                format!(
                    "expected `Float`, found `{actual}`: there is no implicit conversion from \
                     an integer to a `Float`, which would round a large value silently; write \
                     the literal with a decimal point, as `2.0`, or convert a value with \
                     `.to_float()`, or `.to_float_rounded()` above 2^53"
                ),
                span,
            ),
            Mismatch::Types => self.error(
                codes::MISMATCH,
                format!("expected `{expected}`, found `{actual}`"),
                span,
            ),
        }
    }

    /// The type of `expr`. `expected`, when given, guides inference (an
    /// integer literal takes it, a closure's parameters come from it), but
    /// is not enforced: [`Body::check`] does that.
    pub fn expr(&mut self, expr: &Expr, expected: Option<&Ty>) -> Ty {
        let ty = self.expr_kind(expr, expected);
        self.typed(expr.span, &ty);
        ty
    }

    /// [`Body::expr`], before its type is recorded.
    fn expr_kind(&mut self, expr: &Expr, expected: Option<&Ty>) -> Ty {
        match &expr.kind {
            // Nothing inside an error node is checked (ADR 0066).
            ExprKind::Error => Ty::Error,
            ExprKind::Int(text) => {
                let ty = self.literal_type(expected);
                self.range_check(text, false, &ty, expr.span);
                // The value carries its type at runtime, for dispatch.
                self.defer(expr.span, &ty, Deferred::Int);
                ty
            }
            ExprKind::Float(text) => {
                self.float_literal_check(text, false, expr.span);
                Ty::float()
            }
            ExprKind::Str(parts) => self.string_expr(parts),
            ExprKind::SinkStr { tag, .. } => self.sink_literal(tag, expr.span),
            ExprKind::Bool(_) => Ty::bool(),
            ExprKind::Unit => Ty::Unit,
            ExprKind::Name(ident) => self.name(ident),
            ExprKind::SelfValue => self.self_value(expr.span),
            ExprKind::Field { base, name } => self.field_expr(expr.span, base, name),
            ExprKind::Call { callee, args } => self.call(expr, callee, args, expected),
            ExprKind::Unary { op, operand } => self.unary(expr, *op, operand, expected),
            ExprKind::Binary { op, lhs, rhs } => self.binary(expr, *op, lhs, rhs, expected),
            ExprKind::Try(operand) => self.try_expr(expr, operand),
            ExprKind::Range { start, end } => self.range_expr(expr, start, end),
            ExprKind::List(elements) => self.list_expr(elements, expected, expr.span),
            ExprKind::Closure { params, body } => self.closure(params, body, expected, expr.span),
            ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => self.if_expr(cond, then_block, else_branch, expected),
            ExprKind::Block(block) => self.block(block, expected, true),
            ExprKind::Scope {
                sched,
                handle,
                body,
            } => {
                if let Some(sched) = sched {
                    self.check(sched, &Ty::named(ty::SCHED));
                }
                self.scope_expr(expr, handle, body, expected)
            }
            ExprKind::Match { scrutinee, arms } => {
                self.match_expr(expr.span, scrutinee, arms, expected)
            }
        }
    }

    /// A string literal: its trust is the join of the trust of the text in its holes.
    fn string_expr(&mut self, parts: &[StrPart]) -> Ty {
        // The string is untrusted when any text in a hole is.
        let label = self.infer.fresh_label();
        for part in parts {
            if let StrPart::Hole { path, span } = part {
                let ty = self.hole(path);
                self.interpolated_hole(&ty, *span);
                let display = purity::Reaches::Dispatch {
                    what: "interpolation",
                    method: "`Display.to_string`",
                };
                self.contract_dispatch(*span, display, vec![ty.clone()]);
                self.defer(*span, &ty, Deferred::Display);
                let holders = self.items.holders();
                self.infer.join_into(&ty, label, &holders);
            }
        }
        Ty::string().with_trust(label.trust).with_class(label.class)
    }

    /// A range `start..end`: integer bounds of one type.
    fn range_expr(&mut self, expr: &Expr, start: &Expr, end: &Expr) -> Ty {
        let ty = self.infer(start);
        if self.is_secret(&ty) {
            self.secret_branch("a range bound", start.span, Some(start.span), None);
            self.infer(end);
            return Ty::Error;
        }
        let end_ty = self.expr(end, Some(&ty));
        if self.is_secret(&end_ty) {
            self.secret_branch("a range bound", end.span, Some(end.span), None);
            return Ty::Error;
        }
        let ty = self.expect(&end_ty, &ty, end.span);
        let ty = self.infer.shallow(&ty);
        if !ty.is_error() && !ty.is_integer() {
            self.error(
                codes::BAD_OPERAND,
                format!("`..` needs integer bounds, found `{ty}`"),
                expr.span,
            );
            return Ty::Error;
        }
        Ty::range(ty)
    }

    /// A list literal: its elements share one type. Where an array type is
    /// expected it is an array: its length must be the type's (`E0238`).
    fn list_expr(&mut self, elements: &[Expr], expected: Option<&Ty>, span: Span) -> Ty {
        let expected = expected.map(|e| self.infer.shallow(e));
        if let Some([element, len]) = expected.as_ref().and_then(|e| e.args_of(ty::ARRAY, 2)) {
            let (element, len) = (element.clone(), self.infer.shallow(len));
            for e in elements {
                self.check(e, &element);
            }
            let found = elements.len() as u64;
            if let Some(wanted) = len.length_value().filter(|w| *w != found) {
                let expected = Ty::array(element.clone(), len);
                self.error(
                    codes::ARRAY_LENGTH,
                    format!(
                        "expected `{expected}`, found an array literal of {found} item{}: \
                         the length is part of the type; write exactly {wanted} item{}, or \
                         change the length where the type is written to {found}",
                        plural(found),
                        plural(wanted),
                    ),
                    span,
                );
                return Ty::Error;
            }
            return Ty::array(element, len);
        }
        let element = match expected.as_ref().and_then(|e| e.args_of(ty::LIST, 1)) {
            Some([element]) => element.clone(),
            _ => self.infer.fresh(),
        };
        for e in elements {
            self.check(e, &element);
        }
        Ty::list(element)
    }

    /// An `if`, with or without `else`.
    fn if_expr(
        &mut self,
        cond: &Expr,
        then_block: &Block,
        else_branch: &Option<Box<Expr>>,
        expected: Option<&Ty>,
    ) -> Ty {
        self.condition(cond, "an `if` condition");
        let Some(else_branch) = else_branch else {
            // Without `else` the value is `()`, and the block's own
            // value is discarded.
            self.block(then_block, None, false);
            return Ty::Unit;
        };
        let then = self.block(then_block, expected, true);
        match expected {
            Some(expected) => self.check(else_branch, expected),
            None if self.infer.shallow(&then) == Ty::Never => self.infer(else_branch),
            None => {
                let joined = self.join(&then);
                self.check(else_branch, &joined);
                joined
            }
        }
    }

    /// A `scope` block: its handle must not outlive it.
    fn scope_expr(
        &mut self,
        expr: &Expr,
        handle: &Ident,
        body: &Block,
        expected: Option<&Ty>,
    ) -> Ty {
        // The handle is the prelude's `Scope`; its `spawn` and the
        // task's `join` are ordinary prelude methods.
        //
        // A `var` from outside the block that cannot hold a handle
        // yet must not be able to after it: the block would have
        // stored its handle, or a closure capturing it, there.
        // This is conservative: it also rejects storing a closure
        // that captures an enclosing block's handle.
        let outer_vars: Vec<usize> = (0..self.locals.len())
            .filter(|&i| {
                let local = &self.locals[i];
                matches!(local.binding, Binding::Var)
                    && !self.infer.resolve(&local.ty).holds_scope()
            })
            .collect();
        self.scope_blocks.push(ScopeBlock {
            handle: self.locals.len(),
            kept: Vec::new(),
        });
        self.locals.push(Local {
            name: handle.name.clone(),
            ty: Ty::named(ty::SCOPE),
            binding: Binding::Pattern,
            field: None,
        });
        let ty = self.block(body, expected, true);
        self.locals.pop();
        #[expect(
            clippy::expect_used,
            reason = "`block` pushed its own frame on `scope_blocks` before this pop, and nothing in between pops it"
        )]
        let block = self.scope_blocks.pop().expect("the block's own frame");
        // A `var` that already held a handle, of an enclosing
        // block, is caught by what was written to it: a value
        // mentioning one of this block's locals that holds one.
        let kept = outer_vars
            .into_iter()
            .map(|i| &self.locals[i])
            .find(|local| self.infer.resolve(&local.ty).holds_scope())
            .map(|local| local.name.clone())
            .or_else(|| {
                block
                    .kept
                    .into_iter()
                    .find(|(_, ty)| self.infer.resolve(ty).holds_scope())
                    .map(|(name, _)| name)
            });
        if let Some(name) = kept {
            self.out.diagnostics.push(decl_rules::scope_escapes(
                expr.span,
                &format!("be kept in `{name}`, which outlives the block"),
            ));
        }
        if self.infer.resolve(&ty).holds_scope() {
            self.out.diagnostics.push(decl_rules::scope_escapes(
                expr.span,
                "be the value of its `scope` block",
            ));
            return Ty::Error;
        }
        ty
    }

    /// A fresh variable that `ty` flows into, as the type of an `if` or
    /// `match` whose branches are checked against it in turn. Text in it
    /// is the join of the branches': untrusted if any branch's is.
    pub(super) fn join(&mut self, ty: &Ty) -> Ty {
        let joined = self.infer.fresh();
        self.infer.unify(ty, &joined);
        joined
    }

    /// The type an integer literal takes: the expected integer type, or
    /// `Int`.
    fn literal_type(&self, expected: Option<&Ty>) -> Ty {
        match expected.map(|e| self.infer.shallow(e)) {
            Some(ty) if ty.is_integer() => ty,
            _ => Ty::int(),
        }
    }

    /// Report an integer literal (negated when `negative`) that does not
    /// fit `ty`.
    fn range_check(&mut self, text: &str, negative: bool, ty: &Ty, span: Span) {
        let Some((min, max)) = ty.integer_range() else {
            return;
        };
        let digits: String = text.chars().filter(|&c| c != '_').collect();
        let fits = digits.parse::<i128>().ok().is_some_and(|value| {
            let value = if negative { -value } else { value };
            (min..=max).contains(&value)
        });
        if !fits {
            self.error(
                codes::LITERAL_OUT_OF_RANGE,
                format!("this literal does not fit in `{ty}`, which ranges from {min} to {max}"),
                span,
            );
        }
    }

    /// Report a float literal that rounds to infinity: it does not fit
    /// `Float`. A literal too small for a subnormal rounds to zero, and
    /// that is no error.
    fn float_literal_check(&mut self, text: &str, negative: bool, span: Span) {
        if !parse_float_literal(text, negative).is_some_and(f64::is_finite) {
            self.error(
                codes::LITERAL_OUT_OF_RANGE,
                "this literal does not fit in `Float`, whose largest value is about 1.7976931348623157e308",
                span,
            );
        }
    }

    /// `self`, the receiver of the method being checked, and its type.
    fn self_value(&mut self, span: Span) -> Ty {
        match &self.receiver {
            Some(receiver) => {
                let ty = receiver.ty.clone();
                for frame in &mut self.closures {
                    frame.captures.push(("self".to_string(), ty.clone()));
                    frame.receiver = true;
                }
                ty
            }
            None => {
                self.error(
                    codes::UNKNOWN_VALUE,
                    "`self` is only available in a method with a `self` receiver",
                    span,
                );
                Ty::Error
            }
        }
    }

    /// An interpolation hole, `{name}` or `{name.field}`, and its type.
    /// `self` may be the first segment, as it is anywhere else.
    fn hole(&mut self, path: &[Ident]) -> Ty {
        let Some((first, rest)) = path.split_first() else {
            return Ty::Error;
        };
        let mut ty = if first.name == "self" {
            self.self_value(first.span)
        } else {
            self.name(first)
        };
        self.typed(first.span, &ty);
        for field in rest {
            ty = self.field_of(ty, field);
            // The path up to here, as the checked program reads it.
            let span = Span {
                start: first.span.start,
                end: field.span.end,
            };
            self.typed(span, &ty);
        }
        ty
    }

    /// A name in value position.
    fn name(&mut self, ident: &Ident) -> Ty {
        let name = ident.name.as_str();
        if let Some(index) = self.locals.iter().rposition(|l| l.name == name) {
            self.record(ident.span, Resolution::Local(index));
            if let Some(field) = &self.locals[index].field {
                self.out.field_reads.insert(field.clone());
            }
            for mentioned in &mut self.mentions {
                mentioned.push(index);
            }
            let ty = self.locals[index].ty.clone();
            for frame in &mut self.closures {
                if index < frame.height {
                    frame.captures.push((name.to_string(), ty.clone()));
                    frame.slots.push(index);
                }
            }
            return ty;
        }
        if !self.require_unqualified(ident) {
            return Ty::Error;
        }
        self.item_value(&ident.name, ident)
    }

    /// A function, prelude variant, or type named in value position,
    /// either unqualified or as a module's export: `ident` as written,
    /// declared under `key` (see [`Decls::prelude_key`]).
    fn item_value(&mut self, key: &str, ident: &Ident) -> Ty {
        let name = key;
        if let Some(sig) = self.items.fns.get(name).cloned() {
            self.record(
                ident.span,
                Resolution::FnValue(calls::target(&sig, name.to_string())),
            );
            let callable = self.instantiate(&sig, None, ident.span);
            self.typed_args(ident.span, callable.instance.clone());
            return callable.into_fn_type();
        }
        if let Some(ty) = self.items.const_types.get(name).cloned() {
            self.record(ident.span, Resolution::Const(name.to_string()));
            return ty;
        }
        if let Some(enum_name) = self.items.bare_variants.get(name).cloned() {
            return self.variant_value(&enum_name, name, ident.span);
        }
        if self.decls().get(name).is_some() {
            self.error(
                codes::NOT_A_VALUE,
                format!("`{name}` is a type, not a value"),
                ident.span,
            );
            return Ty::Error;
        }
        self.unknown_value(ident);
        Ty::Error
    }

    fn unknown_value(&mut self, ident: &Ident) {
        let mut candidates: Vec<&str> = self.locals.iter().map(|l| l.name.as_str()).collect();
        candidates.extend(
            self.items
                .fns
                .keys()
                .map(String::as_str)
                .filter(|f| self.decls().qualified_only(f).is_none()),
        );
        candidates.extend(self.items.const_types.keys().map(String::as_str));
        candidates.extend(self.items.bare_variants.keys().map(String::as_str));
        let name = &ident.name;
        if let Some(diagnostic) =
            suggest::needs_import(codes::UNKNOWN_VALUE, "name", name, ident.span)
        {
            self.out.diagnostics.push(diagnostic);
            return;
        }
        let diagnostic = suggest::unknown(
            codes::UNKNOWN_VALUE,
            format!("unknown name `{name}`"),
            name,
            ident.span,
            &candidates,
        );
        self.out.diagnostics.push(diagnostic);
    }

    /// What `base.name` names when `base` is a module or a type rather
    /// than a value, reporting a name the module does not export. `None`
    /// when `base` is a value.
    fn qualified_path(&mut self, base: &Expr, name: &Ident) -> Option<QualifiedPath> {
        if let Some(module) = self.module_name(base) {
            if !self.require_export(module, name) {
                return Some(QualifiedPath::Reported);
            }
            let key = self.decls().prelude_key(&name.name).to_string();
            return Some(QualifiedPath::Export(key));
        }
        self.type_name(base).map(QualifiedPath::Member)
    }

    /// `base.name` outside a call: a field, a member of a type, or a
    /// module's export.
    fn field_expr(&mut self, span: Span, base: &Expr, name: &Ident) -> Ty {
        match self.qualified_path(base, name) {
            Some(QualifiedPath::Export(key)) => self.item_value(&key, name),
            Some(QualifiedPath::Member(type_name)) => {
                match self.type_member(&type_name, name, calls::MemberUse::Value(span)) {
                    Some(callable) if callable.labels != Labels::Optional => {
                        if callable.params.is_empty() {
                            if let Some(construct) = callable.construct {
                                self.record(span, Resolution::Construct(construct));
                            }
                            callable.ret
                        } else {
                            let what = "a constructor used as a function value".to_string();
                            self.record(span, Resolution::Unsupported(what));
                            callable.into_fn_type()
                        }
                    }
                    Some(callable) => {
                        if let Some(target) = &callable.target {
                            self.record(name.span, Resolution::FnValue(target.clone()));
                            self.typed_args(name.span, callable.instance.clone());
                        }
                        callable.into_fn_type()
                    }
                    None => Ty::Error,
                }
            }
            Some(QualifiedPath::Reported) => Ty::Error,
            None => {
                let ty = self.infer(base);
                self.field_of(ty, name)
            }
        }
    }

    /// The type of field `name` of a value of type `ty`.
    fn field_of(&mut self, ty: Ty, name: &Ident) -> Ty {
        let ty = self.infer.resolve(&ty);
        let type_name = match &ty {
            Ty::Error => return Ty::Error,
            Ty::Var(_) => {
                self.error(
                    codes::CANNOT_INFER,
                    format!("the type must be known before `.{}`", name.name),
                    name.span,
                );
                return Ty::Error;
            }
            Ty::Named(type_name, args, _) => {
                if let Some(info) = self.items.structs.get(type_name.as_str()) {
                    if let Some(field_ty) = info.fields.field(&name.name) {
                        if let Some(index) = info.fields.index(&name.name) {
                            self.out
                                .resolutions
                                .insert(name.span, Resolution::Field(index));
                            self.calls.fields.insert(name.span, field_ty.clone());
                            if self.discarded_field != Some(name.span) {
                                self.out.field_reads.insert((type_name.to_string(), index));
                            }
                            if !self.field_visible(type_name, index, &name.name, name.span) {
                                return Ty::Error;
                            }
                        }
                        if info.hidden_fields.contains(&name.name) {
                            self.error(
                                codes::PRIVATE_FIELD,
                                format!("the field `{}` of `{type_name}` is private", name.name),
                                name.span,
                            );
                            return Ty::Error;
                        }
                        let subst: Vec<(String, Ty)> =
                            info.generics.iter().cloned().zip(args.clone()).collect();
                        return field_ty.substitute(&subst);
                    }
                }
                Some(type_name.clone())
            }
            _ => None,
        };
        let is_method = type_name
            .as_deref()
            .is_some_and(|t| self.items.method(t, &name.name).is_some());
        if is_method {
            self.error(
                codes::NO_FIELD,
                format!("`{}` is a method; call it with `()`", name.name),
                name.span,
            );
            return Ty::Error;
        }
        let fields: Vec<&str> = type_name
            .as_deref()
            .and_then(|t| self.items.structs.get(t))
            .map(|info| info.fields.names())
            .unwrap_or_default();
        let message = format!("`{ty}` has no field `{}`", name.name);
        // Another language's field that is an Oska method, as `.length`.
        let method = type_name
            .as_deref()
            .filter(|_| !self.in_target)
            .and_then(|t| self.foreign_method(&ty, t, name))
            .filter(|sig| sig.params.is_empty());
        if let Some(sig) = method {
            let call = format!("{}()", sig.name);
            let diagnostic = suggest::foreign(codes::NO_FIELD, message, name.span, &call);
            self.out.diagnostics.push(diagnostic);
            return Ty::Error;
        }
        self.report_with_suggestion(codes::NO_FIELD, message, name, &fields);
        Ty::Error
    }

    /// Report `message` at `ident`, with a fix replacing it by the closest
    /// of `candidates` when there is one.
    fn report_with_suggestion(
        &mut self,
        code: &'static str,
        message: String,
        ident: &Ident,
        candidates: &[&str],
    ) {
        // An error never suggests taking the flag off a value (#1321).
        let candidates: Vec<&str> = candidates
            .iter()
            .copied()
            .filter(|c| !matches!(*c, "assume_trusted" | "expose"))
            .collect();
        self.out.diagnostics.push(suggest::unknown(
            code,
            message,
            &ident.name,
            ident.span,
            &candidates,
        ));
    }

    // ---- Mutation ---------------------------------------------------------

    /// Run `write`, which checks a value written into `place`, and note
    /// the write with every `scope` block that `place` outlives when the
    /// value mentions a local of the block: if that local holds the
    /// block's handle, the handle would outlive the block (`E0292`).
    pub(super) fn mentioning<T>(&mut self, place: &Expr, write: impl FnOnce(&mut Self) -> T) -> T {
        self.mentions.push(Vec::new());
        let result = write(self);
        #[expect(
            clippy::expect_used,
            reason = "`mentions` was given a list just above, and `write` pushes and pops in pairs"
        )]
        let mentioned = self.mentions.pop().expect("the write's own list");
        let Some((name, root)) = self.written_root(place) else {
            return result;
        };
        for block in &mut self.scope_blocks {
            if root.is_some_and(|r| r >= block.handle) {
                continue;
            }
            for &local in mentioned.iter().filter(|&&m| m >= block.handle) {
                block
                    .kept
                    .push((name.clone(), self.locals[local].ty.clone()));
            }
        }
        result
    }

    /// The name and local index of the binding a write to `place` lands
    /// in: `None` for the index of `self`, which outlives every block in
    /// the method. `None` altogether for a temporary.
    fn written_root(&self, place: &Expr) -> Option<(String, Option<usize>)> {
        match &place.kind {
            ExprKind::Field { base, .. } => self.written_root(base),
            ExprKind::Name(ident) => {
                let index = self.locals.iter().rposition(|l| l.name == ident.name)?;
                Some((ident.name.clone(), Some(index)))
            }
            ExprKind::SelfValue => Some(("self".to_string(), None)),
            _ => None,
        }
    }

    /// Report `place` when its root binding is not mutable. `action`
    /// completes "cannot ... `name`".
    fn require_mutable(&mut self, place: &Expr, code: &'static str, action: &str) {
        self.require_mutable_root(place, place.span, code, action);
    }

    /// Find `place`'s root binding, reporting at `span`, the whole place.
    fn require_mutable_root(&mut self, place: &Expr, span: Span, code: &'static str, action: &str) {
        match &place.kind {
            ExprKind::Field { base, .. } => self.require_mutable_root(base, span, code, action),
            ExprKind::Name(ident) => {
                let Some(local) = self.local(&ident.name) else {
                    return;
                };
                let name = &ident.name;
                let diagnostic = match local.binding {
                    Binding::Var => return,
                    Binding::Let(keyword) => Diagnostic::new(
                        code,
                        format!("cannot {action} `{name}`, which is declared with `let`"),
                        span,
                    )
                    .with_fix(
                        format!("declare `{name}` with `var`"),
                        vec![Edit {
                            span: keyword,
                            replacement: "var".to_string(),
                        }],
                    ),
                    Binding::Param | Binding::Loop | Binding::Pattern => Diagnostic::new(
                        code,
                        format!("cannot {action} `{name}`, which is not a `var` binding"),
                        span,
                    ),
                };
                self.out.diagnostics.push(diagnostic);
            }
            ExprKind::SelfValue => {
                let Some(receiver) = &self.receiver else {
                    return;
                };
                if receiver.mutable {
                    return;
                }
                let at = receiver.span.start;
                self.out.diagnostics.push(
                    Diagnostic::new(
                        code,
                        format!("cannot {action} `self` in a method that takes `self`"),
                        span,
                    )
                    .with_fix(
                        "make this a mutating method with `var self`",
                        vec![Edit::insert(at, "var ")],
                    ),
                );
            }
            // A temporary, such as a call's result, can be mutated freely.
            _ => {}
        }
    }

    // ---- Operators --------------------------------------------------------

    fn unary(&mut self, expr: &Expr, op: UnaryOp, operand: &Expr, expected: Option<&Ty>) -> Ty {
        match op {
            UnaryOp::Not => self.negation(expr, operand),
            UnaryOp::BitNot => {
                let expected = expected.filter(|e| {
                    self.infer.shallow(e).is_integer() || self.secret_inner(e).is_some()
                });
                let ty = self.expr(operand, expected);
                if let Some(ty) = self.secret_bit_not(expr, &ty) {
                    return ty;
                }
                if !self.require_bits("~", &ty, expr.span) {
                    return Ty::Error;
                }
                self.defer(expr.span, &ty, Deferred::Int);
                ty
            }
            UnaryOp::Neg => {
                if let ExprKind::Float(text) = &operand.kind {
                    self.float_literal_check(text, true, operand.span);
                    self.typed(operand.span, &Ty::float());
                    return Ty::float();
                }
                if let ExprKind::Int(text) = &operand.kind {
                    let ty = self.literal_type(expected);
                    if ty.is_signed_integer() {
                        self.range_check(text, true, &ty, expr.span);
                        self.defer(expr.span, &ty, Deferred::Int);
                        return ty;
                    }
                }
                let ty = self.expr(operand, expected);
                let ty = self.infer.resolve(&ty);
                if ty.is_error() || ty.is_signed_integer() || ty.is_float() {
                    self.defer(expr.span, &ty, Deferred::Int);
                    return ty;
                }
                self.error(
                    codes::BAD_OPERAND,
                    format!("unary `-` is not defined for `{ty}`"),
                    expr.span,
                );
                Ty::Error
            }
        }
    }

    fn binary(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        lhs: &Expr,
        rhs: &Expr,
        expected: Option<&Ty>,
    ) -> Ty {
        match op {
            BinaryOp::And | BinaryOp::Or | BinaryOp::Implies => self.logical(expr, op, lhs, rhs),
            BinaryOp::Eq | BinaryOp::Ne => {
                if let Some(ty) = self.compared_operands(expr, op, lhs, rhs) {
                    self.require_trait(
                        &ty,
                        ty::EQ,
                        &[],
                        expr.span,
                        &format!("`{}`", op.text()),
                        None,
                    );
                    self.defer(expr.span, &ty, Deferred::Equality);
                    let what = if op == BinaryOp::Eq { "`==`" } else { "`!=`" };
                    let eq = purity::Reaches::Dispatch {
                        what,
                        method: "`Eq.eq`",
                    };
                    self.contract_dispatch(expr.span, eq, vec![ty]);
                }
                Ty::bool()
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                let ty = self.numeric_operands(expr, op, lhs, rhs, None);
                let ty = self.infer.resolve(&ty);
                // An `Option` or `List` orders through its `cmp` (ADR 0034).
                if matches!(ty.head(), Some(ty::OPTION | ty::LIST)) {
                    self.defer(expr.span, &ty, Deferred::Order);
                    let what = purity::Reaches::Dispatch {
                        what: match op {
                            BinaryOp::Lt => "`<`",
                            BinaryOp::Le => "`<=`",
                            BinaryOp::Gt => "`>`",
                            _ => "`>=`",
                        },
                        method: "`Ord.cmp`",
                    };
                    self.contract_dispatch(expr.span, what, vec![ty]);
                }
                Ty::bool()
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                let ty = self.numeric_operands(expr, op, lhs, rhs, expected);
                if op == BinaryOp::Rem && self.infer.resolve(&ty).is_float() {
                    self.error(
                        codes::BAD_OPERAND,
                        "`%` is not defined for `Float`",
                        expr.span,
                    );
                    return Ty::Error;
                }
                if !self.is_secret(&ty) {
                    self.defer(expr.span, &ty, Deferred::Int);
                }
                ty
            }
            // A shift's amount has its left operand's type, as the other
            // bitwise operators' right operand does.
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => {
                let (first, second) = match self.secret_operands(expr, op, lhs, rhs, expected) {
                    Operands::Public { first, second } => (first, second),
                    Operands::Secret(ty) => return ty,
                    Operands::Error => return Ty::Error,
                };
                if !self.require_bits(op.text(), &first, expr.span) {
                    return Ty::Error;
                }
                let (_, second_expr) = literal_last(lhs, rhs);
                self.expect(&second, &first, second_expr.span);
                self.defer(expr.span, &first, Deferred::Int);
                first
            }
        }
    }

    /// Report the bitwise or shift operator `op` on a type other than
    /// `U8`, `U32` and `U64`. Returns whether `ty` is acceptable.
    fn require_bits(&mut self, op: &str, ty: &Ty, span: Span) -> bool {
        let ty = self.infer.resolve(ty);
        if ty.is_error() || ty == Ty::Never || ty.has_bitwise_operators() {
            return true;
        }
        if let Ty::Var(_) = ty {
            self.error(
                codes::CANNOT_INFER,
                format!("the operands' type must be known to use `{op}`"),
                span,
            );
            return false;
        }
        self.error(
            codes::BAD_OPERAND,
            format!(
                "`{op}` is not defined for `{ty}`; the bitwise and shift operators \
                 are defined for `U8`, `U32` and `U64` only"
            ),
            span,
        );
        false
    }

    /// The operands of an arithmetic or comparison operator: numbers of
    /// one type. Returns that type, or [`Ty::Error`].
    fn numeric_operands(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        lhs: &Expr,
        rhs: &Expr,
        expected: Option<&Ty>,
    ) -> Ty {
        let (first, second) = match self.secret_operands(expr, op, lhs, rhs, expected) {
            Operands::Public { first, second } => (first, second),
            Operands::Secret(ty) => return ty,
            Operands::Error => return Ty::Error,
        };
        // Report a non-number before comparing the operands, so that
        // `s + 1` is one error about `+`.
        if !self.require_number(op, &first, expr.span) {
            return Ty::Error;
        }
        let (_, second_expr) = literal_last(lhs, rhs);
        self.expect(&second, &first, second_expr.span);
        first
    }

    /// Report `op` on a non-number. Returns whether `ty` is acceptable.
    fn require_number(&mut self, op: BinaryOp, ty: &Ty, span: Span) -> bool {
        let ty = self.infer.resolve(ty);
        if ty.is_error() || ty == Ty::Never || ty.is_integer() || ty.is_float() {
            return true;
        }
        // `Bool` and text are `Ord` (ADR 0034): they order, though they
        // do no arithmetic.
        let orders = matches!(
            op,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        ) && matches!(ty.head(), Some(ty::BOOL | ty::STRING));
        if orders {
            return true;
        }
        // An `Option` or `List` of an `Ord` type orders by `cmp`.
        if matches!(
            op,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        ) && matches!(ty.head(), Some(ty::OPTION | ty::LIST))
        {
            self.require_trait(&ty, ty::ORD, &[], span, &format!("`{}`", op.text()), None);
            return true;
        }
        if let Ty::Var(_) = ty {
            self.error(
                codes::CANNOT_INFER,
                format!("the operands' type must be known to use `{}`", op.text()),
                span,
            );
            return false;
        }
        let hint = if op == BinaryOp::Add && ty == Ty::string() {
            "; build strings with interpolation, as in \"{a}{b}\""
        } else if matches!(
            op,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        ) {
            "; `<`, `<=`, `>` and `>=` are defined for the integers, `Float`, `Bool`, `String`, and an `Option` or `List` of an `Ord` type; call `cmp` on any other `Ord` type"
        } else {
            ""
        };
        self.error(
            codes::BAD_OPERAND,
            format!("`{}` is not defined for `{ty}`{hint}", op.text()),
            span,
        );
        false
    }

    /// The operands of `expr`, `lhs op rhs` where `op` is `==` or `!=`,
    /// which must have the same type: that type, or `None` when they
    /// don't have one or one is a secret (`E0351`, see `body/secrets.rs`).
    /// A literal operand takes the other operand's type, so `x == 1` works
    /// for any integer `x`.
    fn compared_operands(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        lhs: &Expr,
        rhs: &Expr,
    ) -> Option<Ty> {
        let (first, second) = literal_last(lhs, rhs);
        let first_ty = self.infer(first);
        let first_ty = self.infer.resolve(&first_ty);
        if first_ty.is_error() {
            self.infer(second);
            return None;
        }
        let first_secret = self.is_secret(&first_ty);
        let expected = (!first_secret).then_some(&first_ty);
        let second_ty = self.expr(second, expected);
        let second_secret = self.is_secret(&second_ty);
        match (first_secret, second_secret) {
            (true, _) => self.secret_compared(expr, op, (first, &first_ty), second, second_secret),
            (false, true) => self.secret_compared(expr, op, (second, &second_ty), first, false),
            (false, false) => {
                // Comparing inspects text without passing it on, so the
                // operands may differ in trust.
                let loosened = self.infer.loosen(&first_ty);
                let ty = self.expect(&second_ty, &loosened, second.span);
                return (!ty.is_error()).then_some(first_ty);
            }
        }
        None
    }

    // ---- Traits -----------------------------------------------------------

    /// Whether `ty` implements `trait_name<args>`: a generic parameter
    /// through its bounds, any other type through an `impl` (whose own
    /// bounds must hold in turn). A type not yet known, or an error,
    /// counts as implementing everything, so nothing is reported twice.
    fn implements(&self, ty: &Ty, trait_name: &str, args: &[Ty]) -> bool {
        let mut trial = self.infer.clone();
        self.implements_in(&mut trial, ty, trait_name, args, 0)
    }

    fn implements_in(
        &self,
        infer: &mut Infer,
        ty: &Ty,
        trait_name: &str,
        args: &[Ty],
        depth: usize,
    ) -> bool {
        // Bounds on a generic impl can recurse; give up generously.
        if depth > 16 {
            return true;
        }
        match infer.resolve(ty) {
            Ty::Error | Ty::Never | Ty::Var(_) => true,
            Ty::Unit => trait_name == ty::EQ,
            Ty::Fn { .. } => false,
            Ty::Param(p) => self.lower.bounds.iter().any(|b| {
                b.param == p
                    && b.trait_name == trait_name
                    && b.args.len() == args.len()
                    && b.args.iter().zip(args).all(|(x, y)| infer.unify(x, y))
            }),
            ty @ Ty::Named(..) => {
                self.impl_in(infer, &ty, trait_name, args, depth).is_some()
                    || (trait_name == ty::HASH && self.derives_hash(infer, &ty, depth))
            }
        }
    }

    /// The `impl` of `trait_name<args>` that the named type `ty`
    /// implements it through, whose own bounds hold, with what its
    /// generics are instantiated with. On success, `infer` keeps what
    /// matching it solved.
    fn impl_in(
        &self,
        infer: &mut Infer,
        ty: &Ty,
        trait_name: &str,
        args: &[Ty],
        depth: usize,
    ) -> Option<(&'c ImplInfo, Vec<Ty>)> {
        self.items.impls.iter().find_map(|imp| {
            if imp.trait_name != trait_name
                || imp.trait_args.len() != args.len()
                || !same_head(ty, &imp.target)
            {
                return None;
            }
            let mut attempt = infer.clone();
            let subst: Vec<(String, Ty)> = imp
                .generics
                .iter()
                .map(|g| (g.clone(), attempt.fresh()))
                .collect();
            // An impl for a text type covers text of either trust.
            let target = attempt.loosen(&imp.target.substitute(&subst));
            let matches = attempt.unify(ty, &target)
                && imp
                    .trait_args
                    .iter()
                    .zip(args)
                    .all(|(x, y)| attempt.unify(&x.substitute(&subst), y));
            let holds = matches
                && imp.bounds.iter().all(|b| {
                    let param = Ty::Param(b.param.as_str().into()).substitute(&subst);
                    let args: Vec<Ty> = b.args.iter().map(|a| a.substitute(&subst)).collect();
                    self.implements_in(&mut attempt, &param, &b.trait_name, &args, depth + 1)
                });
            if !holds {
                return None;
            }
            *infer = attempt;
            Some((imp, subst.into_iter().map(|(_, t)| t).collect()))
        })
    }

    /// The `impl` through which the named type `ty` implements
    /// `trait_name<args>`, if one does, with what the impl's generics
    /// are instantiated with: `None` when one is left to a variable of
    /// the trial match rather than of the body.
    fn impl_of(
        &self,
        ty: &Ty,
        trait_name: &str,
        args: &[Ty],
    ) -> Option<(&'c ImplInfo, Option<Vec<Ty>>)> {
        let mut trial = self.infer.clone();
        let ty = trial.resolve(ty);
        let (imp, instance) = self.impl_in(&mut trial, &ty, trait_name, args, 0)?;
        // A trust flag the trial made is nothing the body knows: settled
        // trusted, as an unreached flag reads.
        let instance: Vec<Ty> = instance
            .iter()
            .map(|t| {
                trial
                    .resolve(t)
                    .map_trust(&mut |trust| match trust {
                        Trust::Var(v) if !self.infer.knows_trust(v) => Trust::Trusted,
                        other => other,
                    })
                    .map_class(&mut |class| match class {
                        Class::Var(v) if !self.infer.knows_class(v) => Class::Public,
                        other => other,
                    })
            })
            .collect();
        let known = instance.iter().all(|t| self.infer.knows(t));
        Some((imp, known.then_some(instance)))
    }

    /// Report `E0265` at `span` when `ty` does not implement
    /// `trait_name<args>`, which `what` needs. On a generic parameter of
    /// this function, the fix adds the bound.
    ///
    /// `map_key` names the collection (`Map` or `Set`) whose method this
    /// is, for its key or item type: a concrete type that fails there is
    /// `E0266`, which says what a key needs.
    fn require_trait(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        args: &[Ty],
        span: Span,
        what: &str,
        map_key: Option<&str>,
    ) {
        let bound = Bound {
            param: String::new(),
            trait_name: trait_name.to_string(),
            args: args.to_vec(),
        };
        self.obligation(ty, bound, span);
        if self.implements(ty, trait_name, args) || self.secret_bound(ty, trait_name, span) {
            return;
        }
        let ty = self.infer.resolve(ty);
        let bound = Ty::generic(trait_name, args.to_vec()).to_string();
        let mut message =
            format!("{what} needs `{ty}: {bound}`, but `{ty}` does not implement `{bound}`");
        if trait_name == ty::ORD && ty.is_float() {
            message.push_str(
                ": a `Float` has no total order, because `NaN` is unordered; \
                 `total_cmp` orders floats",
            );
        }
        if let (Some(collection), false) = (map_key, ty.has_param()) {
            let (article, role, fields) = if collection == "Set" {
                ("an", "item", "item types")
            } else {
                ("a", "key", "keys")
            };
            let article_up = if article == "an" { "An" } else { "A" };
            let message = format!(
                "`{ty}` cannot be a `{collection}` {role}: it does not implement `{bound}`. {article_up} {role} type needs `Eq` and `Hash`: an integer, `Bool`, `String`, `Bytes`, `Path`, an `Option` or `List` of {article} {role} type, or a struct or enum with `impl Eq` whose fields are all {fields}"
            );
            self.error(codes::NOT_A_MAP_KEY, message, span);
            return;
        }
        let mut diagnostic = Diagnostic::new(codes::NOT_IMPLEMENTED, message, span);
        if let Ty::Param(p) = &ty {
            if let Some(site) = self.lower.sites.iter().rev().find(|s| &s.name == p) {
                let text = if site.has_bounds {
                    format!(" + {bound}")
                } else {
                    format!(": {bound}")
                };
                // A bound widens the function's authority (#149), so the
                // fix is never `machine`.
                diagnostic = diagnostic
                    .with_fix(
                        format!("add the bound `{p}: {bound}`"),
                        vec![Edit::insert(site.end, text)],
                    )
                    .applicable(Applicability::Maybe);
            }
        }
        self.out.diagnostics.push(diagnostic);
    }

    // ---- Closures -------------------------------------------------------

    /// `|params| body`. Parameter types come from annotations or the
    /// expected function type.
    pub fn closure(
        &mut self,
        params: &[ClosureParam],
        body: &Expr,
        expected: Option<&Ty>,
        span: Span,
    ) -> Ty {
        let expected_fn = expected.cloned();
        let (param_tys, ret) = self.closure_signature(params, expected);
        let height = self.locals.len();
        self.closures.push(ClosureFrame {
            height,
            captures: Vec::new(),
            slots: Vec::new(),
            receiver: false,
        });
        for (param, ty) in params.iter().zip(&param_tys) {
            self.typed(param.name.span, ty);
            self.bind(&param.name.name, ty.clone(), Binding::Param);
        }
        let outer_ret = std::mem::replace(&mut self.ret, ret.clone());
        let outer_loops = std::mem::take(&mut self.loop_depth);
        self.check(body, &ret);
        self.ret = outer_ret;
        self.loop_depth = outer_loops;
        self.locals.truncate(height);
        #[expect(
            clippy::expect_used,
            reason = "the closure pushed its own frame on `closures` when it began, and its body pops only what it pushed"
        )]
        let mut frame = self.closures.pop().expect("the closure's own frame");
        frame.slots.sort_unstable();
        frame.slots.dedup();
        self.record(
            span,
            Resolution::Closure {
                captures: std::mem::take(&mut frame.slots),
                captures_self: frame.receiver,
                height,
            },
        );
        let scoped = frame
            .captures
            .iter()
            .any(|(_, ty)| self.infer.resolve(ty).holds_scope());
        let captured = frame
            .captures
            .iter()
            .find(|(_, ty)| self.bearing(ty))
            .map(|(name, _)| name.clone());
        let cap = self.closure_cap(&frame, captured.is_some(), span);
        if !frame.captures.is_empty() {
            let unsolved = frame
                .captures
                .iter()
                .any(|(_, ty)| self.infer.resolve(ty).has_vars());
            self.closure_use(purity::ClosureUse {
                span,
                cap,
                scoped,
                captures: frame.captures,
                unsolved,
            });
        }
        let ty = Ty::Fn {
            cap,
            scoped,
            params: param_tys,
            ret: Box::new(ret),
        };
        let wants_plain_fn = matches!(
            expected_fn.map(|e| self.infer.shallow(&e)),
            Some(Ty::Fn {
                cap: Cap::Plain,
                ..
            })
        );
        match captured {
            Some(name) if wants_plain_fn => {
                self.error(
                    codes::CAPTURING_CLOSURE,
                    format!(
                        "this closure captures the capability-bearing `{name}`, so it is a \
                         `cap fn`, but a plain `fn` is expected here"
                    ),
                    span,
                );
                Ty::Error
            }
            _ => ty,
        }
    }

    /// A closure's parameter types and result type: from its annotations,
    /// else from the expected function type, else fresh.
    fn closure_signature(
        &mut self,
        params: &[ClosureParam],
        expected: Option<&Ty>,
    ) -> (Vec<Ty>, Ty) {
        let expected = match expected.map(|e| self.infer.resolve(e)) {
            Some(Ty::Fn {
                params: expected_params,
                ret,
                ..
            }) if expected_params.len() == params.len() => Some((expected_params, *ret)),
            _ => None,
        };
        let mut param_tys = Vec::new();
        for (i, param) in params.iter().enumerate() {
            let hint = expected.as_ref().map(|(ps, _)| ps[i].clone());
            let ty = match (&param.ty, hint) {
                (Some(written), hint) => {
                    self.check_written(written);
                    let ty = self.lower.ty(written);
                    match hint {
                        // The caller passes a value of the expected
                        // parameter type into the written one.
                        Some(hint) => self.expect(&hint, &ty, written.span),
                        None => ty,
                    }
                }
                (None, Some(hint)) => hint,
                (None, None) => self.infer.fresh(),
            };
            param_tys.push(ty);
        }
        let ret = match &expected {
            Some((_, ret)) => ret.clone(),
            None => self.infer.fresh(),
        };
        (param_tys, ret)
    }

    /// A closure's capability: bearing when it captured something
    /// capability-bearing, open when a capture's type is not settled yet.
    fn closure_cap(&mut self, frame: &ClosureFrame, captured: bool, span: Span) -> Cap {
        match captured {
            true => Cap::Bearing,
            // A capture whose type is not solved yet may still turn out
            // capability-bearing, and one that holds a type parameter may
            // be instantiated with something capability-bearing: decided
            // once the body is checked.
            false
                if frame
                    .captures
                    .iter()
                    .any(|(_, ty)| self.capture_is_open(ty)) =>
            {
                let cap = self.infer.fresh_cap();
                self.open_closures.push(OpenClosure {
                    cap,
                    span,
                    captures: frame.captures.clone(),
                });
                cap
            }
            false => Cap::Plain,
        }
    }

    /// Whether `ty`, as solved so far, is capability-bearing. A function
    /// type whose capability flag is still open is not; a caller that acts
    /// on that answer settles the flag with [`Body::settle_all`].
    fn bearing(&self, ty: &Ty) -> bool {
        capability_bearing(&self.infer.resolve(ty), self.decls())
    }

    /// Settle every open capability flag in `tys` as a plain `fn`, after
    /// deciding from them that something is pure: a `cap fn` that reaches
    /// one of them later is `E0270`, so the decision cannot be undone by
    /// a join further on, such as a later assignment in a loop.
    fn settle_all(&mut self, tys: &[Ty]) {
        for ty in tys {
            self.infer.settle_caps(ty);
        }
    }

    /// Decide each closure whose captures were not solved when it was
    /// checked: one that captured a value that turned out
    /// capability-bearing is a `cap fn`, which is `E0270` if it has
    /// already been used as a plain `fn`. So a closure checked before
    /// `xs.push(out)` cannot carry `out` as a plain `fn` on a loop's next
    /// pass.
    ///
    /// One closure may capture another, so this repeats until no more
    /// closures turn out to be `cap fn`s.
    fn close_closures(&mut self) {
        let mut open = std::mem::take(&mut self.open_closures);
        loop {
            let before = open.len();
            let mut still_open = Vec::new();
            for closure in open {
                let bearing = closure
                    .captures
                    .iter()
                    .find(|(_, ty)| self.bearing(ty))
                    .map(|(name, ty)| (name.clone(), self.infer.resolve(ty)));
                match bearing {
                    None => still_open.push(closure),
                    Some(_) if self.infer.raise_cap(closure.cap) => {}
                    Some((name, ty)) => self.error(
                        codes::CAPTURING_CLOSURE,
                        format!(
                            "this closure captures `{name}`, which turns out to be the \
                             capability-bearing `{ty}`, so it is a `cap fn`, but it is used \
                             as a plain `fn`"
                        ),
                        closure.span,
                    ),
                }
            }
            if still_open.len() == before {
                break;
            }
            open = still_open;
        }
    }

    // ---- Blocks and statements --------------------------------------------

    /// A block's type is its final expression's, `()` without one, or
    /// [`Ty::Never`] when it ends by leaving (`return`, `break`,
    /// `continue`). With `use_value` false, the final expression's value
    /// is discarded.
    fn block(&mut self, block: &Block, expected: Option<&Ty>, use_value: bool) -> Ty {
        let height = self.locals.len();
        let mut ty = Ty::Unit;
        for (i, stmt) in block.stmts.iter().enumerate() {
            let last = i + 1 == block.stmts.len();
            match &stmt.kind {
                StmtKind::Expr(expr) if last && use_value => {
                    ty = match expected {
                        Some(expected) => self.check(expr, expected),
                        None => self.infer(expr),
                    };
                }
                StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue if last => {
                    self.stmt(stmt);
                    ty = Ty::Never;
                }
                _ => self.stmt(stmt),
            }
        }
        self.locals.truncate(height);
        let ends_with_value = matches!(
            block.stmts.last().map(|s| &s.kind),
            Some(StmtKind::Expr(_) | StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue)
        );
        let ty = match expected {
            Some(expected) if use_value && !ends_with_value => {
                self.expect(&ty, expected, block.span)
            }
            _ => ty,
        };
        self.typed(block.span, &ty);
        ty
    }

    fn stmt(&mut self, stmt: &oska_syntax::ast::Stmt) {
        match &stmt.kind {
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            } => {
                self.let_stmt(stmt.span, *mutable, name, ty.as_ref(), value);
            }
            StmtKind::Assign { target, value } => {
                self.in_target = true;
                let ty = self.infer(target);
                self.in_target = false;
                self.require_mutable(target, codes::ASSIGN_TO_LET, "assign to");
                self.mentioning(target, |body| {
                    body.check(value, &ty);
                });
            }
            StmtKind::Return(value) => {
                if self.refuse_leaving_contract("`return`", stmt.span, value.as_ref()) {
                    return;
                }
                let ret = self.ret.clone();
                match value {
                    Some(value) => {
                        self.check(value, &ret);
                    }
                    None => {
                        self.expect(&Ty::Unit, &ret, stmt.span);
                    }
                }
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    let keyword = if matches!(stmt.kind, StmtKind::Break) {
                        "break"
                    } else {
                        "continue"
                    };
                    self.error(
                        codes::OUTSIDE_LOOP,
                        format!("`{keyword}` outside of a loop"),
                        stmt.span,
                    );
                }
            }
            StmtKind::For {
                binding,
                iter,
                body,
            } => {
                self.for_stmt(binding, iter, body);
            }
            StmtKind::While { cond, body } => {
                self.condition(cond, "a `while` condition");
                self.loop_body(body);
            }
            StmtKind::Expr(expr) => self.expr_stmt(expr),
            // Nothing inside an error node is checked (ADR 0066).
            StmtKind::Error { binds } => {
                if let Some(name) = binds {
                    self.bind(&name.name, Ty::Error, Binding::Var);
                }
            }
        }
    }

    /// `let` or `var`: check the value against the written type, else infer
    /// it, and bind the name.
    fn let_stmt(
        &mut self,
        span: Span,
        mutable: bool,
        name: &Ident,
        ty: Option<&Type>,
        value: &Expr,
    ) {
        self.require_lowercase(name);
        // `let _ = value.field` only discards the field.
        self.discarded_field = match &value.kind {
            ExprKind::Field { name: field, .. } if name.name == "_" => Some(field.span),
            _ => None,
        };
        let ty = match ty {
            Some(written) => {
                self.check_written(written);
                let ty = self.lower.ty(written);
                if self.secret_inner(&ty).is_some_and(|inner| inner.is_float()) {
                    self.secret_float_written.push(value.span);
                }
                self.check(value, &ty);
                ty
            }
            None => {
                let ty = self.infer(value);
                if name.name != "_" {
                    self.inferred_lets.push((name.clone(), ty.clone()));
                }
                ty
            }
        };
        self.discarded_field = None;
        let binding = if mutable {
            Binding::Var
        } else {
            let keyword = Span {
                start: span.start,
                end: span.start + "let".len(),
            };
            Binding::Let(keyword)
        };
        self.typed(name.span, &ty);
        self.bind(&name.name, ty, binding);
    }

    /// `for binding in iter { body }`: the binding takes the element type of
    /// a list or an integer range.
    fn for_stmt(&mut self, binding: &Ident, iter: &Expr, body: &Block) {
        let ty = self.infer(iter);
        let element = match self.infer.resolve(&ty) {
            Ty::Named(name, args, _) if name == ty::LIST && args.len() == 1 => args[0].clone(),
            // Only integers can be counted through: a `Range` of
            // anything else is a pair of bounds, not a sequence.
            Ty::Named(name, args, _) if name == ty::RANGE && args.len() == 1 => {
                let item = self.infer.resolve(&args[0]);
                if !(item.is_integer() || matches!(item, Ty::Error | Ty::Never | Ty::Var(_))) {
                    self.error(
                        codes::NOT_ITERABLE,
                        format!(
                            "cannot iterate over `Range<{item}>`; a range is iterable only over an integer type"
                        ),
                        iter.span,
                    );
                }
                args[0].clone()
            }
            Ty::Error => Ty::Error,
            other => {
                self.error(
                    codes::NOT_ITERABLE,
                    format!("cannot iterate over `{other}`; expected a `List` or a range"),
                    iter.span,
                );
                Ty::Error
            }
        };
        self.require_lowercase(binding);
        let height = self.locals.len();
        self.typed(binding.span, &element);
        self.bind(&binding.name, element, Binding::Loop);
        self.loop_body(body);
        self.locals.truncate(height);
    }

    fn loop_body(&mut self, body: &Block) {
        self.loop_depth += 1;
        self.block(body, None, false);
        self.loop_depth -= 1;
    }
}

/// The operands in checking order: an integer literal goes second, so
/// it takes the other operand's type.
fn literal_last<'e>(lhs: &'e Expr, rhs: &'e Expr) -> (&'e Expr, &'e Expr) {
    if is_int_literal(lhs) && !is_int_literal(rhs) {
        (rhs, lhs)
    } else {
        (lhs, rhs)
    }
}

/// The value of a float literal as written, negated when `negative`,
/// rounded to nearest, ties to even, as `str::parse` does. `None` for text
/// that is no number.
pub fn parse_float_literal(text: &str, negative: bool) -> Option<f64> {
    let digits: String = text.chars().filter(|&c| c != '_').collect();
    let value = digits.parse::<f64>().ok()?;
    Some(if negative { -value } else { value })
}

fn is_int_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } => matches!(operand.kind, ExprKind::Int(_)),
        _ => false,
    }
}

/// Whether `ty` could unify with an impl's `target`: false only when both
/// are named types whose names or argument counts differ, which unifying
/// rejects whatever else it has solved. [`Body::impl_in`] skips such an
/// impl before it clones the inference state to try it (#572).
fn same_head(ty: &Ty, target: &Ty) -> bool {
    match (ty, target) {
        (Ty::Named(n1, a1, _), Ty::Named(n2, a2, _)) => n1 == n2 && a1.len() == a2.len(),
        _ => true,
    }
}

/// The first two array lengths that differ where `actual` and `expected`
/// are the same type otherwise: `(found, wanted)`.
fn array_length_clash(actual: &Ty, expected: &Ty) -> Option<(Ty, Ty)> {
    let (Ty::Named(a, a_args, _), Ty::Named(e, e_args, _)) = (actual, expected) else {
        return None;
    };
    if a != e || a_args.len() != e_args.len() {
        return None;
    }
    if a == ty::ARRAY {
        if let (Some(found), Some(wanted)) = (a_args.get(1), e_args.get(1)) {
            if found != wanted {
                return Some((found.clone(), wanted.clone()));
            }
        }
    }
    a_args
        .iter()
        .zip(e_args)
        .find_map(|(a, e)| array_length_clash(a, e))
}

/// `"s"` for a count other than 1.
fn plural(count: u64) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}
