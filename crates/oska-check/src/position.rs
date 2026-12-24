// SPDX-License-Identifier: Apache-2.0
//! The **position index**: what an editor asks of a place in the code.
//! For each name in the source, the index keeps what it is (a local, a
//! function, a field, a type, a variant, a method), its type, the place
//! it is defined, and, from the definitions, every reference to it
//! (spec #275, ticket #1217).
//!
//! The index is built by one walk of the linked module (`link.rs`), which
//! has already rewritten every reference to an item into the item's key,
//! beside the types and resolutions that checking bodies recorded
//! (`program/lower.rs`). It is built whether or not the program has
//! diagnostics, from whatever solved: a body that failed to check still
//! has its locals, and the names of an unaffected function still answer.
//! `Local` resolutions are slot numbers with no place, so the walk keeps
//! its own scopes (a `let` after a use does not bind it, a shadowing `let`
//! hides the first) rather than read the slot.
//!
//! Spans are offsets into the file they are in. The walk makes them
//! offsets into the joined text of a package, and `package.rs` turns them
//! into per-file ones when it locates the report, as it does a
//! diagnostic's.

use std::collections::{HashMap, HashSet};

use oska_syntax::ast::{
    self, Block, Expr, ExprKind, Fields, FnDecl, GenericParam, Item, ItemKind, Module, Pattern,
    PatternKind, StmtKind, StrPart, TypeKind,
};
use oska_syntax::Span;

use crate::authority::capability_bearing;
use crate::collect::Decls;
use crate::link::Modules;
use crate::program::lower::{Resolution, Resolutions, Typing};
use crate::ty::Ty;

/// What a name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A `let`, `for` or closure binding, or a pattern's name.
    Local,
    /// A function's parameter, `self` included.
    Param,
    /// A function.
    Function,
    /// A method or associated function of a type or trait.
    Method,
    /// A module constant.
    Const,
    /// A struct or enum.
    Type,
    /// A trait.
    Trait,
    /// A generic parameter.
    TypeParam,
    /// An enum variant.
    Variant,
    /// A field of a struct or a variant.
    Field,
}

/// Whether an entry declares its name or uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Definition,
    Reference,
}

/// A place in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// Index into [`PositionIndex::files`].
    pub file: usize,
    pub span: Span,
}

/// One name in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub file: usize,
    /// The name's own text.
    pub span: Span,
    pub kind: Kind,
    pub role: Role,
    /// The name as the program knows it: `shout` for a local, the key of
    /// an item (`pkg.util.text.shout`), `Type.method` for a method.
    pub name: String,
    /// The type of the value the name stands for, written as in source,
    /// when inference solved it. For a function, its signature.
    pub ty: Option<String>,
    /// Where the name is defined; for a definition, itself. `None` for a
    /// name the prelude or a type the checker could not resolve.
    pub definition: Option<Place>,
    /// For a `let` binding, and every use of one: the span of the value it
    /// was given, so a hover can say what a capability was narrowed from.
    pub initializer: Option<Span>,
    /// Whether the value the name stands for holds authority: its type
    /// is capability-bearing (a built-in capability, a `cap fn`, or a
    /// type that contains one). Set for a local or a parameter and each
    /// use of one, from the checker's own types, never from the name's
    /// text; `false` where the type is unsolved.
    pub authority: bool,
    /// For a local (a `let`, `for`, closure or pattern name, or the binding
    /// of an `ensures`), the bytes where the name can be used: from the end
    /// of its `let` statement, or of its own name, to the end of the block
    /// or arm that holds it. `None` for anything else, a parameter included
    /// (the whole function).
    pub scope: Option<Span>,
}

/// Every name of a program, by file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PositionIndex {
    /// The path of each file, in package order. A single module checked
    /// as text has one, empty.
    pub files: Vec<String>,
    /// Sorted by file, then start, then end.
    pub entries: Vec<Entry>,
    /// Every `todo()` call, in source order: what the code there may use.
    pub holes: Vec<Hole>,
}

/// A `todo()` call, and what is in scope at it: the facts of the hole
/// note (`hole.rs`) and of `oskac context`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hole {
    /// Index into [`PositionIndex::files`].
    pub file: usize,
    /// The whole call.
    pub span: Span,
    /// The type the call must give, written as in source, when inference
    /// solved it.
    pub expected: Option<String>,
    /// The values in scope: parameters and locals, outermost first, with a
    /// shadowed name left out, then the module's constants by name.
    pub names: Vec<HoleName>,
}

