// SPDX-License-Identifier: Apache-2.0
//! Name resolution for the type and trait names in signatures and
//! declarations. Names in function bodies are resolved by `body.rs`.

use oska_syntax::ast::{FnDecl, GenericParam, Ident, ItemKind, Module, Type, TypeKind};
use oska_syntax::{Diagnostic, Span};

use crate::codes;
use crate::collect::{DeclKind, Decls};
use crate::prelude;
use crate::suggest;
use crate::ty;

/// `E0320` for `ty` when it is `Untrusted<T>` and `T` is neither text nor
/// `Bytes`. Trust is a flag on text and bytes only (ADR 0006), so such a type
/// means nothing; text inside a container is written
/// `List<Untrusted<String>>`. `known` says whether a name is a type in
/// scope: an unknown argument is reported as unknown instead.
pub fn untrusted_without_trust_flag(ty: &Type, known: &dyn Fn(&str) -> bool) -> Option<Diagnostic> {
    let TypeKind::Path { segments, args } = &ty.kind else {
        return None;
    };
    let ([ident], [arg]) = (segments.as_slice(), args.as_slice()) else {
        return None;
    };
    if ident.name != ty::UNTRUSTED {
        return None;
    }
    if let TypeKind::Path { segments, .. } = &arg.kind {
        match segments.as_slice() {
            [name]
                if ty::carries_trust_flag(&name.name)
                    || name.name == ty::UNTRUSTED
                    || name.name == ty::CLASSIFIED =>
            {
                return None
            }
            [name] if !known(&name.name) => return None,
            _ => {}
        }
    }
    Some(Diagnostic::new(
        codes::UNTRUSTED_WITHOUT_TRUST_FLAG,
        "`Untrusted<...>` marks text and bytes only, `Untrusted<String>` or \
         `Untrusted<Bytes>`: trust is a flag on text and bytes, and other types are \
         always trusted; for text inside a container, write it inside, as in \
         `List<Untrusted<String>>`",
        ty.span,
    ))
}

/// `E0341` for `ty` when it is `Classified<T, L>` and `T` is neither text
/// nor `Bytes`, or `L` is not one of `Public`, `Internal`, `Confidential`
/// and `Restricted`. Classification is a flag on text and bytes only (ADR
/// 0029), like trust.
fn classified_misuse(ty: &Type) -> Option<Diagnostic> {
    let TypeKind::Path { args, .. } = &ty.kind else {
        return None;
    };
    let flagged = |arg: &Type| match &arg.kind {
        TypeKind::Path { segments, .. } => match segments.as_slice() {
            [name] => {
                ty::carries_trust_flag(&name.name)
                    || name.name == ty::UNTRUSTED
                    || name.name == ty::CLASSIFIED
            }
            _ => false,
        },
        _ => false,
    };
    match args.as_slice() {
        [text, level] if flagged(text) && ty::class_written(level).is_some() => None,
        _ => Some(Diagnostic::new(
            codes::CLASSIFIED_MISUSE,
            "`Classified<...>` marks text and bytes with one of four levels, as in \
             `Classified<String, Confidential>` or `Classified<Bytes, Internal>`: \
             the levels are `Public`, `Internal`, `Confidential` and `Restricted`, and \
             other types carry no classification; for text inside a container, write \
             it inside, as in `List<Classified<String, Internal>>`",
            ty.span,
        )),
    }
}

/// What the resolver knows about names, for the length rules.
struct Kinds<'x> {
    /// Names a length parameter (`const N: Int`).
    is_const: &'x dyn Fn(&str) -> bool,
    /// Names a generic parameter that is not one.
    is_type_param: &'x dyn Fn(&str) -> bool,
    /// Whether argument `i` of the type is a length.
    const_position: &'x dyn Fn(usize) -> bool,
    /// Whether the path is an associated length, `A.EK` (ADR 0071).
    is_assoc: &'x dyn Fn(&[Ident]) -> bool,
}

fn is_length_syntax(ty: &Type) -> bool {
    matches!(ty.kind, TypeKind::Length(_) | TypeKind::LengthExpr { .. })
}

