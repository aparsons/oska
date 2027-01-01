// SPDX-License-Identifier: Apache-2.0
//! Lowering a checked module into the **checked program**.
//!
//! Checking bodies records what each name and call resolved to in
//! [`Resolutions`], keyed by the span of the node it was resolved at.
//! Lowering walks the AST and reads those records, so it never resolves
//! anything itself. A node it cannot lower yet becomes
//! [`ExprKind::Unsupported`], named by the checker's
//! [`Resolution::Unsupported`] when it recorded one, and by what the node
//! is otherwise.
//!
//! Types come the same way: checking records the solved type of each
//! expression and binding, and the type arguments of each generic call,
//! in [`Typing`], and lowering converts them ([`program_type`]). A trait's
//! default method, and a trait's contracts, are checked once with `Self`
//! and the trait's generics as parameters; lowering them into an impl
//! substitutes the impl's types.

mod secrets;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use oska_syntax::ast::{
    self, BinaryOp, FnDecl, Item, ItemKind, Module, PatternKind, StmtKind, StrPart, TypeKind,
    UnaryOp,
};
use oska_syntax::Span;

use super::{
    Algorithm, Arm, Callee, Clause, Closure, Construct, Contracts, Declaration, DeclarationKind,
    Ensures, Expr, ExprKind, Field, Function, IntType, Param, Part, Pattern, Place, Program, Stmt,
    Type, TypeDecl, TypeDeclKind, Variant,
};
use crate::items::{FieldsInfo, ImplInfo, Items};
use crate::ty::{self, Ty};

/// What a node resolved to while its body was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// A name that is a local: its index in the body's locals stack,
    /// which is its slot. Recorded at the name.
    Local(usize),
    /// A method call, `receiver.name(args)`, reaching this inherent
    /// method: the receiver is its first argument. Recorded at the call.
    Method(Callee),
    /// A method call reaching this inherent **mutating method**
    /// (`var self`), which writes its receiver back. Recorded at the
    /// call.
    MutatingMethod(Callee),
    /// A call of a function, or of a method named by its type, as in
    /// `Type.method(receiver, args)`: the arguments as written. Recorded
    /// at the call.
    Call(Callee),
    /// Integer arithmetic, or unary `-`, on this integer type. Recorded at
    /// the operation.
    Int(IntType),
    /// `==` or `!=` on a built-in type, compared by value. Recorded at the
    /// comparison.
    Equality,
    /// An interpolation hole whose type displays through this
    /// implementation. Recorded at the hole.
    Display(Callee),
    /// A constructor call, or a fieldless variant named as a value.
    /// Recorded at the call, or at the variant's name.
    Construct(Construct),
    /// A call of a function value, such as a closure. Recorded at the
    /// call.
    CallValue,
    /// A struct's field, by its position in declaration order. Recorded
    /// at the field's name.
    Field(usize),
    /// `?`, converting an error through this `From` implementation, or
    /// passing it on as it is. Recorded at the `?` expression.
    Try(Option<Callee>),
    /// A function named as a value. Recorded at the name.
    FnValue(Callee),
    /// A module constant, by name: lowered as a call of the constant's
    /// own function (#83). Recorded at the name.
    Const(String),
    /// `==` or `!=` through this `Eq` implementation, on a type that is
    /// not built in. Recorded at the comparison.
    EqualityVia(Callee),
    /// `<`, `<=`, `>` or `>=` through this `cmp`, on an `Option` or `List`.
    /// Recorded at the comparison.
    OrderVia(Callee),
    /// Something the checked program cannot express yet, named for the
    /// refusal, such as "a `From`-bound conversion": recorded where the
    /// checker knows why. Recorded at the construct.
    Unsupported(String),
    /// A closure: the slots it captures, ascending, whether it captures
    /// `self`, and the number of slots in scope where it starts. Recorded
    /// at the closure.
    Closure {
        captures: Vec<usize>,
        captures_self: bool,
        height: usize,
    },
}

/// Every resolution in a module, keyed by the span it was recorded at.
pub type Resolutions = HashMap<Span, Resolution>;

/// The types checking bodies solved, for the checked program.
#[derive(Debug, Default)]
pub struct Typing {
    /// The type of each expression, keyed by its span, and of each
    /// binding (a `let`, a `for` loop's, a closure's parameter, a
    /// pattern's name, an `ensures` result), keyed by its name's span.
    /// A type inference never solved is absent.
    pub types: HashMap<Span, Ty>,
    /// What each generic call instantiates its callee's generics with,
    /// keyed as its resolution is: a call, method call, function value,
    /// interpolation hole, comparison, or `?`.
    pub type_args: HashMap<Span, Vec<Ty>>,
    /// The signature of each function, method, and trait method checked,
    /// keyed by the span of its name.
    pub signatures: HashMap<Span, Signature>,
    /// The names that move a use-once value out of its local (ADR 0082),
    /// by span.
    pub moves: std::collections::HashSet<Span>,
}

/// A function's signature as its body was checked against it: generic
/// parameters, and `Self` inside a trait, are [`Ty::Param`].
#[derive(Debug, Clone)]
pub struct Signature {
    pub self_ty: Option<Ty>,
    pub params: Vec<Ty>,
    pub ret: Ty,
}

/// The checked program's type for the checker's `ty`, without trust
/// flags, or `None` while it holds an unsolved variable. A function type
/// keeps whether it is a `cap fn`: a capability variable no `cap fn`
/// reached reads as a plain `fn`, as the checker reads it.
pub fn program_type(ty: &Ty) -> Option<Type> {
    Some(match ty {
        Ty::Named(name, args, _) => match (name.as_str(), IntType::named(name)) {
            // An array is a list at run time: its length is checked when
            // the program is checked (ADR 0071), so both backends run
            // `Array<T, N>` as `List<T>`.
            (ty::ARRAY, _) if args.len() == 2 => Type::Named {
                name: ty::LIST.to_string(),
                args: vec![program_type(&args[0])?],
            },
            (_, Some(int)) => Type::Int(int),
            (ty::FLOAT, _) => Type::Float,
            (ty::BOOL, _) => Type::Bool,
            (ty::STRING, _) => Type::String,
            _ => Type::Named {
                name: name.to_string(),
                args: args.iter().map(program_type).collect::<Option<_>>()?,
            },
        },
        Ty::Unit => Type::Unit,
        Ty::Fn {
            cap, params, ret, ..
        } => Type::Fn {
            cap: *cap == ty::Cap::Bearing,
            params: params.iter().map(program_type).collect::<Option<_>>()?,
            ret: Box::new(program_type(ret)?),
        },
        Ty::Param(name) => Type::Param(name.to_string()),
        Ty::Never => Type::Never,
        Ty::Var(_) | Ty::Error => return None,
    })
}