/// A value in scope at a [`Hole`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoleName {
    pub name: String,
    pub kind: Kind,
    /// The name's type, written as in source, when known.
    pub ty: Option<String>,
    /// The value holds authority: its type is capability-bearing.
    pub authority: bool,
}

impl PositionIndex {
    /// The innermost name at byte `offset` of the file at `path`: the
    /// narrowest entry whose span holds the offset (its end included, so
    /// a cursor just after a name finds it).
    pub fn at(&self, path: &str, offset: usize) -> Option<&Entry> {
        let file = self.files.iter().position(|f| f == path)?;
        self.entries
            .iter()
            .filter(|e| {
                e.file == file && e.span.start <= offset && offset <= e.span.end.max(e.span.start)
            })
            .min_by_key(|e| e.span.end - e.span.start)
    }

    /// Every entry that uses the definition `place`, in file and source
    /// order, the definition itself not included.
    pub fn references(&self, place: Place) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|e| e.role == Role::Reference && e.definition == Some(place))
            .collect()
    }

    /// The place `entry` is defined at.
    pub fn definition(&self, entry: &Entry) -> Option<Place> {
        entry.definition
    }

    /// The path of the file at `index`.
    pub fn path(&self, index: usize) -> Option<&str> {
        self.files.get(index).map(String::as_str)
    }

    /// The same index with each span, an offset into the joined text of a
    /// package, made an offset into its file. `locate` gives the file's
    /// index in package order and the span in that file.
    pub(crate) fn located(
        mut self,
        files: Vec<String>,
        locate: impl Fn(Span) -> (usize, Span),
    ) -> PositionIndex {
        for entry in &mut self.entries {
            let (file, span) = locate(entry.span);
            entry.file = file;
            entry.span = span;
            if let Some(place) = &mut entry.definition {
                let (file, span) = locate(place.span);
                *place = Place { file, span };
            }
            entry.initializer = entry.initializer.map(|span| locate(span).1);
            entry.scope = entry.scope.map(|scope| Span {
                start: locate(scope).1.start,
                end: locate(Span {
                    start: scope.end.saturating_sub(1).max(scope.start),
                    end: scope.end,
                })
                .1
                .end,
            });
        }
        for hole in &mut self.holes {
            let (file, span) = locate(hole.span);
            hole.file = file;
            hole.span = span;
        }
        self.files = files;
        self.entries
            .sort_by_key(|e| (e.file, e.span.start, e.span.end));
        self
    }
}

/// Build the index of `module`, whose spans are offsets into one text.
pub(crate) fn build(
    module: &Module,
    resolutions: &Resolutions,
    typing: &Typing,
    decls: &Decls,
    modules: &Modules,
) -> PositionIndex {
    let mut builder = Builder {
        modules,
        globals: Globals::collect(module),
        resolutions,
        typing,
        entries: Vec::new(),
        scopes: Vec::new(),
        generics: Vec::new(),
        length_params: Vec::new(),
        self_type: None,
        decls,
        holders: HashSet::new(),
        holes: Vec::new(),
    };
    builder.module(module);
    let mut entries = builder.entries;
    let holders = builder.holders;
    let holes = builder.holes;
    let initializers: HashMap<Span, Span> = entries
        .iter()
        .filter(|e| e.role == Role::Definition)
        .filter_map(|e| Some((e.span, e.initializer?)))
        .collect();
    for entry in &mut entries {
        if entry.role == Role::Reference {
            entry.initializer = entry
                .definition
                .and_then(|place| initializers.get(&place.span).copied());
        }
    }
    for entry in &mut entries {
        entry.authority = matches!(entry.kind, Kind::Local | Kind::Param)
            && entry
                .definition
                .is_some_and(|place| holders.contains(&place.span));
    }
    entries.sort_by_key(|e| (e.span.start, e.span.end));
    entries.dedup_by(|a, b| a.span == b.span && a.role == b.role && a.kind == b.kind);
    PositionIndex {
        files: vec![String::new()],
        entries,
        holes,
    }
}

/// The names the module declares at its top level and in its types.
#[derive(Default)]
struct Globals {
    /// Functions and constants, by key.
    values: HashMap<String, (Span, Kind, Option<String>)>,
    /// Structs, enums and traits, by key.
    types: HashMap<String, Span>,
    /// The keys in `types` that are traits.
    traits: HashSet<String>,
    /// Variants, by enum key and name.
    variants: HashMap<(String, String), Span>,
    /// Fields, by the key of the struct, or of the enum and the variant
    /// (`Enum.Variant`), and the field's name.
    fields: HashMap<(String, String), (Span, String)>,
    /// Methods and associated functions, by the type's key and the name.
    methods: HashMap<(String, String), (Span, String)>,
}