/// `E0443` for `ty` when it is an `Array` that is not `Array<T, N>` with
/// `T` a type and `N` a length, or when a length is written where the type
/// takes a type, or a type where it takes a length (ADR 0071). The length's
/// own rules are `length_misuse`.
fn array_misuse(ty: &Type, kinds: &Kinds) -> Option<Diagnostic> {
    let TypeKind::Path { segments, args } = &ty.kind else {
        return None;
    };
    let fail = |message: String| Some(Diagnostic::new(codes::ARRAY_TYPE, message, ty.span));
    if !matches!(segments.as_slice(), [only] if only.name == ty::ARRAY) {
        let misplaced = args
            .iter()
            .enumerate()
            .any(|(i, a)| is_length_syntax(a) && !(kinds.const_position)(i));
        return misplaced.then(|| {
            Diagnostic::new(
                codes::ARRAY_TYPE,
                "a number is a type argument only as the length of an `Array` or of a \
                 type with a length parameter, as in `Array<U8, 32>`; write a type here",
                ty.span,
            )
        });
    }
    let [element, length] = args.as_slice() else {
        return fail(format!(
            "`Array` takes two type arguments, a type and a length, as in \
             `Array<U8, 32>`; this has {}",
            args.len()
        ));
    };
    if is_length_syntax(element) {
        return fail(
            "the first argument of `Array` is the type of its items, as in \
             `Array<U8, 32>`; a number goes second"
                .into(),
        );
    }
    if let TypeKind::Path { segments, args } = &length.kind {
        if (kinds.is_assoc)(segments) && args.is_empty() {
            return None;
        }
        if let ([only], true) = (segments.as_slice(), args.is_empty()) {
            if (kinds.is_const)(&only.name) {
                return None;
            }
            if (kinds.is_type_param)(&only.name) {
                return fail(format!(
                    "`{0}` is a type parameter, and the length of an `Array` is an integer \
                     or a length parameter; declare it `const {0}: Int`",
                    only.name
                ));
            }
        }
        return fail(
            "the second argument of `Array` is its length, an integer, as in \
             `Array<U8, 32>`; a type cannot be the length"
                .into(),
        );
    }
    None
}

/// `E0443` for a length written as digits that is not a decimal integer
/// that fits an `Int`.
fn literal_misuse(digits: &str, span: oska_syntax::Span) -> Option<Diagnostic> {
    let plain: String = digits.chars().filter(|c| *c != '_').collect();
    let decimal = !plain.is_empty() && plain.chars().all(|c| c.is_ascii_digit());
    if !decimal {
        return Some(Diagnostic::new(
            codes::ARRAY_TYPE,
            format!(
                "the length of an `Array` is a decimal integer, as in `Array<U8, 32>`; \
                 `{digits}` is not one"
            ),
            span,
        ));
    }
    if plain.parse::<i64>().is_err() {
        return Some(Diagnostic::new(
            codes::ARRAY_TYPE,
            format!(
                "the length `{digits}` of an `Array` is too large: it must fit an `Int`, \
                 at most {}",
                i64::MAX
            ),
            span,
        ));
    }
    None
}

/// The diagnostics for a length written as arithmetic or as digits: a
/// literal that is not a decimal `Int`, and (`E0446`) anything but integers,
/// length parameters, `+` and `*` (ADR 0071).
fn length_misuse(ty: &Type, kinds: &Kinds, out: &mut Vec<Diagnostic>) {
    match &ty.kind {
        TypeKind::Length(digits) => out.extend(literal_misuse(digits, ty.span)),
        TypeKind::LengthExpr { op, lhs, rhs } => {
            if !matches!(
                op,
                oska_syntax::ast::BinaryOp::Add | oska_syntax::ast::BinaryOp::Mul
            ) {
                out.push(Diagnostic::new(
                    codes::LENGTH_EXPRESSION,
                    format!(
                        "`{}` is not allowed in a length: a length is an integer, a length \
                         parameter, or a sum or product of those, written with `+` and `*` \
                         (ADR 0071)",
                        op.text()
                    ),
                    ty.span,
                ));
            }
            length_misuse(lhs, kinds, out);
            length_misuse(rhs, kinds, out);
        }
        TypeKind::Path { segments, args } => {
            let named = args.is_empty()
                && (matches!(segments.as_slice(), [only] if (kinds.is_const)(&only.name))
                    || (kinds.is_assoc)(segments));
            if !named {
                out.push(Diagnostic::new(
                    codes::LENGTH_EXPRESSION,
                    "a length is an integer, a length parameter, or a sum or product of \
                     those, written with `+` and `*`; this is neither, so name a length \
                     parameter (`const N: Int`) or write an integer"
                        .to_string(),
                    ty.span,
                ));
            }
        }
        TypeKind::Unit | TypeKind::Fn { .. } => out.push(Diagnostic::new(
            codes::LENGTH_EXPRESSION,
            "a length is an integer, a length parameter, or a sum or product of those".to_string(),
            ty.span,
        )),
    }
}