/// The struct and enum declarations of `items`.
fn type_decls(items: &Items) -> std::collections::BTreeMap<String, TypeDecl> {
    let fields = |info: &FieldsInfo| -> Vec<Field> {
        info.fields
            .iter()
            .map(|(name, ty)| Field {
                name: name.clone(),
                ty: program_type(ty).unwrap_or(Type::Unit),
            })
            .collect()
    };
    let structs = items.structs.iter().map(|(name, info)| {
        let decl = TypeDecl {
            generics: info.generics.clone(),
            kind: TypeDeclKind::Struct(fields(&info.fields)),
            use_once: items.use_once_of(&Ty::named(name)),
        };
        (name.clone(), decl)
    });
    let enums = items.enums.iter().map(|(name, info)| {
        let variants = info
            .variants
            .iter()
            .map(|(variant, info)| Variant {
                name: variant.clone(),
                fields: fields(info),
            })
            .collect();
        let decl = TypeDecl {
            generics: info.generics.clone(),
            kind: TypeDeclKind::Enum(variants),
            use_once: items.use_once_of(&Ty::named(name)),
        };
        (name.clone(), decl)
    });
    structs.chain(enums).collect()
}

/// What `item` declares, when it is a declaration other than a function,
/// a `use` or a `test`, and its name as written (`src` holds an `impl`'s
/// type).
fn declaration(src: &str, item: &ItemKind) -> Option<(DeclarationKind, String)> {
    match item {
        ItemKind::Struct(s) => Some((DeclarationKind::Struct, s.name.name.clone())),
        ItemKind::Enum(e) => Some((DeclarationKind::Enum, e.name.name.clone())),
        ItemKind::Trait(t) => Some((DeclarationKind::Trait, t.name.name.clone())),
        ItemKind::Const(c) => Some((DeclarationKind::Const, c.name.name.clone())),
        ItemKind::Impl(imp) => {
            let span = imp.target.span;
            let name = src.get(span.start..span.end).unwrap_or_default();
            Some((DeclarationKind::Impl, name.to_string()))
        }
        ItemKind::Fn(_) | ItemKind::Use(_) | ItemKind::Test(_) | ItemKind::Error => None,
    }
}

/// The generic parameters' names.
fn names(generics: &[ast::GenericParam]) -> Vec<String> {
    generics.iter().map(|g| g.name.name.clone()).collect()
}

/// Lower every free function of `module`, every method of its inherent
/// impls, as `Type.method`, and every method of its trait impls, as
/// `<Type as Trait>.method`: the trait's default methods the impl does
/// not override included, so every impl is complete. `src` is the
/// module's source, which contract clauses quote.
pub fn module(
    src: &str,
    module: &Module,
    items: &Items,
    resolutions: &Resolutions,
    typing: &Typing,
) -> Program {
    let lowering = Lowering {
        src,
        resolutions,
        typing,
        subst: RefCell::new(Vec::new()),
        unsolved: RefCell::new(Vec::new()),
        in_contract: Cell::new(false),
    };
    let mut program = Program {
        line_starts: std::iter::once(0)
            .chain(src.match_indices('\n').map(|(at, _)| at + 1))
            .collect(),
        char_tails: src
            .char_indices()
            .flat_map(|(at, c)| at + 1..at + c.len_utf8())
            .collect(),
        types: type_decls(items),
        moves: typing.moves.clone(),
        ..Program::default()
    };
    // Each trait the module declares, by name, for its default methods:
    // its generics and its methods.
    let traits: HashMap<&str, (&[ast::GenericParam], &[Item])> = module
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Trait(t) => Some((
                t.name.name.as_str(),
                (t.generics.as_slice(), t.methods.as_slice()),
            )),
            _ => None,
        })
        .collect();
    for item in &module.items {
        if let Some((kind, name)) = declaration(src, &item.kind) {
            program.declarations.push(Declaration {
                kind,
                name,
                span: item.span,
            });
        }
        match &item.kind {
            ItemKind::Fn(f) => {
                let name = f.name.name.clone();
                if let Some(tag) = algorithm_tag(&item.attributes) {
                    program.algorithms.insert(name.clone(), tag);
                }
                let contracts = lowering.contracts(f);
                lowering.function(&mut program, name, f, &[], contracts);
            }
            ItemKind::Use(u) => {
                if let (Some(first), Some(last)) = (u.path.first(), u.path.last()) {
                    let path: Vec<&str> = u.path.iter().map(|s| s.name.as_str()).collect();
                    let span = Span {
                        start: first.span.start,
                        end: last.span.end,
                    };
                    // A brace group of capabilities alone, `std.proc.{Spawn}`,
                    // brings no function: a module with no runtime has
                    // nothing to refuse in it, and the capability is refused
                    // where a program is given one (`E0370`).
                    let capabilities_only = u.names.as_ref().is_some_and(|names| {
                        !names.is_empty()
                            && names
                                .iter()
                                .all(|n| crate::builtins::is_capability(&n.name))
                    });
                    if !capabilities_only {
                        program.imports.push((path.join("."), span));
                    }
                }
            }
            ItemKind::Impl(imp) => impl_methods(&lowering, &mut program, items, item, imp, &traits),
            ItemKind::Const(c) => const_function(&lowering, &mut program, items, c),
            ItemKind::Test(test) => program.tests.push(super::Test {
                name: test_name(&test.name),
                integration: item.attributes.iter().any(|a| a.name.name == "integration"),
                body: lowering.block(&test.body),
                span: item.span,
            }),
            _ => {}
        }
    }
    program.unsolved = lowering.unsolved.take();
    program.arrays = array_words(src);
    program
}