impl Globals {
    fn collect(module: &Module) -> Globals {
        let mut globals = Globals::default();
        for item in &module.items {
            globals.item(item);
        }
        globals
    }

    fn item(&mut self, item: &Item) {
        match &item.kind {
            ItemKind::Fn(f) => {
                let sig = fn_signature(f);
                self.values.entry(f.name.name.clone()).or_insert((
                    f.name.span,
                    Kind::Function,
                    Some(sig),
                ));
            }
            ItemKind::Const(c) => {
                self.values.entry(c.name.name.clone()).or_insert((
                    c.name.span,
                    Kind::Const,
                    Some(type_text(&c.ty)),
                ));
            }
            ItemKind::Struct(s) => {
                self.types.entry(s.name.name.clone()).or_insert(s.name.span);
                self.fields_of(&s.name.name, &s.fields);
            }
            ItemKind::Enum(e) => {
                self.types.entry(e.name.name.clone()).or_insert(e.name.span);
                for variant in &e.variants {
                    self.variants
                        .entry((e.name.name.clone(), variant.name.name.clone()))
                        .or_insert(variant.name.span);
                    self.fields_of(
                        &format!("{}.{}", e.name.name, variant.name.name),
                        &variant.fields,
                    );
                }
            }
            ItemKind::Trait(t) => {
                self.types.entry(t.name.name.clone()).or_insert(t.name.span);
                self.traits.insert(t.name.name.clone());
                for method in &t.methods {
                    self.method(&t.name.name, method);
                }
            }
            ItemKind::Impl(i) => {
                if let Some(head) = type_head(&i.target) {
                    for method in &i.methods {
                        self.method(&head, method);
                    }
                }
            }
            ItemKind::Use(_) | ItemKind::Test(_) | ItemKind::Error => {}
        }
    }

    fn method(&mut self, owner: &str, item: &Item) {
        if let ItemKind::Fn(f) = &item.kind {
            self.methods
                .entry((owner.to_string(), f.name.name.clone()))
                .or_insert((f.name.span, fn_signature(f)));
        }
    }

    fn fields_of(&mut self, owner: &str, fields: &Fields) {
        let list = match fields {
            Fields::Named(list) | Fields::Positional(list) => list,
            Fields::Unit => return,
        };
        for field in list {
            if let Some(name) = &field.name {
                self.fields
                    .entry((owner.to_string(), name.name.clone()))
                    .or_insert((name.span, type_text(&field.ty)));
            }
        }
    }
}

/// The head of a written type: its last segment's text, which is a key
/// once linked.
fn type_head(ty: &ast::Type) -> Option<String> {
    match &ty.kind {
        TypeKind::Path { segments, .. } => segments.last().map(|s| s.name.clone()),
        _ => None,
    }
}

/// A written type, as it reads in source.
pub fn type_text(ty: &ast::Type) -> String {
    match &ty.kind {
        TypeKind::Path { segments, args } => {
            let name = segments
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            if args.is_empty() {
                name
            } else {
                let args: Vec<String> = args.iter().map(type_text).collect();
                format!("{name}<{}>", args.join(", "))
            }
        }
        TypeKind::Unit => "()".to_string(),
        TypeKind::Length(digits) => digits.clone(),
        TypeKind::LengthExpr { op, lhs, rhs } => {
            let precedence = |ty: &ast::Type| match &ty.kind {
                TypeKind::LengthExpr {
                    op: ast::BinaryOp::Mul | ast::BinaryOp::Div | ast::BinaryOp::Rem,
                    ..
                } => 2,
                TypeKind::LengthExpr { .. } => 1,
                _ => 3,
            };
            let own = if matches!(
                op,
                ast::BinaryOp::Mul | ast::BinaryOp::Div | ast::BinaryOp::Rem
            ) {
                2
            } else {
                1
            };
            let side = |ty: &ast::Type, strict: bool| {
                let text = type_text(ty);
                if precedence(ty) < own || (strict && precedence(ty) == own) {
                    format!("({text})")
                } else {
                    text
                }
            };
            format!("{} {} {}", side(lhs, false), op.text(), side(rhs, true))
        }
        TypeKind::Fn {
            cap,
            params,
            return_type,
        } => {
            let params: Vec<String> = params.iter().map(type_text).collect();
            let cap = if *cap { "cap " } else { "" };
            match return_type {
                Some(ret) => format!("{cap}fn({}) -> {}", params.join(", "), type_text(ret)),
                None => format!("{cap}fn({})", params.join(", ")),
            }
        }
    }
}