/// `E0322` for `ty` when it is a capability with a ceiling, as
/// `HostConnect<L>`, and `L` is not one of the four levels. The ceiling is
/// written as a level and nothing else (ADR 0029).
fn ceiling_misuse(ty: &Type) -> Option<Diagnostic> {
    let TypeKind::Path { args, .. } = &ty.kind else {
        return None;
    };
    match args.as_slice() {
        [] => None,
        [level] if ty::class_written(level).is_some() => None,
        _ => Some(Diagnostic::new(
            codes::CLASSIFIED_MISUSE,
            "a ceiling is written as one of the four levels, as in \
             `HostConnect<Internal>`: `Public`, `Internal`, `Confidential` or \
             `Restricted`; leave it out for `Public`",
            ty.span,
        )),
    }
}

/// The message of `E0357`, wherever a `Secret<Float>` is written or made.
pub(crate) const SECRET_FLOAT: &str = "`Secret<Float>` is refused: float arithmetic is not \
     constant-time on common hardware (a subnormal operand is slower), so a secret \
     must not flow through it; keep the secret as a secret integer or `Secret<Bytes>`, \
     or read the value with `.expose()` where it may be public";

/// Whether `ty` is written `Secret<Float>`. Float arithmetic is not
/// constant-time on common hardware, so no secret holds one (`E0357`).
fn is_secret_float(ty: &Type) -> bool {
    let TypeKind::Path { segments, args } = &ty.kind else {
        return false;
    };
    let ([ident], [arg]) = (segments.as_slice(), args.as_slice()) else {
        return false;
    };
    let TypeKind::Path { segments, args } = &arg.kind else {
        return false;
    };
    ident.name == ty::SECRET
        && args.is_empty()
        && matches!(segments.as_slice(), [name] if name.name == ty::FLOAT)
}

/// Report every unresolved or misused type and trait name in the user
/// module `module`.
pub fn module(module: &Module, decls: &Decls, diagnostics: &mut Vec<Diagnostic>) {
    resolve(module, decls, false, diagnostics);
}

/// Report every unresolved or misused type and trait name in the prelude
/// or a `std` module, which see every declared name unqualified.
#[cfg(test)]
pub fn prelude_module(module: &Module, decls: &Decls, diagnostics: &mut Vec<Diagnostic>) {
    resolve(module, decls, true, diagnostics);
}

/// Report every unresolved or misused name in `ty`, a type written inside
/// a function body (a `let` annotation, #84), with the generic parameters
/// `generics` in scope and `Self` too when `self_in_scope`. This is the
/// resolution a signature's types get, so `E0200` and its closest-name fix
/// come from one place.
pub fn written_type(
    ty: &Type,
    decls: &Decls,
    generics: &[String],
    const_generics: &[String],
    bound_traits: Vec<(String, String)>,
    self_in_scope: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut resolver = Resolver {
        decls,
        diagnostics,
        generics: generics.to_vec(),
        const_generics: const_generics.to_vec(),
        self_in_scope,
        bound_traits,
        self_lengths: Vec::new(),
        see_all: false,
        written_args: 0,
    };
    resolver.ty(ty);
}