/// The span of each word `Array` the module writes, in source order, for
/// [`Program::arrays`]. The checked program types an array as a list, so
/// the source is where the core IR export finds that one is used.
fn array_words(src: &str) -> Vec<Span> {
    let Ok(tokens) = oska_syntax::lex(src) else {
        // The checker lexed this source already, so this does not happen;
        // if it did, the export must refuse the program, not accept it as
        // array-free. The whole module is the span.
        return vec![Span {
            start: 0,
            end: src.len(),
        }];
    };
    tokens
        .into_iter()
        .filter(|t| matches!(&t.kind, oska_syntax::TokenKind::Ident(word) if word == ty::ARRAY))
        .map(|t| t.span)
        .collect()
}

/// Lower the methods of one impl: its own, and the trait's default methods
/// it does not override.
fn impl_methods(
    lowering: &Lowering,
    program: &mut Program,
    items: &Items,
    item: &Item,
    imp: &ast::ImplDecl,
    traits: &HashMap<&str, (&[ast::GenericParam], &[Item])>,
) {
    let Some(type_name) = path_name(&imp.target) else {
        return;
    };
    let trait_impl = match &imp.trait_ref {
        Some(_) => match items.impls.iter().find(|i| i.span == Some(item.span)) {
            Some(info) => Some(info),
            None => return,
        },
        None => None,
    };
    let own: Vec<&FnDecl> = fn_decls(&imp.methods).collect();
    let declaring = trait_impl.and_then(|i| traits.get(i.trait_name.as_str()));
    // A default method the impl does not override is the
    // impl's too: its body sees `self` as the impl's type.
    let defaults: Vec<&FnDecl> = declaring
        .map(|(_, methods)| {
            fn_decls(methods)
                .filter(|d| !own.iter().any(|m| m.name.name == d.name.name))
                .collect()
        })
        .unwrap_or_default();
    let impl_generics = names(&imp.generics);
    for (f, default) in own
        .iter()
        .map(|f| (*f, false))
        .chain(defaults.iter().map(|f| (*f, true)))
    {
        let method = &f.name.name;
        let name = match trait_impl {
            Some(info) => match info.method_name(method) {
                Some(name) => name,
                None => continue,
            },
            None => format!("{type_name}.{method}"),
        };
        // The trait's declaration of the method holds its
        // contract, whichever impl runs.
        let declared = declaring
            .and_then(|(_, methods)| fn_decls(methods).find(|d| d.name.name == *method))
            .unwrap_or(f);
        // What the trait declared is checked with `Self` and
        // the trait's generics, and its method's own, as
        // parameters: here they are the impl's.
        let from_trait = match (trait_impl, declaring) {
            (Some(info), Some((trait_generics, _))) => {
                trait_subst(info, trait_generics, declared, f)
            }
            _ => Vec::new(),
        };
        let contracts = lowering.with_subst(from_trait.clone(), || lowering.contracts(declared));
        let subst = if default { from_trait } else { Vec::new() };
        let tag = imp
            .methods
            .iter()
            .find(|m| matches!(&m.kind, ItemKind::Fn(d) if d.name.name == *method))
            .and_then(|m| algorithm_tag(&m.attributes));
        if let Some(tag) = tag {
            program.algorithms.insert(name.clone(), tag);
        }
        lowering.with_subst(subst, || {
            lowering.function(program, name, f, &impl_generics, contracts)
        });
    }
}

/// What `#[algorithm("family", "set")]` on an item says, when it has one:
/// only a `std` module written in Oska may (ADR 0061).
fn algorithm_tag(attributes: &[ast::Attribute]) -> Option<Algorithm> {
    let attribute = attributes.iter().find(|a| a.name.name == "algorithm")?;
    let text = |at: usize| crate::items::literal_text(&attribute.args.get(at)?.value);
    Some(Algorithm {
        family: text(0)?,
        set: text(1)?,
    })
}

/// A constant is a function of no parameters that its uses call (#83): the
/// same value on every call, since its initializer is pure.
fn const_function(lowering: &Lowering, program: &mut Program, items: &Items, c: &ast::ConstDecl) {
    let name = c.name.name.clone();
    let function = Function {
        name: name.clone(),
        span: c.name.span,
        generics: Vec::new(),
        self_ty: None,
        receiver: false,
        mutating: false,
        params: Vec::new(),
        ret: lowering.convert(items.const_types.get(&name), c.name.span),
        ret_annotation: Some(c.ty.span),
        contracts: Contracts::default(),
        body: lowering.expr(&c.value),
    };
    // `E0202` refuses a second declaration of the name, and no
    // program is lowered with an error, so this is the first.
    let earlier = program.functions.insert(name, function);
    debug_assert!(earlier.is_none(), "a constant's name is declared once");
}

/// What a trait's declaration of a method names as parameters, and the
/// impl's types for them: `Self`, the trait's generics, and the method's
/// own generics, as the impl's method `f` names them.
fn trait_subst(
    info: &ImplInfo,
    trait_generics: &[ast::GenericParam],
    declared: &FnDecl,
    f: &FnDecl,
) -> Vec<(String, Ty)> {
    let mut subst = vec![(ty::SELF.to_string(), info.target.clone())];
    subst.extend(
        trait_generics
            .iter()
            .map(|g| g.name.name.clone())
            .zip(info.trait_args.iter().cloned()),
    );
    subst.extend(declared.generics.iter().zip(&f.generics).map(|(d, own)| {
        (
            d.name.name.clone(),
            Ty::Param(own.name.name.as_str().into()),
        )
    }));
    subst
}

/// A test's name: the parser allows only a plain string literal.
fn test_name(name: &ast::Expr) -> String {
    match &name.kind {
        ast::ExprKind::Str(parts) => parts
            .iter()
            .map(|part| match part {
                StrPart::Text { value, .. } => value.as_str(),
                StrPart::Hole { .. } => "",
            })
            .collect(),
        _ => String::new(),
    }
}

struct Lowering<'a> {
    src: &'a str,
    resolutions: &'a Resolutions,
    typing: &'a Typing,
    /// The impl's types for what a trait's declaration names as
    /// parameters, while lowering it into the impl (see [`trait_subst`]).
    subst: RefCell<Vec<(String, Ty)>>,
    /// The spans whose type was not solved (see [`Program::unsolved`]).
    unsolved: RefCell<Vec<Span>>,
    /// Whether a contract's condition is being lowered, outside any
    /// closure in it. A `?` or `return` there would leave the function
    /// from its contract, which has no meaning, so it lowers to
    /// `Unsupported`. The checker already rejects it (`E0282`), so this is
    /// a second line of defence.
    in_contract: Cell<bool>,
}