/// A function's signature, as it reads in source.
pub(crate) fn fn_signature(f: &FnDecl) -> String {
    let mut params: Vec<String> = Vec::new();
    if let Some(receiver) = &f.receiver {
        params.push(if receiver.mutable { "var self" } else { "self" }.to_string());
    }
    params.extend(
        f.params
            .iter()
            .map(|p| format!("{}: {}", p.name.name, type_text(&p.ty))),
    );
    let ret = f
        .return_type
        .as_ref()
        .map_or(String::new(), |t| format!(" -> {}", type_text(t)));
    let generics = if f.generics.is_empty() {
        String::new()
    } else {
        let written: Vec<String> = f
            .generics
            .iter()
            .map(|g| {
                if g.is_const {
                    format!("const {}: Int", g.name.name)
                } else if g.bounds.is_empty() {
                    g.name.name.clone()
                } else {
                    let bounds: Vec<String> = g.bounds.iter().map(type_text).collect();
                    format!("{}: {}", g.name.name, bounds.join(" + "))
                }
            })
            .collect();
        format!("<{}>", written.join(", "))
    };
    format!(
        "fn {}{generics}({}){ret}",
        short(&f.name.name),
        params.join(", ")
    )
}

/// The last segment of an item's key: what the author wrote.
fn short(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// A type the inference solved completely, written as in source.
fn solved(ty: &Ty) -> Option<String> {
    fn complete(ty: &Ty) -> bool {
        match ty {
            Ty::Named(_, args, _) => args.iter().all(complete),
            Ty::Unit | Ty::Param(_) | Ty::Never => true,
            Ty::Fn { params, ret, .. } => params.iter().all(complete) && complete(ret),
            Ty::Var(_) | Ty::Error => false,
        }
    }
    complete(ty).then(|| ty.to_string())
}

struct Builder<'a> {
    /// Which module each part of the text is in, for the constants a hole
    /// can name.
    modules: &'a Modules,
    globals: Globals,
    resolutions: &'a Resolutions,
    typing: &'a Typing,
    entries: Vec<Entry>,
    /// The locals in scope, innermost last.
    scopes: Vec<(String, Span, Kind)>,
    /// The generic parameters in scope, innermost last.
    generics: Vec<(String, Span)>,
    /// The definition span of each length parameter (`const N: Int`), which
    /// hover shows as written (ADR 0071).
    length_params: Vec<Span>,
    /// The key of the type whose methods are being walked.
    self_type: Option<String>,
    decls: &'a Decls<'a>,
    /// The definition spans of the locals and parameters whose value holds
    /// authority.
    holders: HashSet<Span>,
    /// Every `todo()` call met so far.
    holes: Vec<Hole>,
}