fn resolve(module: &Module, decls: &Decls, see_all: bool, diagnostics: &mut Vec<Diagnostic>) {
    let mut resolver = Resolver {
        decls,
        diagnostics,
        generics: Vec::new(),
        const_generics: Vec::new(),
        self_in_scope: false,
        bound_traits: Vec::new(),
        self_lengths: Vec::new(),
        see_all,
        written_args: 0,
    };
    for item in &module.items {
        match &item.kind {
            ItemKind::Fn(f) => resolver.function(f),
            ItemKind::Const(c) => resolver.ty(&c.ty),
            ItemKind::Struct(s) => {
                resolver.enter(&s.generics, false);
                for ty in crate::collect::field_types(&s.fields) {
                    resolver.ty(ty);
                }
                resolver.exit(&s.generics);
            }
            ItemKind::Enum(e) => {
                resolver.enter(&e.generics, false);
                for variant in &e.variants {
                    for ty in crate::collect::field_types(&variant.fields) {
                        resolver.ty(ty);
                    }
                }
                resolver.exit(&e.generics);
            }
            ItemKind::Trait(t) => {
                resolver.enter(&t.generics, true);
                resolver.self_lengths = t.lengths.iter().map(|l| l.name.name.clone()).collect();
                resolver.methods(&t.methods);
                resolver.self_lengths.clear();
                resolver.exit(&t.generics);
            }
            ItemKind::Impl(imp) => {
                resolver.enter(&imp.generics, false);
                if let Some(trait_ref) = &imp.trait_ref {
                    resolver.trait_ref(trait_ref);
                }
                resolver.ty(&imp.target);
                resolver.self_in_scope = true;
                if let Some(TypeKind::Path { segments, .. }) =
                    imp.trait_ref.as_ref().map(|t| &t.kind)
                {
                    if let Some(name) = decls.path_name(segments, see_all) {
                        resolver.self_lengths = decls
                            .get(name)
                            .map(|d| d.lengths.iter().map(|l| l.to_string()).collect())
                            .unwrap_or_default();
                    }
                }
                for length in &imp.lengths {
                    if let Some(value) = &length.value {
                        resolver.given_length(value);
                    }
                }
                resolver.methods(&imp.methods);
                resolver.self_lengths.clear();
                resolver.exit(&imp.generics);
            }
            ItemKind::Use(u) => resolver.use_decl(&u.path, u.names.as_deref()),
            ItemKind::Test(_) | ItemKind::Error => {}
        }
    }
}

struct Resolver<'d, 'a> {
    decls: &'d Decls<'a>,
    diagnostics: &'d mut Vec<Diagnostic>,
    /// Generic parameters in scope, innermost last.
    generics: Vec<String>,
    /// The length parameters (`const N: Int`) among `generics`.
    const_generics: Vec<String>,
    /// Inside a `trait` or `impl`, where `Self` names the type.
    self_in_scope: bool,
    /// The trait each type parameter is bound to, as `(parameter, trait)`,
    /// innermost last.
    bound_traits: Vec<(String, String)>,
    /// The associated lengths `Self` has: those of the trait being declared
    /// or implemented.
    self_lengths: Vec<String>,
    /// Resolving the prelude or a `std` module: every declared name is in
    /// scope unqualified.
    see_all: bool,
    /// How many type arguments the type being resolved is written with.
    written_args: usize,
}

/// Which namespace a name is expected in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Type,
    Trait,
}

impl Resolver<'_, '_> {
    /// Bring `generics` into scope and resolve their bounds.
    fn enter(&mut self, generics: &[GenericParam], self_in_scope: bool) {
        self.generics
            .extend(generics.iter().map(|g| g.name.name.clone()));
        self.const_generics.extend(
            generics
                .iter()
                .filter(|g| g.is_const)
                .map(|g| g.name.name.clone()),
        );
        self.self_in_scope = self_in_scope;
        for g in generics {
            for bound in &g.bounds {
                self.trait_ref(bound);
                if let TypeKind::Path { segments, .. } = &bound.kind {
                    if let Some(name) = self.decls.path_name(segments, self.see_all) {
                        self.bound_traits
                            .push((g.name.name.clone(), name.to_string()));
                    }
                }
            }
        }
    }

    fn exit(&mut self, generics: &[GenericParam]) {
        self.bound_traits
            .retain(|(param, _)| !generics.iter().any(|g| g.name.name == *param));
        self.generics.truncate(self.generics.len() - generics.len());
        let consts = generics.iter().filter(|g| g.is_const).count();
        self.const_generics
            .truncate(self.const_generics.len() - consts);
        self.self_in_scope = false;
    }

    fn methods(&mut self, methods: &[oska_syntax::ast::Item]) {
        for method in methods {
            if let ItemKind::Fn(f) = &method.kind {
                self.function(f);
            }
        }
    }

    fn function(&mut self, f: &FnDecl) {
        let self_in_scope = self.self_in_scope;
        self.enter(&f.generics, self_in_scope);
        for param in &f.params {
            self.ty(&param.ty);
        }
        if let Some(ret) = &f.return_type {
            self.ty(ret);
        }
        self.exit(&f.generics);
        self.self_in_scope = self_in_scope;
    }