impl Lowering<'_> {
    /// Run `lower` with `subst` in effect.
    fn with_subst<T>(&self, subst: Vec<(String, Ty)>, lower: impl FnOnce() -> T) -> T {
        let outer = self.subst.replace(subst);
        let lowered = lower();
        self.subst.replace(outer);
        lowered
    }

    /// The program's type for the checker's `ty`, found at `span`: `()`
    /// when it is not solved, which [`Program::unsolved`] lists.
    fn convert(&self, ty: Option<&Ty>, span: Span) -> Type {
        let subst = self.subst.borrow();
        match ty.and_then(|ty| program_type(&ty.substitute(&subst))) {
            Some(ty) => ty,
            None => {
                self.unsolved.borrow_mut().push(span);
                Type::Unit
            }
        }
    }

    /// The type recorded for the expression or binding at `span`.
    fn type_at(&self, span: Span) -> Type {
        self.convert(self.typing.types.get(&span), span)
    }

    /// The type arguments recorded for the call at `span`: none for a
    /// callee that is not generic.
    fn type_args_at(&self, span: Span) -> Vec<Type> {
        self.typing
            .type_args
            .get(&span)
            .map(|args| args.iter().map(|a| self.convert(Some(a), span)).collect())
            .unwrap_or_default()
    }

    /// Lower `f` into `program` as `name`, when it has a body. Its
    /// generics are `outer`, an impl's, then its own. It carries
    /// `contracts`: those `f` declares, or for a method of `impl Trait
    /// for Type`, those of the trait's declaration of it (the impl
    /// declares none of its own, `E0218`).
    fn function(
        &self,
        program: &mut Program,
        name: String,
        f: &FnDecl,
        outer: &[String],
        contracts: Contracts,
    ) {
        let Some(body) = &f.body else {
            return;
        };
        let sig = self.typing.signatures.get(&f.name.span);
        let params = f
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| Param {
                name: p.name.name.clone(),
                ty: self.convert(sig.and_then(|s| s.params.get(i)), p.name.span),
                binds: p.name.name != "_",
                by_ref: p.by_ref,
                annotation: Some(p.ty.span),
            })
            .collect();
        let function = Function {
            name: name.clone(),
            span: f.name.span,
            generics: outer.iter().cloned().chain(names(&f.generics)).collect(),
            self_ty: sig
                .and_then(|s| s.self_ty.as_ref())
                .map(|ty| self.convert(Some(ty), f.name.span)),
            receiver: f.receiver.is_some(),
            mutating: f.receiver.as_ref().is_some_and(|r| r.mutable),
            params,
            ret: self.convert(sig.map(|s| &s.ret), f.name.span),
            ret_annotation: f.return_type.as_ref().map(|ty| ty.span),
            contracts,
            body: self.block(body),
        };
        program.functions.insert(name, function);
    }

    /// The contracts `f` declares, numbered as `f` numbers its
    /// parameters.
    fn contracts(&self, f: &FnDecl) -> Contracts {
        Contracts {
            params: f.params.iter().map(|p| p.name.name != "_").collect(),
            requires: f
                .requires
                .iter()
                .map(|clause| self.clause(&clause.cond, clause.span))
                .collect(),
            ensures: f
                .ensures
                .iter()
                .map(|clause| Ensures {
                    clause: self.clause(&clause.cond, clause.span),
                    binds: clause.binding.name != "_",
                })
                .collect(),
        }
    }

    /// The clause spanning `span` whose condition is `cond`.
    fn clause(&self, cond: &ast::Expr, span: Span) -> Clause {
        let outer = self.in_contract.replace(true);
        let lowered = self.expr(cond);
        self.in_contract.set(outer);
        Clause {
            cond: lowered,
            text: self
                .src
                .get(cond.span.start..cond.span.end)
                .unwrap_or_default()
                .to_string(),
            span,
        }
    }

    fn block(&self, block: &ast::Block) -> Expr {
        let mut stmts: Vec<Stmt> = Vec::new();
        let mut value = None;
        for (i, stmt) in block.stmts.iter().enumerate() {
            let last = i + 1 == block.stmts.len();
            match &stmt.kind {
                StmtKind::Expr(e) if last => value = Some(Box::new(self.expr(e))),
                _ => stmts.push(self.stmt(stmt)),
            }
        }
        Expr {
            kind: ExprKind::Block { stmts, value },
            ty: self.type_at(block.span),
            span: block.span,
        }
    }

    fn stmt(&self, stmt: &ast::Stmt) -> Stmt {
        match &stmt.kind {
            StmtKind::Expr(e) => Stmt::Expr(self.expr(e)),
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            } => Stmt::Let {
                binds: name.name != "_",
                mutable: *mutable,
                ty: self.type_at(name.span),
                annotation: ty.as_ref().map(|ty| ty.span),
                value: self.expr(value),
                span: stmt.span,
            },
            StmtKind::Assign { target, value } => match self.place(target) {
                Some(place) => Stmt::Assign {
                    place,
                    value: self.expr(value),
                    span: stmt.span,
                },
                None => Stmt::Expr(Expr {
                    kind: self.unsupported(target.span, "an assignment to this place"),
                    ty: Type::Unit,
                    span: target.span,
                }),
            },
            StmtKind::Return(_) if self.in_contract.get() => Stmt::Expr(Expr {
                kind: ExprKind::Unsupported("a `return` in a contract".to_string()),
                ty: Type::Never,
                span: stmt.span,
            }),
            StmtKind::Return(value) => Stmt::Return {
                value: value.as_ref().map(|v| self.expr(v)),
                span: stmt.span,
            },
            // A tree with an error node is never lowered (ADR 0066); if it
            // were, the statement refuses to run.
            StmtKind::Error { .. } => Stmt::Expr(Expr {
                kind: ExprKind::Unsupported("text the parser could not read".to_string()),
                ty: Type::Never,
                span: stmt.span,
            }),
            StmtKind::Break => Stmt::Break(stmt.span),
            StmtKind::Continue => Stmt::Continue(stmt.span),
            StmtKind::While { cond, body } => Stmt::While {
                cond: self.expr(cond),
                body: self.block(body),
                span: stmt.span,
            },
            StmtKind::For {
                binding,
                iter,
                body,
            } => Stmt::For {
                binds: binding.name != "_",
                ty: self.type_at(binding.span),
                iter: self.expr(iter),
                body: self.block(body),
                span: stmt.span,
            },
        }
    }

    /// The place an assignment writes, or `None` when the checked program
    /// cannot express it yet.
    fn place(&self, target: &ast::Expr) -> Option<Place> {
        match &target.kind {
            ast::ExprKind::Name(ident) => match self.resolutions.get(&ident.span) {
                Some(Resolution::Local(slot)) => Some(Place::Local(*slot)),
                _ => None,
            },
            ast::ExprKind::SelfValue => Some(Place::SelfValue),
            ast::ExprKind::Field { base, name } => match self.resolutions.get(&name.span) {
                Some(Resolution::Field(index)) => Some(Place::Field {
                    base: Box::new(self.place(base)?),
                    index: *index,
                }),
                _ => None,
            },
            _ => None,
        }
    }

    fn boxed(&self, expr: &ast::Expr) -> Box<Expr> {
        Box::new(self.expr(expr))
    }

    fn expr(&self, expr: &ast::Expr) -> Expr {
        let kind = match &expr.kind {
            ast::ExprKind::Unit => ExprKind::Unit,
            // A tree with an error node is never lowered (ADR 0066).
            ast::ExprKind::Error => {
                ExprKind::Unsupported("text the parser could not read".to_string())
            }
            ast::ExprKind::Bool(b) => ExprKind::Bool(*b),
            ast::ExprKind::Int(text) => self.int_literal(text, false, expr.span),
            ast::ExprKind::Float(text) => self.float_literal(text, false, expr.span),
            ast::ExprKind::Str(parts) => self.string(parts),
            ast::ExprKind::Name(ident) => self.local(ident),
            ast::ExprKind::Field { base, name } => self.field(expr.span, base, name),
            ast::ExprKind::SelfValue => ExprKind::SelfValue,
            ast::ExprKind::Block(block) => return self.block(block),
            ast::ExprKind::Unary { op, operand } => self.unary(expr.span, *op, operand),
            ast::ExprKind::Binary { op, lhs, rhs } => self.binary(expr.span, *op, lhs, rhs),
            ast::ExprKind::Closure { params, body } => self.closure(expr.span, params, body),
            ast::ExprKind::List(items) => {
                ExprKind::List(items.iter().map(|item| self.expr(item)).collect())
            }
            ast::ExprKind::Range { start, end } => ExprKind::Range {
                start: self.boxed(start),
                end: self.boxed(end),
            },
            ast::ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => ExprKind::If {
                cond: self.boxed(cond),
                then_branch: Box::new(self.block(then_block)),
                else_branch: else_branch.as_ref().map(|e| self.boxed(e)),
            },
            ast::ExprKind::Call { callee, args } => self.call(expr.span, callee, args),
            ast::ExprKind::Try(_) if self.in_contract.get() => {
                ExprKind::Unsupported("a `?` in a contract".to_string())
            }
            ast::ExprKind::Try(operand) => match self.resolutions.get(&expr.span) {
                Some(Resolution::Try(convert)) => ExprKind::Try {
                    operand: self.boxed(operand),
                    convert: convert.clone(),
                    type_args: self.type_args_at(expr.span),
                },
                _ => self.unsupported(expr.span, "this `?`"),
            },
            ast::ExprKind::Scope {
                sched: None, body, ..
            } => ExprKind::Scope(Box::new(self.block(body))),
            ast::ExprKind::Scope {
                sched: Some(sched),
                body,
                ..
            } => ExprKind::SchedScope {
                sched: self.boxed(sched),
                body: Box::new(self.block(body)),
            },
            ast::ExprKind::Match { scrutinee, arms } => {
                let arms: Option<Vec<Arm>> = arms.iter().map(|arm| self.arm(arm)).collect();
                match arms {
                    Some(arms) => ExprKind::Match {
                        scrutinee: self.boxed(scrutinee),
                        arms,
                    },
                    None => self.unsupported(expr.span, "a pattern in this `match`"),
                }
            }
            ast::ExprKind::SinkStr { tag, .. } => {
                self.unsupported(expr.span, &format!("a `{tag}\"...\"` literal"))
            }
        };
        let ty = self.type_at(expr.span);
        Expr {
            kind: self.secret(kind, &ty, expr.span),
            ty,
            span: expr.span,
        }
    }

    /// A unary operator: `!`, `-` (a negative literal is one value) or `~`.
    fn unary(&self, span: Span, op: UnaryOp, operand: &ast::Expr) -> ExprKind {
        match (op, &operand.kind) {
            (UnaryOp::Not, _) => ExprKind::Not(self.boxed(operand)),
            // A negative literal is one value, so `-128` fits `I8`.
            (UnaryOp::Neg, ast::ExprKind::Int(text)) => self.int_literal(text, true, span),
            (UnaryOp::Neg, ast::ExprKind::Float(text)) => self.float_literal(text, true, span),
            (UnaryOp::Neg, _) if self.type_at(operand.span) == Type::Float => {
                ExprKind::FloatNeg(self.boxed(operand))
            }
            (UnaryOp::Neg, _) => match self.resolutions.get(&span) {
                Some(Resolution::Int(int)) => ExprKind::Neg {
                    operand: self.boxed(operand),
                    int: *int,
                },
                _ => self.unsupported(span, "`-` on this type"),
            },
            (UnaryOp::BitNot, _) => match self.resolutions.get(&span) {
                Some(Resolution::Int(int)) => ExprKind::BitNot {
                    operand: self.boxed(operand),
                    int: *int,
                },
                _ => self.unsupported(span, "`~` on this type"),
            },
        }
    }

    /// A closure, with the slots it captures that the checker found.
    fn closure(&self, span: Span, params: &[ast::ClosureParam], body: &ast::Expr) -> ExprKind {
        match self.resolutions.get(&span) {
            Some(Resolution::Closure {
                captures,
                captures_self,
                height,
            }) => {
                // A closure's `return` and `?` leave the closure.
                let outer = self.in_contract.replace(false);
                let body = self.expr(body);
                self.in_contract.set(outer);
                ExprKind::Closure(Arc::new(Closure {
                    params: params
                        .iter()
                        .map(|p| Param {
                            name: p.name.name.clone(),
                            ty: self.type_at(p.name.span),
                            binds: p.name.name != "_",
                            by_ref: false,
                            annotation: p.ty.as_ref().map(|ty| ty.span),
                        })
                        .collect(),
                    captures: captures.clone(),
                    captures_self: *captures_self,
                    height: *height,
                    // A closure whose type is not known is `cap fn`: the
                    // safe side.
                    bearing: !matches!(
                        self.typing
                            .types
                            .get(&span)
                            .map(|ty| self.convert(Some(ty), span)),
                        Some(Type::Fn { cap: false, .. })
                    ),
                    body,
                }))
            }
            _ => self.unsupported(span, "this closure"),
        }
    }

    /// A call of one of `Array`'s conversions, whose bodies are `std.core`
    /// functions that work on lists: `to_bytes` takes the list, and
    /// `from_list` and `from_bytes` take the length the result's type holds
    /// as a last argument, because an array's length exists only in its
    /// type (ADR 0071). `None` for any other call.
    fn array_conversion(
        &self,
        span: Span,
        callee: &ast::Expr,
        args: &[ast::Arg],
    ) -> Option<ExprKind> {
        let (Some(Resolution::Call(function) | Resolution::Method(function)), receiver) = (
            self.resolutions.get(&span),
            match &callee.kind {
                ast::ExprKind::Field { base, .. } => Some(base),
                _ => None,
            },
        ) else {
            return None;
        };
        let Callee::Function(name) = function else {
            return None;
        };
        let name = name.strip_prefix("pkg.std.core.array_")?;
        let mut lowered: Vec<Expr> = match (name, receiver) {
            ("to_bytes", Some(base)) => vec![self.expr(base)],
            ("from_list" | "from_bytes", _) => args.iter().map(|a| self.expr(&a.value)).collect(),
            _ => return None,
        };
        let mut type_args = Vec::new();
        if name != "to_bytes" {
            let array = self
                .typing
                .types
                .get(&span)
                .and_then(|result| result.args_of(ty::RESULT, 2))
                .and_then(|a| a.first()?.args_of(ty::ARRAY, 2));
            let length = array.and_then(|a| self.length_expr(a.get(1), span));
            let (Some(array), Some(length)) = (array, length) else {
                return Some(self.unsupported(span, "an array whose length is not known"));
            };
            if name == "from_list" {
                type_args.push(self.convert(array.first(), span));
            }
            lowered.push(length);
        }
        Some(ExprKind::Call {
            callee: function.clone(),
            type_args,
            args: lowered,
        })
    }

    /// The length `ty` as an expression: its value when it is a number, and
    /// otherwise [`ExprKind::Length`] when it names a generic parameter or
    /// an associated length, which [`super::specialize`] gives a value for
    /// each instance of the function (ADR 0007, "type arguments at run
    /// time"). `None` when it is neither.
    fn length_expr(&self, ty: Option<&Ty>, span: Span) -> Option<Expr> {
        let ty = ty?;
        let int = Type::Int(IntType::Int);
        let kind = match ty.length_value() {
            Some(length) => ExprKind::Int(i128::from(length), IntType::Int),
            None if matches!(ty, Ty::Param(_)) || crate::length::is_compound_ty(ty) => {
                ExprKind::Length(self.convert(Some(ty), span))
            }
            None => return None,
        };
        Some(Expr {
            kind,
            ty: int,
            span,
        })
    }

    /// A call of `CryptoKey.take`, which takes the length the result's type holds
    /// as a last argument, because a key's length exists only in its type
    /// (ADR 0082). `None` for any other call.
    fn key_take(&self, span: Span, args: &[ast::Arg]) -> Option<ExprKind> {
        let Some(Resolution::Call(callee @ Callee::Intrinsic(name))) = self.resolutions.get(&span)
        else {
            return None;
        };
        if name.as_str() != "CryptoKey.take" {
            return None;
        }
        let key = self
            .typing
            .types
            .get(&span)
            .and_then(|result| result.args_of(ty::RESULT, 2))
            .and_then(|a| a.first()?.args_of("CryptoKey", 1));
        let Some(length) = key.and_then(|a| self.length_expr(a.first(), span)) else {
            return Some(self.unsupported(span, "a key whose length is not known"));
        };
        let mut lowered: Vec<Expr> = args.iter().map(|a| self.expr(&a.value)).collect();
        lowered.push(length);
        Some(ExprKind::Call {
            callee: callee.clone(),
            type_args: Vec::new(),
            args: lowered,
        })
    }

    /// A call, as the checker resolved it: a function, a method (a mutating
    /// one writes its receiver back), a closure value, or a constructor.
    fn call(&self, span: Span, callee: &ast::Expr, args: &[ast::Arg]) -> ExprKind {
        if let Some(call) = self.array_conversion(span, callee, args) {
            return call;
        }
        if let Some(call) = self.key_take(span, args) {
            return call;
        }
        let args = args.iter().map(|a| self.expr(&a.value));
        match (&callee.kind, self.resolutions.get(&span)) {
            (ast::ExprKind::Field { base, .. }, Some(Resolution::Method(callee))) => {
                ExprKind::Call {
                    callee: callee.clone(),
                    type_args: self.type_args_at(span),
                    args: std::iter::once(self.expr(base)).chain(args).collect(),
                }
            }
            (ast::ExprKind::Field { base, .. }, Some(Resolution::MutatingMethod(callee))) => {
                match self.place(base) {
                    // `List.sort` is `list_sorted` of the receiver,
                    // assigned back when it has returned, so a panic
                    // in the sort leaves the list as it was.
                    Some(receiver) if matches!(callee, Callee::Function(f) if f == "pkg.std.core.list_sorted") =>
                    {
                        let ty = self.type_at(base.span);
                        let read = Expr {
                            kind: self.expr(base).kind,
                            ty,
                            span: base.span,
                        };
                        ExprKind::Block {
                            stmts: vec![Stmt::Assign {
                                place: receiver,
                                value: Expr {
                                    kind: ExprKind::Call {
                                        callee: callee.clone(),
                                        type_args: self.type_args_at(span),
                                        args: vec![read.clone()],
                                    },
                                    ty: read.ty.clone(),
                                    span,
                                },
                                span,
                            }],
                            value: None,
                        }
                    }
                    Some(receiver) => ExprKind::MutatingCall {
                        callee: callee.clone(),
                        type_args: self.type_args_at(span),
                        receiver,
                        args: args.collect(),
                    },
                    // A temporary, such as a call's result: the
                    // change is not kept.
                    None => ExprKind::Call {
                        callee: callee.clone(),
                        type_args: self.type_args_at(span),
                        args: std::iter::once(self.expr(base)).chain(args).collect(),
                    },
                }
            }
            (_, Some(Resolution::Call(callee))) => ExprKind::Call {
                callee: callee.clone(),
                type_args: self.type_args_at(span),
                args: args.collect(),
            },
            (_, Some(Resolution::CallValue)) => ExprKind::CallValue {
                callee: self.boxed(callee),
                args: args.collect(),
            },
            (_, Some(Resolution::Construct(ctor))) => ExprKind::Construct {
                ctor: ctor.clone(),
                fields: args.collect(),
            },
            _ => self.unsupported(span, "this call"),
        }
    }

    /// A `match` arm, or `None` when its pattern cannot be lowered yet.
    fn arm(&self, arm: &ast::MatchArm) -> Option<Arm> {
        Some(Arm {
            pattern: self.pattern(&arm.pattern)?,
            guard: arm.guard.as_ref().map(|g| self.expr(g)),
            body: self.expr(&arm.body),
        })
    }

    fn pattern(&self, pattern: &ast::Pattern) -> Option<Pattern> {
        let constructor = || match self.resolutions.get(&pattern.span) {
            Some(Resolution::Construct(ctor)) => Some(ctor.clone()),
            _ => None,
        };
        Some(match &pattern.kind {
            PatternKind::Wildcard => Pattern::Wildcard,
            // An uppercase name is a fieldless variant (ADR 0005).
            PatternKind::Binding(ident)
                if ident.name.starts_with(|c: char| c.is_ascii_uppercase()) =>
            {
                Pattern::Construct {
                    ctor: constructor()?,
                    fields: Vec::new(),
                }
            }
            PatternKind::Binding(ident) if ident.name == "_" => Pattern::Wildcard,
            PatternKind::Binding(ident) => Pattern::Bind(self.type_at(ident.span)),
            PatternKind::Literal(literal) => Pattern::Literal(self.expr(literal)),
            PatternKind::Constructor { args, .. } => Pattern::Construct {
                ctor: constructor()?,
                fields: args
                    .iter()
                    .map(|arg| self.pattern(&arg.pattern))
                    .collect::<Option<_>>()?,
            },
        })
    }

    /// A name in value position: a local, by the slot it resolved to, a
    /// fieldless variant, or a function.
    fn local(&self, ident: &ast::Ident) -> ExprKind {
        match self.resolutions.get(&ident.span) {
            Some(Resolution::Local(slot)) => ExprKind::Local(*slot),
            Some(Resolution::FnValue(callee)) => ExprKind::FnValue {
                callee: callee.clone(),
                type_args: self.type_args_at(ident.span),
            },
            Some(Resolution::Const(name)) => ExprKind::Call {
                callee: Callee::Function(name.clone()),
                type_args: Vec::new(),
                args: Vec::new(),
            },
            Some(Resolution::Construct(ctor)) => ExprKind::Construct {
                ctor: ctor.clone(),
                fields: Vec::new(),
            },
            _ => self.unsupported(ident.span, &format!("`{}` as a value", ident.name)),
        }
    }

    /// An integer literal as written (digits and `_` separators), negated
    /// when `negative`, of the type the checker recorded at `span`. The
    /// checker has already checked that it fits.
    fn int_literal(&self, text: &str, negative: bool, span: Span) -> ExprKind {
        let Some(Resolution::Int(int)) = self.resolutions.get(&span) else {
            return self.unsupported(span, "an integer literal of a type not known");
        };
        let digits: String = text.chars().filter(|&c| c != '_').collect();
        match digits.parse::<i128>() {
            Ok(value) if negative => ExprKind::Int(-value, *int),
            Ok(value) => ExprKind::Int(value, *int),
            Err(_) => self.unsupported(span, "an integer literal this large"),
        }
    }

    /// A float literal as written, negated when `negative`: its value
    /// rounded to nearest, ties to even. The checker has already checked
    /// that it is finite.
    fn float_literal(&self, text: &str, negative: bool, span: Span) -> ExprKind {
        match crate::body::parse_float_literal(text, negative) {
            Some(value) => ExprKind::Float(value.to_bits()),
            None => self.unsupported(span, "a float literal"),
        }
    }

    /// The node at `span` the checked program cannot express: named as
    /// the checker recorded it, or else as `what`.
    fn unsupported(&self, span: Span, what: &str) -> ExprKind {
        match self.resolutions.get(&span) {
            Some(Resolution::Unsupported(named)) => ExprKind::Unsupported(named.clone()),
            _ => ExprKind::Unsupported(what.to_string()),
        }
    }

    /// `base.name` outside a call: a struct's field, or a fieldless
    /// variant such as `Shape.Empty`.
    fn field(&self, span: Span, base: &ast::Expr, name: &ast::Ident) -> ExprKind {
        match (
            self.resolutions.get(&name.span),
            self.resolutions.get(&span),
        ) {
            (Some(Resolution::Field(index)), _) => ExprKind::Field {
                base: self.boxed(base),
                index: *index,
            },
            (Some(Resolution::FnValue(callee)), _) => ExprKind::FnValue {
                callee: callee.clone(),
                type_args: self.type_args_at(name.span),
            },
            (_, Some(Resolution::Construct(ctor))) => ExprKind::Construct {
                ctor: ctor.clone(),
                fields: Vec::new(),
            },
            _ => self.unsupported(span, &format!("`.{}` here", name.name)),
        }
    }

    fn binary(&self, span: Span, op: BinaryOp, lhs: &ast::Expr, rhs: &ast::Expr) -> ExprKind {
        let resolved = self.resolutions.get(&span);
        if self.type_at(lhs.span) == Type::Float {
            return match op {
                BinaryOp::Add
                | BinaryOp::Sub
                | BinaryOp::Mul
                | BinaryOp::Div
                | BinaryOp::Eq
                | BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge => ExprKind::FloatBinary {
                    op,
                    lhs: self.boxed(lhs),
                    rhs: self.boxed(rhs),
                },
                _ => self.unsupported(span, &format!("`{}` on this type", op.text())),
            };
        }
        if let (BinaryOp::Eq | BinaryOp::Ne, Some(Resolution::EqualityVia(eq))) = (op, resolved) {
            let call = ExprKind::Call {
                callee: eq.clone(),
                type_args: self.type_args_at(span),
                args: vec![self.expr(lhs), self.expr(rhs)],
            };
            if op == BinaryOp::Eq {
                return call;
            }
            return ExprKind::Not(Box::new(Expr {
                kind: call,
                ty: Type::Bool,
                span,
            }));
        }
        if let (
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge,
            Some(Resolution::OrderVia(cmp)),
        ) = (op, resolved)
        {
            return self.order_test(span, op, cmp, lhs, rhs);
        }
        let int = match op {
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Rem
            | BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => match resolved {
                Some(Resolution::Int(int)) => Some(*int),
                _ => return self.unsupported(span, &format!("`{}` on this type", op.text())),
            },
            BinaryOp::Eq | BinaryOp::Ne if resolved != Some(&Resolution::Equality) => {
                return self.unsupported(span, &format!("`{}` on this type", op.text()));
            }
            _ => None,
        };
        ExprKind::Binary {
            op,
            lhs: self.boxed(lhs),
            rhs: self.boxed(rhs),
            int,
        }
    }

    /// `lhs op rhs` for an `Option` or `List`, where `op` is `<`, `<=`,
    /// `>` or `>=`: `match lhs.cmp(rhs)` with `true` for the orderings
    /// `op` holds for (ADR 0034).
    fn order_test(
        &self,
        span: Span,
        op: BinaryOp,
        cmp: &Callee,
        lhs: &ast::Expr,
        rhs: &ast::Expr,
    ) -> ExprKind {
        let ordering = Type::Named {
            name: crate::builtins::ORDERING.to_string(),
            args: Vec::new(),
        };
        let at = |kind| Expr {
            kind,
            ty: Type::Bool,
            span,
        };
        let holds = |variant: &str| match (op, variant) {
            (BinaryOp::Lt, "Less") | (BinaryOp::Gt, "Greater") => true,
            (BinaryOp::Le, "Greater") | (BinaryOp::Ge, "Less") => false,
            (BinaryOp::Le | BinaryOp::Ge, _) => true,
            _ => false,
        };
        let arm = |variant: &str| Arm {
            pattern: Pattern::Construct {
                ctor: Construct {
                    ty: crate::builtins::ORDERING.to_string(),
                    variant: Some(variant.to_string()),
                },
                fields: Vec::new(),
            },
            guard: None,
            body: at(ExprKind::Bool(holds(variant))),
        };
        ExprKind::Match {
            scrutinee: Box::new(Expr {
                kind: ExprKind::Call {
                    callee: cmp.clone(),
                    type_args: self.type_args_at(span),
                    args: vec![self.expr(lhs), self.expr(rhs)],
                },
                ty: ordering,
                span,
            }),
            arms: vec![arm("Less"), arm("Equal"), arm("Greater")],
        }
    }

    /// A string literal: plain text, or text with holes.
    fn string(&self, parts: &[StrPart]) -> ExprKind {
        match parts {
            [] => return ExprKind::Str(String::new()),
            [StrPart::Text { value, .. }] => return ExprKind::Str(value.clone()),
            _ => {}
        }
        let mut lowered = Vec::with_capacity(parts.len());
        for part in parts {
            match part {
                StrPart::Text { value, .. } => lowered.push(Part::Text(value.clone())),
                StrPart::Hole { path, span } => {
                    let (Some(Resolution::Display(display)), Some(value)) =
                        (self.resolutions.get(span), self.hole(path))
                    else {
                        return self.unsupported(*span, "this interpolation hole");
                    };
                    lowered.push(Part::Hole {
                        value: Box::new(value),
                        display: display.clone(),
                        type_args: self.type_args_at(*span),
                    });
                }
            }
        }
        ExprKind::Interpolated(lowered)
    }

    /// A hole's path, `name` or `name.field...`, as the expression that
    /// reads it.
    fn hole(&self, path: &[ast::Ident]) -> Option<Expr> {
        let (first, fields) = path.split_first()?;
        let mut value = Expr {
            kind: if first.name == "self" {
                ExprKind::SelfValue
            } else {
                self.local(first)
            },
            ty: self.type_at(first.span),
            span: first.span,
        };
        for name in fields {
            let Some(Resolution::Field(index)) = self.resolutions.get(&name.span) else {
                return None;
            };
            let span = Span {
                start: first.span.start,
                end: name.span.end,
            };
            value = Expr {
                kind: ExprKind::Field {
                    base: Box::new(value),
                    index: *index,
                },
                ty: self.type_at(span),
                span,
            };
        }
        Some(value)
    }
}

/// The functions among `items`, the methods of an impl or a trait.
fn fn_decls(items: &[Item]) -> impl Iterator<Item = &FnDecl> {
    items.iter().filter_map(|item| match &item.kind {
        ItemKind::Fn(f) => Some(f),
        _ => None,
    })
}

/// The last segment of a path type, such as `Point` or `Display`.
fn path_name(ty: &ast::Type) -> Option<&str> {
    match &ty.kind {
        TypeKind::Path { segments, .. } => segments.last().map(|s| s.name.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::array_words;

    #[test]
    fn a_source_that_does_not_lex_still_counts_as_using_arrays() {
        // A string that never ends does not lex: the export must refuse
        // it, not read it as an array-free program.
        let src = "let a = \"unterminated Array";
        let words = array_words(src);
        assert_eq!(words.len(), 1, "fails closed: {words:?}");
        assert_eq!((words[0].start, words[0].end), (0, src.len()));
    }

    #[test]
    fn each_word_array_is_a_use() {
        let words = array_words("fn f(a: Array<Int, 2>, b: Array<Int, 3>) {}");
        assert_eq!(words.len(), 2);
    }
}