impl Builder<'_> {
    /// Record the `todo()` call `call`: its expected type and the values
    /// in scope at it.
    fn hole(&mut self, call: &Expr) {
        let mut names: Vec<HoleName> = Vec::new();
        for (name, span, kind) in &self.scopes {
            let ty = self
                .entries
                .iter()
                .rev()
                .find(|e| e.role == Role::Definition && e.span == *span)
                .and_then(|e| e.ty.clone());
            // An inner binding hides an outer one of its name.
            names.retain(|n| n.name != *name);
            names.push(HoleName {
                name: name.clone(),
                kind: *kind,
                ty,
                authority: self.holders.contains(span),
            });
        }
        // The constants of the module the call is in, not another's.
        let module = self.modules.at(call.span.start);
        let mut consts: Vec<(&str, &Option<String>)> = self
            .globals
            .values
            .iter()
            .filter(|(_, (span, kind, _))| {
                *kind == Kind::Const && self.modules.at(span.start) == module
            })
            .map(|(name, (_, _, ty))| (short(name), ty))
            .collect();
        consts.sort();
        for (name, ty) in consts {
            if !names.iter().any(|n| n.name == name) {
                names.push(HoleName {
                    name: name.to_string(),
                    kind: Kind::Const,
                    ty: ty.clone(),
                    authority: false,
                });
            }
        }
        self.holes.push(Hole {
            file: 0,
            span: call.span,
            expected: self.type_of(call.span),
            names,
        });
    }

    /// The kind of a reference to the type or trait `name`.
    fn type_kind(&self, name: &str) -> Kind {
        if self.globals.traits.contains(name) {
            Kind::Trait
        } else {
            Kind::Type
        }
    }

    /// Note that the binding defined at `span` holds authority when the
    /// type checking solved for it is capability-bearing.
    fn note_authority(&mut self, span: Span) {
        let bearing = self
            .typing
            .types
            .get(&span)
            .is_some_and(|ty| capability_bearing(ty, self.decls));
        if bearing {
            self.holders.insert(span);
        }
    }

    fn push(
        &mut self,
        span: Span,
        kind: Kind,
        role: Role,
        name: &str,
        ty: Option<String>,
        definition: Option<Span>,
    ) {
        self.entries.push(Entry {
            file: 0,
            span,
            kind,
            role,
            name: name.to_string(),
            ty,
            definition: definition.map(|span| Place { file: 0, span }),
            initializer: None,
            authority: false,
            scope: None,
        });
    }

    /// Drop the locals above `mark`, which are in scope up to byte `end`,
    /// and record that on their definitions.
    fn close(&mut self, mark: usize, end: usize) {
        for (_, span, _) in &self.scopes[mark..] {
            if let Some(entry) = self
                .entries
                .iter_mut()
                .rev()
                .find(|e| e.role == Role::Definition && e.span == *span)
            {
                let start = entry.initializer.map_or(span.end, |i| i.end.max(span.end));
                entry.scope = Some(Span {
                    start,
                    end: end.max(start),
                });
            }
        }
        self.scopes.truncate(mark);
    }

    fn define(&mut self, span: Span, kind: Kind, name: &str, ty: Option<String>) {
        self.push(span, kind, Role::Definition, name, ty, Some(span));
    }

    fn type_of(&self, span: Span) -> Option<String> {
        self.typing.types.get(&span).and_then(solved)
    }

    fn module(&mut self, module: &Module) {
        for item in &module.items {
            self.item(item);
        }
    }

    fn item(&mut self, item: &Item) {
        match &item.kind {
            ItemKind::Fn(f) => {
                self.define_fn(f);
                self.function(f);
            }
            ItemKind::Const(c) => {
                self.define(
                    c.name.span,
                    Kind::Const,
                    &c.name.name,
                    Some(type_text(&c.ty)),
                );
                self.type_ref(&c.ty);
                self.expr(&c.value);
            }
            ItemKind::Test(t) => self.block(&t.body),
            ItemKind::Error => {}
            ItemKind::Struct(s) => {
                self.define(s.name.span, Kind::Type, &s.name.name, None);
                let mark = self.generic_params(&s.generics);
                self.field_defs(&s.name.name, &s.fields);
                self.generics.truncate(mark);
            }
            ItemKind::Enum(e) => {
                self.define(e.name.span, Kind::Type, &e.name.name, None);
                let mark = self.generic_params(&e.generics);
                for variant in &e.variants {
                    self.define(
                        variant.name.span,
                        Kind::Variant,
                        &format!("{}.{}", e.name.name, variant.name.name),
                        None,
                    );
                    self.field_defs(
                        &format!("{}.{}", e.name.name, variant.name.name),
                        &variant.fields,
                    );
                }
                self.generics.truncate(mark);
            }
            ItemKind::Trait(t) => {
                self.define(t.name.span, Kind::Trait, &t.name.name, None);
                let mark = self.generic_params(&t.generics);
                self.self_type = Some(t.name.name.clone());
                for method in &t.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        self.define(
                            f.name.span,
                            Kind::Method,
                            &format!("{}.{}", t.name.name, f.name.name),
                            Some(fn_signature(f)),
                        );
                        self.function(f);
                    }
                }
                self.self_type = None;
                self.generics.truncate(mark);
            }
            ItemKind::Impl(i) => {
                let mark = self.generic_params(&i.generics);
                self.type_ref(&i.target);
                if let Some(trait_ref) = &i.trait_ref {
                    self.type_ref(trait_ref);
                }
                let head = type_head(&i.target);
                self.self_type.clone_from(&head);
                for method in &i.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        let name = format!("{}.{}", head.as_deref().unwrap_or(""), f.name.name);
                        self.define(f.name.span, Kind::Method, &name, Some(fn_signature(f)));
                        self.function(f);
                    }
                }
                self.self_type = None;
                self.generics.truncate(mark);
            }
            ItemKind::Use(_) => {}
        }
    }

    fn define_fn(&mut self, f: &FnDecl) {
        self.define(
            f.name.span,
            Kind::Function,
            &f.name.name,
            Some(fn_signature(f)),
        );
    }

    fn field_defs(&mut self, owner: &str, fields: &Fields) {
        let list = match fields {
            Fields::Named(list) | Fields::Positional(list) => list,
            Fields::Unit => return,
        };
        for field in list {
            if let Some(name) = &field.name {
                self.define(
                    name.span,
                    Kind::Field,
                    &format!("{owner}.{}", name.name),
                    Some(type_text(&field.ty)),
                );
            }
            self.type_ref(&field.ty);
        }
    }

    /// Define each generic parameter, and return the mark to truncate
    /// back to when the declaration ends.
    fn generic_params(&mut self, params: &[GenericParam]) -> usize {
        let mark = self.generics.len();
        for param in params {
            self.generics
                .push((param.name.name.clone(), param.name.span));
            let ty = param.is_const.then(|| {
                self.length_params.push(param.name.span);
                format!("const {}: Int", param.name.name)
            });
            self.define(param.name.span, Kind::TypeParam, &param.name.name, ty);
        }
        for param in params {
            for bound in &param.bounds {
                self.type_ref(bound);
            }
        }
        mark
    }

    fn function(&mut self, f: &FnDecl) {
        let generics = self.generic_params(&f.generics);
        let locals = self.scopes.len();
        if let Some(receiver) = &f.receiver {
            let ty = self.self_type.clone();
            self.define(receiver.span, Kind::Param, "self", ty);
            self.scopes
                .push(("self".to_string(), receiver.span, Kind::Param));
        }
        let signature = self.typing.signatures.get(&f.name.span);
        let param_types: Vec<Ty> = signature.map_or_else(Vec::new, |s| s.params.clone());
        if let (Some(receiver), Some(self_ty)) =
            (&f.receiver, signature.and_then(|s| s.self_ty.as_ref()))
        {
            if capability_bearing(self_ty, self.decls) {
                self.holders.insert(receiver.span);
            }
        }
        for (at, param) in f.params.iter().enumerate() {
            self.type_ref(&param.ty);
            self.define(
                param.name.span,
                Kind::Param,
                &param.name.name,
                Some(type_text(&param.ty)),
            );
            if param_types
                .get(at)
                .is_some_and(|ty| capability_bearing(ty, self.decls))
            {
                self.holders.insert(param.name.span);
            }
            self.scopes
                .push((param.name.name.clone(), param.name.span, Kind::Param));
        }
        if let Some(ret) = &f.return_type {
            self.type_ref(ret);
        }
        for requires in &f.requires {
            self.expr(&requires.cond);
        }
        for ensures in &f.ensures {
            let mark = self.scopes.len();
            let ty = f.return_type.as_ref().map(type_text);
            self.define(ensures.binding.span, Kind::Local, &ensures.binding.name, ty);
            self.scopes.push((
                ensures.binding.name.clone(),
                ensures.binding.span,
                Kind::Local,
            ));
            self.expr(&ensures.cond);
            self.close(mark, ensures.cond.span.end);
        }
        if let Some(body) = &f.body {
            self.block(body);
        }
        self.scopes.truncate(locals);
        self.generics.truncate(generics);
    }

    fn type_ref(&mut self, ty: &ast::Type) {
        match &ty.kind {
            TypeKind::Path { segments, args } => {
                if let Some(first) = segments.first() {
                    let generic = if segments.len() == 1 {
                        self.generics
                            .iter()
                            .rev()
                            .find(|(name, _)| *name == first.name)
                            .map(|(_, span)| *span)
                    } else {
                        None
                    };
                    if let Some(def) = generic {
                        let ty = self
                            .length_params
                            .contains(&def)
                            .then(|| format!("const {}: Int", first.name));
                        self.push(
                            first.span,
                            Kind::TypeParam,
                            Role::Reference,
                            &first.name,
                            ty,
                            Some(def),
                        );
                    } else if let Some(def) = self.globals.types.get(&first.name).copied() {
                        self.push(
                            first.span,
                            self.type_kind(&first.name),
                            Role::Reference,
                            &first.name,
                            None,
                            Some(def),
                        );
                    }
                }
                for arg in args {
                    self.type_ref(arg);
                }
            }
            TypeKind::Unit | TypeKind::Length(_) => {}
            TypeKind::LengthExpr { lhs, rhs, .. } => {
                self.type_ref(lhs);
                self.type_ref(rhs);
            }
            TypeKind::Fn {
                params,
                return_type,
                ..
            } => {
                for param in params {
                    self.type_ref(param);
                }
                if let Some(ret) = return_type {
                    self.type_ref(ret);
                }
            }
        }
    }

    fn block(&mut self, block: &Block) {
        let mark = self.scopes.len();
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let {
                    name, ty, value, ..
                } => {
                    if let Some(ty) = ty {
                        self.type_ref(ty);
                    }
                    // The initializer sees the earlier binding of the name.
                    self.expr(value);
                    let shown = self
                        .type_of(name.span)
                        .or_else(|| ty.as_ref().map(type_text));
                    self.define(name.span, Kind::Local, &name.name, shown);
                    self.note_authority(name.span);
                    if let Some(entry) = self.entries.last_mut() {
                        entry.initializer = Some(value.span);
                    }
                    self.scopes
                        .push((name.name.clone(), name.span, Kind::Local));
                }
                StmtKind::Assign { target, value } => {
                    self.expr(target);
                    self.expr(value);
                }
                StmtKind::Return(value) => {
                    if let Some(value) = value {
                        self.expr(value);
                    }
                }
                StmtKind::Break | StmtKind::Continue | StmtKind::Error { .. } => {}
                StmtKind::For {
                    binding,
                    iter,
                    body,
                } => {
                    self.expr(iter);
                    let inner = self.scopes.len();
                    let shown = self.type_of(binding.span);
                    self.define(binding.span, Kind::Local, &binding.name, shown);
                    self.note_authority(binding.span);
                    self.scopes
                        .push((binding.name.clone(), binding.span, Kind::Local));
                    self.block(body);
                    self.close(inner, body.span.end);
                }
                StmtKind::While { cond, body } => {
                    self.expr(cond);
                    self.block(body);
                }
                StmtKind::Expr(expr) => self.expr(expr),
            }
        }
        self.close(mark, block.span.end);
    }

    fn local(&self, name: &str) -> Option<(Span, Kind)> {
        self.scopes
            .iter()
            .rev()
            .find(|(n, _, _)| n == name)
            .map(|(_, span, kind)| (*span, *kind))
    }

    /// A name used as a value or a type, at `span`.
    fn name_use(&mut self, name: &str, span: Span, expr_span: Span) {
        if let Some((def, kind)) = self.local(name) {
            let ty = self.type_of(expr_span);
            self.push(span, kind, Role::Reference, name, ty, Some(def));
        } else if let Some((def, kind, sig)) = self.globals.values.get(name).cloned() {
            let ty = self.type_of(expr_span).or(sig);
            self.push(span, kind, Role::Reference, name, ty, Some(def));
        } else if let Some(def) = self.globals.types.get(name).copied() {
            self.push(
                span,
                self.type_kind(name),
                Role::Reference,
                name,
                None,
                Some(def),
            );
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Error
            | ExprKind::SinkStr { .. } => {}
            ExprKind::Str(parts) => {
                for part in parts {
                    if let StrPart::Hole { path, .. } = part {
                        if let Some(first) = path.first() {
                            self.name_use(&first.name, first.span, first.span);
                        }
                    }
                }
            }
            ExprKind::Name(ident) => self.name_use(&ident.name, ident.span, expr.span),
            ExprKind::SelfValue => {
                if let Some((def, _)) = self.local("self") {
                    let ty = self.type_of(expr.span).or_else(|| self.self_type.clone());
                    self.push(
                        expr.span,
                        Kind::Param,
                        Role::Reference,
                        "self",
                        ty,
                        Some(def),
                    );
                }
            }
            ExprKind::Field { base, name } => {
                self.expr(base);
                self.member(base, name, expr.span);
            }
            ExprKind::Call { callee, args } => {
                if matches!(&callee.kind, ExprKind::Name(name) if name.name == crate::prelude::TODO)
                {
                    self.hole(expr);
                }
                self.expr(callee);
                for arg in args {
                    self.expr(&arg.value);
                }
            }
            ExprKind::Unary { operand, .. } => self.expr(operand),
            ExprKind::Binary { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            ExprKind::Try(inner) => self.expr(inner),
            ExprKind::Range { start, end } => {
                self.expr(start);
                self.expr(end);
            }
            ExprKind::List(items) => {
                for item in items {
                    self.expr(item);
                }
            }
            ExprKind::Closure { params, body } => {
                let mark = self.scopes.len();
                for param in params {
                    if let Some(ty) = &param.ty {
                        self.type_ref(ty);
                    }
                    let shown = self
                        .type_of(param.name.span)
                        .or_else(|| param.ty.as_ref().map(type_text));
                    self.define(param.name.span, Kind::Local, &param.name.name, shown);
                    self.note_authority(param.name.span);
                    self.scopes
                        .push((param.name.name.clone(), param.name.span, Kind::Local));
                }
                self.expr(body);
                self.close(mark, body.span.end);
            }
            ExprKind::If {
                cond,
                then_block,
                else_branch,
            } => {
                self.expr(cond);
                self.block(then_block);
                if let Some(other) = else_branch {
                    self.expr(other);
                }
            }
            ExprKind::Block(block) => self.block(block),
            ExprKind::Scope {
                sched,
                handle,
                body,
            } => {
                if let Some(sched) = sched {
                    self.expr(sched);
                }
                let mark = self.scopes.len();
                self.define(handle.span, Kind::Local, &handle.name, None);
                self.scopes
                    .push((handle.name.clone(), handle.span, Kind::Local));
                self.block(body);
                self.close(mark, body.span.end);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms {
                    let mark = self.scopes.len();
                    self.pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.expr(guard);
                    }
                    self.expr(&arm.body);
                    self.close(mark, arm.span.end);
                }
            }
        }
    }

    /// `base.name`, across `span`: a variant or associated function of a
    /// type, or a field or method of a value.
    fn member(&mut self, base: &Expr, name: &ast::Ident, span: Span) {
        let ty = self.type_of(span);
        // `Type.member`: the base names a type and no value.
        let base_type = match &base.kind {
            ExprKind::Name(id) if self.local(&id.name).is_none() => {
                (!self.globals.values.contains_key(&id.name)
                    && self.globals.types.contains_key(&id.name))
                .then(|| id.name.clone())
            }
            _ => None,
        };
        if let Some(owner) = base_type {
            if let Some(def) = self
                .globals
                .variants
                .get(&(owner.clone(), name.name.clone()))
                .copied()
            {
                self.push(
                    name.span,
                    Kind::Variant,
                    Role::Reference,
                    &name.name,
                    ty,
                    Some(def),
                );
            } else if let Some((def, sig)) = self
                .globals
                .methods
                .get(&(owner.clone(), name.name.clone()))
                .cloned()
            {
                self.push(
                    name.span,
                    Kind::Method,
                    Role::Reference,
                    &format!("{owner}.{}", name.name),
                    Some(sig),
                    Some(def),
                );
            }
            return;
        }
        // `value.member`: the type of the value says which.
        let owner = self
            .typing
            .types
            .get(&base.span)
            .and_then(|t| t.head().map(str::to_string))
            .or_else(|| {
                matches!(base.kind, ExprKind::SelfValue)
                    .then(|| self.self_type.clone())
                    .flatten()
            });
        let Some(owner) = owner else { return };
        if let Some((def, field_ty)) = self
            .globals
            .fields
            .get(&(owner.clone(), name.name.clone()))
            .cloned()
        {
            self.push(
                name.span,
                Kind::Field,
                Role::Reference,
                &format!("{owner}.{}", name.name),
                ty.or(Some(field_ty)),
                Some(def),
            );
        } else if let Some((def, sig)) = self
            .globals
            .methods
            .get(&(owner.clone(), name.name.clone()))
            .cloned()
        {
            self.push(
                name.span,
                Kind::Method,
                Role::Reference,
                &format!("{owner}.{}", name.name),
                Some(sig),
                Some(def),
            );
        } else {
            let resolved = matches!(self.resolutions.get(&name.span), Some(Resolution::Field(_)));
            if resolved || ty.is_some() {
                self.push(
                    name.span,
                    Kind::Field,
                    Role::Reference,
                    &name.name,
                    ty,
                    None,
                );
            }
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Literal(_) => {}
            PatternKind::Binding(id) => {
                // A bare name may be a variant such as `None`.
                if matches!(
                    self.resolutions.get(&id.span),
                    Some(Resolution::Construct(_))
                ) {
                    self.push(
                        id.span,
                        Kind::Variant,
                        Role::Reference,
                        &id.name,
                        None,
                        None,
                    );
                } else {
                    let shown = self.type_of(id.span);
                    self.define(id.span, Kind::Local, &id.name, shown);
                    self.note_authority(id.span);
                    self.scopes.push((id.name.clone(), id.span, Kind::Local));
                }
            }
            PatternKind::Constructor { path, args } => {
                if let [owner, variant] = path.as_slice() {
                    if let Some(def) = self.globals.types.get(&owner.name).copied() {
                        self.push(
                            owner.span,
                            self.type_kind(&owner.name),
                            Role::Reference,
                            &owner.name,
                            None,
                            Some(def),
                        );
                    }
                    let def = self
                        .globals
                        .variants
                        .get(&(owner.name.clone(), variant.name.clone()))
                        .copied();
                    self.push(
                        variant.span,
                        Kind::Variant,
                        Role::Reference,
                        &variant.name,
                        None,
                        def,
                    );
                } else if let Some(variant) = path.last() {
                    self.push(
                        variant.span,
                        Kind::Variant,
                        Role::Reference,
                        &variant.name,
                        None,
                        None,
                    );
                }
                for arg in args {
                    self.pattern(&arg.pattern);
                }
            }
        }
    }
}