    /// Resolve a type written where a type is expected.
    fn ty(&mut self, ty: &Type) {
        match &ty.kind {
            TypeKind::Unit | TypeKind::Length(_) | TypeKind::LengthExpr { .. } => {}
            TypeKind::Fn {
                params,
                return_type,
                ..
            } => {
                for param in params {
                    self.ty(param);
                }
                if let Some(ret) = return_type {
                    self.ty(ret);
                }
            }
            TypeKind::Path { segments, args } if self.is_assoc_path(segments) => {
                debug_assert!(args.is_empty());
                self.assoc_length(segments, ty.span, true);
            }
            TypeKind::Path { segments, args } => {
                self.written_args = args.len();
                self.path(segments, Expect::Type);
                let known =
                    |name: &str| self.is_type_variable(name) || self.decls.get(name).is_some();
                if let Some(diagnostic) = untrusted_without_trust_flag(ty, &known) {
                    self.diagnostics.push(diagnostic);
                }
                if is_secret_float(ty) {
                    self.diagnostics.push(Diagnostic::new(
                        codes::SECRET_FLOAT,
                        SECRET_FLOAT,
                        ty.span,
                    ));
                }
                // The level in `Classified<String, Confidential>` is a name
                // of the flag, not of a type.
                let classified = matches!(segments.as_slice(), [i] if i.name == ty::CLASSIFIED);
                // So is the ceiling in `HostConnect<Confidential>`.
                let ceiling = matches!(segments.as_slice(), [i] if ty::carries_ceiling(&i.name));
                if ceiling {
                    if let Some(diagnostic) = ceiling_misuse(ty) {
                        self.diagnostics.push(diagnostic);
                    }
                    return;
                }
                if let [only] = segments.as_slice() {
                    if args.is_empty() && self.const_generics.contains(&only.name) {
                        self.diagnostics.push(Diagnostic::new(
                            codes::ARRAY_TYPE,
                            format!(
                                "`{}` is a length parameter, not a type: it goes where a \
                                 length does, as in `Array<U8, {}>`",
                                only.name, only.name
                            ),
                            ty.span,
                        ));
                    }
                }
                if !classified {
                    self.length_arguments(ty);
                }
                for (i, arg) in
                    args.iter()
                        .enumerate()
                        .take(if classified { 1 } else { usize::MAX })
                {
                    if self.const_position(segments, i) {
                        self.length_argument(arg);
                    } else {
                        self.ty(arg);
                    }
                }
                if classified {
                    if let Some(diagnostic) = classified_misuse(ty) {
                        self.diagnostics.push(diagnostic);
                    }
                }
            }
        }
    }

    /// Resolve a type written where a trait is expected: a bound, or the
    /// trait of an `impl Trait for Type`.
    fn trait_ref(&mut self, ty: &Type) {
        match &ty.kind {
            TypeKind::Path { segments, args } => {
                self.path(segments, Expect::Trait);
                self.length_arguments(ty);
                for (i, arg) in args.iter().enumerate() {
                    if self.const_position(segments, i) {
                        self.length_argument(arg);
                    } else {
                        self.ty(arg);
                    }
                }
            }
            // The parser only produces paths in trait position.
            TypeKind::Unit
            | TypeKind::Length(_)
            | TypeKind::LengthExpr { .. }
            | TypeKind::Fn { .. } => {}
        }
    }

    fn path(&mut self, segments: &[Ident], expect: Expect) {
        let ident = match segments {
            [ident] => ident,
            [module, ident] if self.decls.bound_module(&module.name).is_some() => {
                if self.decls.path_name(segments, false).is_none() {
                    if let Some(module) = self.decls.bound_module(&module.name) {
                        self.diagnostics.push(suggest::not_exported(
                            module,
                            &ident.name,
                            ident.span,
                        ));
                    }
                    return;
                }
                ident
            }
            _ => {
                // Only a module that a plain `use` binds can qualify a name.
                let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
                    return;
                };
                let span = Span {
                    start: first.span.start,
                    end: last.span.end,
                };
                let names: Vec<&str> = segments.iter().map(|s| s.name.as_str()).collect();
                self.diagnostics.push(Diagnostic::new(
                    codes::UNKNOWN_NAME,
                    format!("unknown {} `{}`", expect.noun(), names.join(".")),
                    span,
                ));
                return;
            }
        };
        let name = ident.name.as_str();
        if segments.len() == 1 && !self.see_all && !self.is_type_variable(name) {
            if let Some(module) = self.decls.qualified_only(name) {
                self.diagnostics
                    .push(self.decls.refuse_unqualified(module, ident.span, name));
                return;
            }
        }
        let found = if segments.len() == 1 && self.is_type_variable(name) {
            Some(Expect::Type)
        } else {
            self.decls.get(name).map(|d| match d.kind {
                DeclKind::Trait => Expect::Trait,
                _ => Expect::Type,
            })
        };
        match found {
            Some(found) if found == expect => {}
            Some(found) => self.diagnostics.push(Diagnostic::new(
                codes::WRONG_NAMESPACE,
                format!("`{name}` is a {}, not a {}", found.noun(), expect.noun()),
                ident.span,
            )),
            None => self.unknown(ident, expect),
        }
    }

    /// Whether argument `i` of the type written as `segments` is a length:
    /// the second of `Array`, or a length parameter of a declaration.
    fn const_position(&self, segments: &[Ident], i: usize) -> bool {
        match self.decls.path_name(segments, self.see_all) {
            Some(name) if name == ty::ARRAY => i == 1,
            Some(name) => self
                .decls
                .get(name)
                .is_some_and(|d| d.const_params.get(i).copied().unwrap_or(false)),
            None => false,
        }
    }

    /// The length rules for the arguments of `ty`.
    fn length_arguments(&mut self, ty: &Type) {
        let TypeKind::Path { segments, args } = &ty.kind else {
            return;
        };
        let const_position = |i: usize| self.const_position(segments, i);
        let is_const = |n: &str| self.const_generics.iter().any(|g| g == n);
        let is_type_param = |n: &str| self.is_type_variable(n) && !is_const(n);
        let is_assoc = |segments: &[Ident]| self.is_assoc_path(segments);
        let kinds = Kinds {
            is_const: &is_const,
            is_type_param: &is_type_param,
            const_position: &const_position,
            is_assoc: &is_assoc,
        };
        let mut found = Vec::new();
        found.extend(array_misuse(ty, &kinds));
        for (i, arg) in args.iter().enumerate() {
            if const_position(i) {
                if let TypeKind::Path { .. } = &arg.kind {
                    // A bare name in a length position: a length parameter,
                    // or (for `Array`, reported above) not a length.
                    let array = matches!(segments.as_slice(), [only] if only.name == ty::ARRAY);
                    if !array && !is_length_syntax(arg) {
                        if let TypeKind::Path { segments: s, .. } = &arg.kind {
                            if !matches!(s.as_slice(), [only] if is_const(&only.name))
                                && !(kinds.is_assoc)(s)
                            {
                                found.push(Diagnostic::new(
                                    codes::ARRAY_TYPE,
                                    "this argument is a length: write an integer or a \
                                     length parameter, not a type"
                                        .to_string(),
                                    arg.span,
                                ));
                            }
                        }
                    }
                }
                if is_length_syntax(arg) {
                    length_misuse(arg, &kinds, &mut found);
                }
            }
        }
        self.diagnostics.extend(found);
    }

    /// An argument in a length position: a length is not resolved as a type.
    fn length_argument(&mut self, arg: &Type) {
        match &arg.kind {
            TypeKind::LengthExpr { lhs, rhs, .. } => {
                self.assoc_leaves(lhs);
                self.assoc_leaves(rhs);
                return;
            }
            TypeKind::Path { segments, args } if args.is_empty() => {
                if self.is_assoc_path(segments) {
                    self.assoc_length(segments, arg.span, false);
                    return;
                }
                if segments.len() == 1 && self.const_generics.contains(&segments[0].name) {
                    return;
                }
            }
            _ => {}
        }
        if !is_length_syntax(arg) {
            self.ty(arg);
        }
    }

    /// Check the associated lengths among the operands of a length written
    /// as a sum or product.
    fn assoc_leaves(&mut self, ty: &Type) {
        match &ty.kind {
            TypeKind::LengthExpr { lhs, rhs, .. } => {
                self.assoc_leaves(lhs);
                self.assoc_leaves(rhs);
            }
            TypeKind::Path { segments, args }
                if args.is_empty() && self.is_assoc_path(segments) =>
            {
                self.assoc_length(segments, ty.span, false);
            }
            _ => {}
        }
    }

    /// Whether `segments` is `A.EK`: a type parameter (or `Self`) and a
    /// name, the form of an associated length (ADR 0071).
    fn is_assoc_path(&self, segments: &[Ident]) -> bool {
        matches!(segments, [owner, _]
            if (self.is_type_variable(&owner.name) && !self.const_generics.contains(&owner.name))
                || (self.decls.bound_module(&owner.name).is_none()
                    && self.decls.get(&owner.name).is_some()))
    }

    /// `E0455` for the associated length `segments` when the parameter it is
    /// read from is not bound to a trait that declares the name, or `Self`
    /// is not in a trait that does. `as_type` is set where it is written as
    /// a type, not as a length.
    fn assoc_length(&mut self, segments: &[Ident], span: Span, as_type: bool) {
        let [owner, length] = segments else { return };
        if !self.is_type_variable(&owner.name) {
            self.diagnostics.push(Diagnostic::new(
                codes::ASSOCIATED_LENGTH,
                format!(
                    "`{0}.{1}` names a length of a concrete type: a length is read only \
                     through a type parameter bound to the trait, as `A.{1}` with \
                     `A: Trait`, or as `Self.{1}` in the trait (ADR 0071)",
                    owner.name, length.name
                ),
                span,
            ));
            return;
        }
        if as_type {
            self.diagnostics.push(Diagnostic::new(
                codes::ASSOCIATED_LENGTH,
                format!(
                    "`{}.{}` is a length, not a type: it goes where a length does, as in \
                     `Array<U8, {}.{}>`",
                    owner.name, length.name, owner.name, length.name
                ),
                span,
            ));
            return;
        }
        let mut declared: Vec<String> = if owner.name == ty::SELF {
            self.self_lengths.clone()
        } else {
            Vec::new()
        };
        for (param, t) in &self.bound_traits {
            if *param == owner.name {
                if let Some(d) = self.decls.get(t) {
                    declared.extend(d.lengths.iter().map(|l| l.to_string()));
                }
            }
        }
        if !declared.contains(&length.name) {
            let message = if owner.name == ty::SELF {
                format!(
                    "`Self.{0}` is not a length of this trait: `Self` has only the lengths \
                     the trait declares with `const {0}: Int`",
                    length.name
                )
            } else {
                format!(
                    "`{0}.{1}` names no length: `{0}` is bound to no trait that declares \
                     `const {1}: Int`; bound it with `{0}: Trait`",
                    owner.name, length.name
                )
            };
            self.diagnostics
                .push(Diagnostic::new(codes::ASSOCIATED_LENGTH, message, span));
        }
    }

    /// The value an impl gives a length (`const EK = A.EK + B.EK`): an
    /// integer, or a sum or product of integers and the lengths of the
    /// impl's own type parameters; anything else is `E0457`.
    fn given_length(&mut self, value: &Type) {
        match &value.kind {
            TypeKind::Length(digits) => {
                self.diagnostics.extend(literal_misuse(digits, value.span));
            }
            TypeKind::LengthExpr { op, lhs, rhs } => {
                if !matches!(
                    op,
                    oska_syntax::ast::BinaryOp::Add | oska_syntax::ast::BinaryOp::Mul
                ) {
                    self.diagnostics.push(Diagnostic::new(
                        codes::IMPL_LENGTH_VALUE,
                        format!(
                            "`{}` is not allowed in a length: an impl gives an integer, or a \
                             sum or product of integers and the lengths of its own type \
                             parameters (ADR 0071)",
                            op.text()
                        ),
                        value.span,
                    ));
                }
                self.given_length(lhs);
                self.given_length(rhs);
            }
            TypeKind::Path { segments, args }
                if args.is_empty() && self.is_assoc_path(segments) =>
            {
                self.assoc_length(segments, value.span, false);
            }
            _ => self.diagnostics.push(Diagnostic::new(
                codes::IMPL_LENGTH_VALUE,
                "an impl gives an integer, or a sum or product of integers and the lengths \
                 of its own type parameters, as in `const EK = A.EK + 32`"
                    .to_string(),
                value.span,
            )),
        }
    }

    fn is_type_variable(&self, name: &str) -> bool {
        self.generics.iter().any(|g| g == name) || (self.self_in_scope && name == ty::SELF)
    }

    /// Whether the program declares its own type or trait `name`, in any
    /// of its modules.
    fn program_declares(&self, name: &str) -> bool {
        self.decls.names().any(|(key, decl)| {
            !decl.in_prelude && !key.starts_with("pkg.std.") && key.rsplit('.').next() == Some(name)
        })
    }

    fn unknown(&mut self, ident: &Ident, expect: Expect) {
        let mut candidates: Vec<&str> = self
            .decls
            .names()
            .filter(|(_, decl)| (decl.kind == DeclKind::Trait) == (expect == Expect::Trait))
            .map(|(name, _)| name)
            .collect();
        if expect == Expect::Type {
            candidates.extend(self.generics.iter().map(String::as_str));
            if self.self_in_scope {
                candidates.push(ty::SELF);
            }
        }
        let name = &ident.name;
        let message = format!("unknown {} `{name}`", expect.noun());
        if let Some(diagnostic) =
            suggest::needs_import(codes::UNKNOWN_NAME, expect.noun(), name, ident.span)
        {
            self.diagnostics.push(diagnostic);
            return;
        }
        // A name from another language says which type was meant better
        // than the closest spelling does.
        let foreign = crate::foreign_names::type_for(name, self.written_args)
            .filter(|_| expect == Expect::Type)
            .filter(|target| {
                // `Map`, `Set` and `Deque` are declared only once the
                // program writes them, and need no `use`.
                *target == "()"
                    || !self.program_declares(target)
                        && (self.decls.get(target).is_some()
                            || prelude::PRELUDE_STD
                                .iter()
                                .any(|(_, names)| names.contains(target)))
            });
        if let Some(target) = foreign {
            self.diagnostics.push(suggest::foreign(
                codes::UNKNOWN_NAME,
                message,
                ident.span,
                target,
            ));
            return;
        }
        self.diagnostics.push(suggest::unknown(
            codes::UNKNOWN_NAME,
            message,
            name,
            ident.span,
            &candidates,
        ));
    }

    /// `use std.module` or `use std.module.{names}`: only the standard
    /// library can be imported, only modules that exist, and only names
    /// the module exports. The brace group is checked only once the module
    /// is known.
    fn use_decl(&mut self, path: &[Ident], names: Option<&[Ident]>) {
        let (Some(first), Some(last)) = (path.first(), path.last()) else {
            return;
        };
        let span = Span {
            start: first.span.start,
            end: last.span.end,
        };
        let written: Vec<&str> = path.iter().map(|s| s.name.as_str()).collect();
        let written = written.join(".");
        // A package's `use pkg.…` is resolved by linking (`link.rs`) and
        // never reaches here: this is a single file.
        if first.name == crate::link::PKG {
            self.diagnostics.push(Diagnostic::new(
                codes::PKG_OUTSIDE_PACKAGE,
                format!(
                    "`use {written}` imports a module of this package, but a single file \
                     is not a package: `pkg` paths need a directory with an `oska.toml` \
                     and its modules under `src/`"
                ),
                span,
            ));
            return;
        }
        // `std.rt` is refused as E0209 (`toolchain.rs`), not as unknown.
        if written == "std.rt" || written.starts_with("std.rt.") {
            return;
        }
        if first.name != "std" {
            self.diagnostics.push(Diagnostic::new(
                codes::USE_OUTSIDE_STD,
                format!(
                    "`use {written}` imports from outside the standard library and this \
                     package; only `std.*` and `pkg.*` modules can be imported"
                ),
                span,
            ));
            return;
        }
        let Some(module) = prelude::std_module(&written) else {
            let paths: Vec<&str> = prelude::STD_MODULES.iter().map(|m| m.path).collect();
            self.diagnostics.push(suggest::unknown(
                codes::UNKNOWN_MODULE,
                format!("unknown module `{written}`"),
                &written,
                span,
                &paths,
            ));
            return;
        };
        for name in names.unwrap_or_default() {
            if !module.exports_name(&name.name) {
                self.diagnostics
                    .push(suggest::not_exported(module, &name.name, name.span));
            }
        }
    }
}

impl Expect {
    fn noun(self) -> &'static str {
        match self {
            Expect::Type => "type",
            Expect::Trait => "trait",
        }
    }
}
