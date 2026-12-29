// SPDX-License-Identifier: Apache-2.0
//! Calls and construction: functions, methods, associated functions,
//! constructors, and variants, each instantiated as a [`Callable`] and
//! applied to its arguments, with labels, bounds, and contract purity
//! checked.

use oska_syntax::ast::{Arg, Expr, ExprKind, Ident, StrPart};
use oska_syntax::{Applicability, Diagnostic, Edit, Span};

use super::secrets::Position;
use super::{Body, Callable, Deferred, Labels, QualifiedPath};
use crate::codes;
use crate::collect::DeclKind;
use crate::infer::Mismatch;
use crate::items::{Bound, FieldsInfo, FnSig, Receiver, Shape};
use crate::program::lower::Resolution;
use crate::program::{Callee, Construct};
use crate::suggest;

use crate::ty::{self, Cap, Class, Ty};

/// `Map`, as the checker names it once the program has `std.map`.
const MAP: &str = "pkg.std.map.Map";

/// `Set`, as the checker names it once the program has `std.set`.
const SET: &str = "pkg.std.set.Set";

/// `std.embedded.asset`'s unqualified name, as `std.embedded` (a prelude
/// module, ADR 0060's "written in prelude mode") declares it: a call by
/// this bare name, once the program imports `std.embedded`, is the same
/// special case as `embedded.asset(...)`.
const EMBEDDED_ASSET_FN: &str = "asset";

impl Body<'_, '_, '_> {
    pub(super) fn call(
        &mut self,
        expr: &Expr,
        callee: &Expr,
        args: &[Arg],
        expected: Option<&Ty>,
    ) -> Ty {
        if let ExprKind::Name(ident) = &callee.kind {
            if ident.name == EMBEDDED_ASSET_FN && self.imports_embedded() {
                self.embedded_asset_arg(args);
            }
        }
        let callable = match &callee.kind {
            ExprKind::Field { base, name } => match self.qualified_path(base, name) {
                Some(QualifiedPath::Export(key)) => {
                    if name.name == EMBEDDED_ASSET_FN
                        && self
                            .module_name(base)
                            .is_some_and(|m| m.path == "std.embedded")
                    {
                        self.embedded_asset_arg(args);
                    }
                    self.item_callee(&key, name)
                }
                Some(QualifiedPath::Member(type_name)) => {
                    let used = MemberUse::Call {
                        args,
                        span: expr.span,
                    };
                    self.type_member(&type_name, name, used)
                }
                Some(QualifiedPath::Reported) => None,
                None => return self.method_call(base, name, args, expected, expr.span),
            },
            ExprKind::Name(ident) if self.local(&ident.name).is_none() => self.named_callee(ident),
            _ => {
                let ty = self.infer(callee);
                if self.in_contract {
                    // A contract reads the callee's purity from its flag
                    // (see `contract_call`): one still open is a plain `fn`
                    // from now on.
                    self.infer.settle_caps(&ty);
                }
                match self.infer.resolve(&ty) {
                    Ty::Fn {
                        cap, params, ret, ..
                    } => {
                        self.record(expr.span, Resolution::CallValue);
                        Some(Callable {
                            description: "this function".to_string(),
                            params: params.into_iter().map(|p| (None, p)).collect(),
                            ret: *ret,
                            labels: Labels::Optional,
                            obligations: Vec::new(),
                            pure: cap != Cap::Bearing,
                            receiver: None,
                            joined: None,
                            type_args: Vec::new(),
                            target: None,
                            construct: None,
                            instance: Vec::new(),
                            intrinsic: None,
                            checked_first: None,
                            map_key: None,
                        })
                    }
                    Ty::Error => None,
                    other => {
                        self.error(
                            codes::NOT_CALLABLE,
                            format!("`{other}` is not a function"),
                            callee.span,
                        );
                        None
                    }
                }
            }
        };
        match callable {
            Some(callable) => {
                if let Some(target) = &callable.target {
                    self.record(expr.span, Resolution::Call(target.clone()));
                    self.typed_args(expr.span, callable.instance.clone());
                }
                if let Some(construct) = &callable.construct {
                    self.record(expr.span, Resolution::Construct(construct.clone()));
                }
                self.apply(callable, args, expected, expr.span)
            }
            None => {
                self.infer_args(args);
                Ty::Error
            }
        }
    }

    /// `std.embedded.asset`'s one argument: a literal string, named in
    /// the build's embedded-asset manifest (`CheckOptions::embedded_assets`,
    /// ADR 0060). An argument that is not a literal string (`E0440`), or
    /// a name the build never embeds (`E0441`), is a check-time error;
    /// `apply` still type-checks the argument against `String` as usual.
    fn embedded_asset_arg(&mut self, args: &[Arg]) {
        let Some(arg) = args.first() else {
            return;
        };
        let Some(name) = literal_text(&arg.value) else {
            self.error(
                codes::EMBEDDED_ASSET_NOT_LITERAL,
                "std.embedded.asset's argument must be a literal string, checked against \
                 the build's embedded assets"
                    .to_string(),
                arg.value.span,
            );
            return;
        };
        if !self.out.embedded_assets.contains(&name) {
            self.error(
                codes::EMBEDDED_ASSET_UNKNOWN,
                format!("`{name}` is not an embedded asset: the build has no --embed flag or [[embed]] entry naming it"),
                arg.value.span,
            );
        }
    }

    /// Whether the module being checked imports `std.embedded`, so a bare
    /// `asset(...)` (after `use std.embedded.{asset}`) is the same special
    /// case as the qualified `embedded.asset(...)`.
    fn imports_embedded(&self) -> bool {
        match crate::prelude::std_module("std.embedded") {
            Some(std) => self.decls().imports(std),
            None => false,
        }
    }

    /// A bare name called: a function, a struct, or a prelude variant.
    pub(super) fn named_callee(&mut self, ident: &Ident) -> Option<Callable> {
        if !self.require_unqualified(ident) {
            return None;
        }
        self.item_callee(&ident.name, ident)
    }

    /// A function, struct, or prelude variant called, named either
    /// unqualified or as a module's export: `ident` as written, declared
    /// under `key` (see [`crate::collect::Decls::prelude_key`]).
    fn item_callee(&mut self, key: &str, ident: &Ident) -> Option<Callable> {
        let name = key;
        if let Some(sig) = self.items.fns.get(name).cloned() {
            let mut callable = self.instantiate(&sig, None, ident.span);
            callable.target = Some(target(&sig, name.to_string()));
            return Some(callable);
        }
        if let Some(info) = self.items.structs.get(name).cloned() {
            if info.sealed {
                let capability =
                    matches!(self.decls().get(name), Some(d) if d.kind == DeclKind::Capability);
                let message = if capability {
                    format!(
                        "`{name}` is a built-in capability and cannot be constructed; \
                         take it as a parameter, ultimately from `main`"
                    )
                } else {
                    format!(
                        "`{name}` has private fields and cannot be constructed outside the prelude"
                    )
                };
                self.error(codes::FORGED, message, ident.span);
                return None;
            }
            if !self.fields_visible(name, ident.span) {
                return None;
            }
            return Some(self.constructor(
                name,
                None,
                &info.generics,
                &info.fields,
                name.to_string(),
            ));
        }
        if let Some(enum_name) = self.items.bare_variants.get(name).cloned() {
            return self.variant(&enum_name, name);
        }
        if self.decls().get(name).is_some() {
            self.error(
                codes::NOT_A_VALUE,
                format!("`{name}` cannot be constructed"),
                ident.span,
            );
            return None;
        }
        self.unknown_value(ident);
        None
    }

    /// `Type.name`: a variant of an enum, or an associated function or
    /// method of the type. A method called this way takes its receiver as
    /// the first argument. A method is checked as `receiver.name(...)` is:
    /// a removed path method is refused (`E0273`), and an audited or
    /// attenuating one is recorded where it is `used`.
    pub(super) fn type_member(
        &mut self,
        type_name: &str,
        name: &Ident,
        used: MemberUse,
    ) -> Option<Callable> {
        if self.items.enums.contains_key(type_name) {
            if let Some(callable) = self.variant(type_name, &name.name) {
                return Some(callable);
            }
        }
        if matches!(self.decls().get(type_name), Some(d) if d.kind == DeclKind::Trait) {
            return self.qualified_call(type_name, name);
        }
        let (args, span) = match used {
            MemberUse::Call { args, span } => (args, span),
            MemberUse::Value(span) => (&[][..], span),
        };
        if self.removed_qualified_method(type_name, &name.name, args, span) {
            return None;
        }
        let (sig, checked_first) = self.qualified_method(type_name, &name.name, args);
        if let Some(sig) = sig {
            if !self.method_visible(&sig, type_name, name.span) {
                return None;
            }
            self.audit_call(type_name, &name.name, span);
            if sig.receiver.is_method() {
                // The receiver is the first argument; a value has none,
                // so its root is computed at runtime.
                let after_receiver = args.get(1..).unwrap_or_default();
                self.attenuation_call(type_name, &sig, after_receiver, span);
            }
            let mut callable = self.instantiate(&sig, None, name.span);
            if sig.trait_name.is_none() {
                // `Array.from_list` and `Array.from_bytes` have their bodies
                // in `std.core` (ADR 0034); the lowering adds the length.
                let core = (type_name == ty::ARRAY)
                    .then(|| crate::prelude::core_function(type_name, &name.name))
                    .flatten();
                callable.target = Some(match core {
                    Some(function) => Callee::Function(function),
                    None => target(&sig, format!("{type_name}.{}", name.name)),
                });
            }
            if sig.receiver.is_method() {
                let self_ty = sig.self_ty.clone().unwrap_or(Ty::Error);
                self.follow_held_trust(&mut callable, type_name, &self_ty);
                callable.params.insert(0, (None, self_ty));
                callable.checked_first = checked_first;
            }
            if type_name == ty::SECRET && sig.intrinsic && name.name == "new" {
                // What the secret is made of is known once the call is checked.
                self.defer(span, &callable.ret, Deferred::SecretNew);
            }
            return Some(callable);
        }
        let mut candidates = self.items.method_names(type_name);
        if let Some(info) = self.items.enums.get(type_name) {
            candidates.extend(info.variants.iter().map(|(v, _)| v.as_str()));
        }
        let message = format!("`{type_name}` has no variant or function `{}`", name.name);
        self.report_with_suggestion(codes::NO_MEMBER, message, name, &candidates);
        None
    }

    /// The method `name` of `type_name` called qualified, with `args`:
    /// its own `impl`'s first, then its traits'. When the type has one
    /// `impl` per type argument, as `Secret` does, the first argument,
    /// the receiver, chooses, so it is checked here and its type
    /// returned.
    fn qualified_method(
        &mut self,
        type_name: &str,
        name: &str,
        args: &[Arg],
    ) -> (Option<FnSig>, Option<Ty>) {
        let inherent = self.items.inherent_methods(type_name, name);
        let chosen = inherent.len() > 1 && inherent.iter().all(|s| s.receiver.is_method());
        let (true, Some(first)) = (chosen, args.first()) else {
            return (self.items.method(type_name, name).cloned(), None);
        };
        let inherent: Vec<FnSig> = inherent.into_iter().cloned().collect();
        let receiver = self.infer(&first.value);
        let resolved = self.infer.resolve(&receiver);
        let inherent: Vec<&FnSig> = inherent.iter().collect();
        let sig = choose_impl(&inherent, &resolved).or(inherent.first().copied());
        (sig.cloned(), Some(receiver))
    }

    /// `Trait.method`: the trait's method called qualified, as in
    /// `Display.to_string(x)`. The receiver is the first argument, and
    /// its type must implement the trait.
    pub(super) fn qualified_call(&mut self, trait_name: &str, name: &Ident) -> Option<Callable> {
        let info = self.items.traits.get(trait_name)?.clone();
        let Some((sig, _)) = info.methods.iter().find(|(s, _)| s.name == name.name) else {
            let candidates: Vec<&str> = info.methods.iter().map(|(s, _)| s.name.as_str()).collect();
            let message = format!("the trait `{trait_name}` has no method `{}`", name.name);
            self.report_with_suggestion(codes::NO_MEMBER, message, name, &candidates);
            return None;
        };
        let self_ty = self.infer.fresh();
        let args: Vec<Ty> = info.generics.iter().map(|_| self.infer.fresh()).collect();
        let sig = info.method_for(sig, &self_ty, &args, None);
        let mut callable = self.instantiate(&sig, None, name.span);
        callable.description = format!("`{trait_name}.{}`", name.name);
        if sig.receiver.is_method() {
            // The receiver's type may be known only once the arguments
            // are checked, so the runtime finds the impl by its tag.
            callable.target =
                self.trait_callee(&Ty::Param(ty::SELF.into()), trait_name, &name.name);
        }
        // `Self` is a type argument here, so the result follows its trust.
        self.follow_type_arg(&mut callable, self_ty.clone());
        if sig.receiver.is_method() {
            callable.params.insert(0, (None, self_ty.clone()));
        }
        callable.obligations.push((
            self_ty,
            Bound {
                param: ty::SELF.to_string(),
                trait_name: trait_name.to_string(),
                args,
            },
        ));
        Some(callable)
    }

    /// Report `name` as provided by more than one of `traits` (`E0264`).
    pub(super) fn ambiguous_method(&mut self, name: &Ident, traits: &[&FnSig]) {
        let mut names: Vec<&str> = traits
            .iter()
            .filter_map(|s| s.trait_name.as_deref())
            .collect();
        names.sort();
        let listed = names
            .iter()
            .map(|t| format!("`{t}`"))
            .collect::<Vec<_>>()
            .join(" and ");
        let example = names.first().copied().unwrap_or("Trait");
        self.error(
            codes::AMBIGUOUS_METHOD,
            format!(
                "`{}` is provided by {listed}; call it qualified, as in `{example}.{}(x)`",
                name.name, name.name
            ),
            name.span,
        );
    }

    /// The constructor of `variant` of `enum_name`, instantiated.
    pub(super) fn variant(&mut self, enum_name: &str, variant: &str) -> Option<Callable> {
        let info = self.items.enums.get(enum_name)?.clone();
        let (_, fields) = info.variants.iter().find(|(v, _)| v == variant)?;
        Some(self.constructor(
            enum_name,
            Some(variant.to_string()),
            &info.generics,
            fields,
            format!("{enum_name}.{variant}"),
        ))
    }

    /// A variant named without a call: a value when it is fieldless, and
    /// its constructor function otherwise.
    /// `span` is where it is named, for the checked program.
    pub(super) fn variant_value(&mut self, enum_name: &str, variant: &str, span: Span) -> Ty {
        match self.variant(enum_name, variant) {
            Some(callable) if callable.params.is_empty() => {
                if let Some(construct) = callable.construct {
                    self.record(span, Resolution::Construct(construct));
                }
                callable.ret
            }
            Some(callable) => {
                let what = "a constructor used as a function value".to_string();
                self.record(span, Resolution::Unsupported(what));
                callable.into_fn_type()
            }
            None => Ty::Error,
        }
    }

    /// The constructor of the struct `type_name`, or of its `variant`
    /// when it is an enum.
    pub(super) fn constructor(
        &mut self,
        type_name: &str,
        variant: Option<String>,
        generics: &[String],
        fields: &FieldsInfo,
        description: String,
    ) -> Callable {
        let subst: Vec<(String, Ty)> = generics
            .iter()
            .map(|g| (g.clone(), self.infer.fresh()))
            .collect();
        let ret = Ty::generic(type_name, subst.iter().map(|(_, t)| t.clone()).collect());
        let construct = Construct {
            ty: type_name.to_string(),
            variant,
        };
        Callable {
            description,
            params: fields.instantiate(&subst),
            ret,
            labels: match fields.shape {
                Shape::Named => Labels::Required,
                Shape::Positional | Shape::Unit => Labels::None,
            },
            obligations: Vec::new(),
            pure: true,
            receiver: None,
            joined: None,
            type_args: Vec::new(),
            target: None,
            construct: Some(construct),
            instance: Vec::new(),
            intrinsic: None,
            checked_first: None,
            map_key: None,
        }
    }

    /// Instantiate `sig`'s generics with fresh variables. `self_ty`, when
    /// given, is unified with the signature's `Self` type, which solves an
    /// impl's generics from the receiver.
    ///
    /// A `#[follows_trust]` operation also gets one fresh trust variable
    /// in place of every trusted text flag in its signature: the receiver
    /// and text arguments flow into it, so every text type in the result
    /// is untrusted when any of them is (ADR 0006).
    ///
    /// A generic callee **follows the trust of its type arguments**: when
    /// what any generic is instantiated with holds untrusted text, every
    /// text type in the result is untrusted (see [`Body::apply`]). So
    /// `fn launder<T: Display>(x: T) -> String` returns untrusted text for
    /// an untrusted `x`, however its body turned `x` into text.
    ///
    /// Each generic the module declares is an instance at `at`, checked
    /// against what the callee assumes of it (`instantiation.rs`).
    pub(super) fn instantiate(&mut self, sig: &FnSig, self_ty: Option<&Ty>, at: Span) -> Callable {
        let subst: Vec<(String, Ty)> = sig
            .generics
            .iter()
            .map(|g| (g.clone(), self.infer.fresh()))
            .collect();
        for (key, (_, ty)) in sig.generic_keys.iter().zip(&subst) {
            if let Some(key) = key {
                self.instance(*key, ty, at);
            }
        }
        let follows_type_args = !subst.is_empty() && sig.ret.has_low_text();
        let joined = (sig.follows_trust || follows_type_args).then(|| self.infer.fresh_label());
        let lower_with = |t: &Ty, whole: bool| {
            let t = t.substitute(&subst);
            match joined {
                Some(label) if whole || sig.follows_trust => t.follows(label),
                _ => t,
            }
        };
        let lower = |t: &Ty| lower_with(t, false);
        if let (Some(actual), Some(declared)) = (self_ty, &sig.self_ty) {
            self.infer.unify(actual, &lower(declared));
        }
        Callable {
            description: format!("`{}`", sig.name),
            params: sig
                .params
                .iter()
                .map(|(n, t)| (Some(n.clone()), lower(t)))
                .collect(),
            ret: lower_with(&sig.ret, true),
            labels: Labels::Optional,
            obligations: sig
                .bounds
                .iter()
                .map(|b| {
                    let ty = Ty::Param(b.param.as_str().into()).substitute(&subst);
                    let bound = Bound {
                        args: b.args.iter().map(|a| a.substitute(&subst)).collect(),
                        ..b.clone()
                    };
                    (ty, bound)
                })
                .collect(),
            pure: sig.pure,
            receiver: sig
                .self_ty
                .as_ref()
                .filter(|_| sig.receiver.is_method())
                .map(lower),
            joined,
            instance: subst.iter().map(|(_, t)| t.clone()).collect(),
            type_args: subst.into_iter().map(|(_, t)| t).collect(),
            target: None,
            construct: None,
            intrinsic: sig.intrinsic.then(|| sig.name.clone()),
            checked_first: None,
            map_key: match &sig.self_ty {
                Some(Ty::Named(n, _, _)) if n.as_str() == MAP => Some("Map"),
                Some(Ty::Named(n, _, _)) if n.as_str() == SET => Some("Set"),
                _ => None,
            },
        }
    }

    /// `at` and `set` on an array whose index is an integer literal at or
    /// past the length: a compile error (`E0239`), where a run-time index
    /// stops with `P0002` (ADR 0071). `get` returns `None` instead, so it
    /// is not checked.
    fn constant_array_index(&mut self, receiver: &Ty, method: &str, args: &[Arg]) {
        if !matches!(method, "at" | "set") {
            return;
        }
        let Some([_, len]) = receiver.args_of(ty::ARRAY, 2) else {
            return;
        };
        let len = self.infer.shallow(len);
        let (Some(len), Some(index)) = (len.length_value(), args.first()) else {
            return;
        };
        let ExprKind::Int(digits) = &index.value.kind else {
            return;
        };
        let digits: String = digits.chars().filter(|c| *c != '_').collect();
        if digits.parse::<u64>().is_ok_and(|at| at < len) {
            return;
        }
        let shown = self.infer.settled(receiver);
        let last = match len {
            0 => "the array is empty, so every index is out of range".to_string(),
            _ => format!("the last valid index is {}", len - 1),
        };
        self.error(
            codes::ARRAY_INDEX,
            format!(
                "index {digits} is out of range for `{shown}`, which has {len} item{}: {last}; \
                 use an index from 0 to {}, or give the array a longer length",
                if len == 1 { "" } else { "s" },
                len.saturating_sub(1),
            ),
            index.value.span,
        );
    }

    /// `base.name(args)`: a method call.
    pub(super) fn method_call(
        &mut self,
        base: &Expr,
        name: &Ident,
        args: &[Arg],
        expected: Option<&Ty>,
        span: Span,
    ) -> Ty {
        let receiver = self.infer(base);
        let receiver = self.infer.resolve(&receiver);
        if self.removed_path_method(&receiver, base, &name.name, args, span) {
            return Ty::Error;
        }
        if self.is_secret(&receiver) {
            // For the flow path of a method a secret lacks.
            self.refused_secrets.push((name.span, base.span));
        }
        let found = self.find_method(&receiver, name);
        let Some(sig) = found else {
            // Taken first: a call inside `args` may report its own.
            let foreign = self.foreign_call.take();
            let arg_tys = self.infer_args(args);
            if let Some((at, sig)) = foreign {
                if self.call_fits(&sig, &receiver, args, &arg_tys) {
                    if let Some(plain) = self.out.diagnostics.get_mut(at) {
                        *plain = suggest::foreign(
                            codes::NO_MEMBER,
                            plain.message.clone(),
                            name.span,
                            &sig.name,
                        );
                    }
                }
            }
            return Ty::Error;
        };
        let type_name = receiver
            .head()
            .map_or_else(|| receiver.to_string(), str::to_string);
        if !self.method_visible(&sig, &type_name, name.span) {
            self.infer_args(args);
            return Ty::Error;
        }
        match sig.receiver {
            Receiver::None => {
                self.error(
                    codes::NO_MEMBER,
                    format!(
                        "`{}` is an associated function; call it as `{type_name}.{}(...)`",
                        name.name, name.name
                    ),
                    name.span,
                );
                self.infer_args(args);
                return Ty::Error;
            }
            Receiver::VarSelf => self.require_mutable(
                base,
                codes::MUTATING_CALL_ON_LET,
                &format!("call the mutating method `{}` on", name.name),
            ),
            Receiver::Self_ | Receiver::Own => {}
        }
        self.audit_call(&type_name, &name.name, span);
        self.constant_array_index(&receiver, &name.name, args);
        self.attenuation_call(&type_name, &sig, args, span);
        self.ceiling_attenuation(&type_name, &sig, args);
        let callee = self.method_callee(&receiver, &sig, &type_name, &name.name);
        let resolution = match (callee, &sig.trait_name) {
            (Some(callee), _) if sig.receiver == Receiver::VarSelf => {
                Resolution::MutatingMethod(callee)
            }
            (Some(callee), _) => Resolution::Method(callee),
            (None, Some(trait_name)) => Resolution::Unsupported(format!(
                "a call of `{}`, a method of the generic trait `{trait_name}`,",
                name.name
            )),
            (None, None) => Resolution::Unsupported("this method call".to_string()),
        };
        self.record(span, resolution);
        let mut callable = self.instantiate(&sig, None, name.span);
        self.typed_args(span, callable.instance.clone());
        if sig.intrinsic && sig.trait_name.is_none() {
            // A sink is known by its qualified name (`sink_argument`).
            let qualified = format!("{type_name}.{}", name.name);
            if is_sink(&qualified) {
                callable.intrinsic = Some(qualified);
            }
        }
        if let Some(declared) = &callable.receiver {
            // The receiver flows into `self` like an argument, so untrusted
            // text is no receiver of a method that wants trusted text.
            self.expect(&receiver, declared, base.span);
            if sig.receiver == Receiver::VarSelf {
                // A mutating method writes `self` back into its receiver,
                // so `self` flows into the receiver too: `push` cannot add
                // a `cap fn` to a `List<fn()>`, or untrusted text to a
                // `List<String>`.
                self.expect(declared, &receiver, base.span);
            }
        }
        if sig.trait_name.is_none() && sig.intrinsic {
            if type_name == crate::builtins::DECLASSIFY {
                return self.declassify_call(&callable, args, span);
            }
            if let Some(ty) =
                self.ceiling_call(&receiver, &type_name, &name.name, &callable, args, span)
            {
                return ty;
            }
        }
        self.follow_held_trust(&mut callable, &type_name, &receiver);
        if let Ty::Param(_) = receiver {
            // A bound's method on a generic parameter: the parameter may
            // stand for untrusted text, so text in the result is untrusted.
            self.follow_type_arg(&mut callable, receiver.clone());
        }
        let ty = match sig.receiver {
            // A mutating method writes its arguments into its receiver.
            Receiver::VarSelf => {
                self.mentioning(base, |body| body.apply(callable, args, expected, span))
            }
            _ => {
                let ret = self.apply(callable, args, expected, span);
                // What a capability with a ceiling gives back, such as a
                // `Connection`, has the same ceiling.
                let ret = match self.ceiling_of(&receiver) {
                    Class::Public => ret,
                    ceiling if type_name == "HostConnect" => ret.with_ceiling(ceiling),
                    _ => ret,
                };
                let prelude = sig.trait_name.is_none() && sig.intrinsic;
                if prelude && type_name == ty::SECRET && name.name == "ct_select" {
                    self.ct_select_type(&ret, span);
                }
                ret
            }
        };
        // A result that comes from the arguments may come from the
        // receiver too.
        if let Some(inputs) = self.calls.result_sources.get_mut(&span) {
            inputs.push(base.span);
        }
        ty
    }

    /// `declass.lower(value, level)` (ADR 0029): `value` with every
    /// classification in its type replaced by the level written as the
    /// second argument. It is the one call that lowers a classification,
    /// so it is checked here, not as a generic call whose result would
    /// follow its argument.
    fn declassify_call(&mut self, callable: &Callable, args: &[Arg], span: Span) -> Ty {
        if args.len() != 2 {
            self.error(
                codes::ARGUMENT_COUNT,
                format!(
                    "{} takes 2 arguments, but {} {} given",
                    callable.description,
                    args.len(),
                    if args.len() == 1 { "was" } else { "were" },
                ),
                span,
            );
            self.infer_args(args);
            return Ty::Error;
        }
        let value = self.infer(&args[0].value);
        let value = self.infer.resolve(&value);
        let level_ty = Ty::named(crate::builtins::CLASS_LEVEL);
        let written = self.expr(&args[1].value, Some(&level_ty));
        self.expect(&written, &level_ty, args[1].value.span);
        let level = level_written(&args[1].value);
        if level.is_none() && written != Ty::Error {
            self.error(
                codes::LOWER_LEVEL_NOT_WRITTEN,
                "`lower` needs the level written out, as in `declass.lower(value, Public)`: \
                 the checker lowers the type by it",
                args[1].value.span,
            );
        }
        if value.classes().is_empty() && value != Ty::Error && !value.has_vars() {
            self.error(
                codes::LOWER_NOTHING,
                format!(
                    "`lower` takes text, bytes or a type that holds them, but this is `{value}`"
                ),
                args[0].value.span,
            );
            return Ty::Error;
        }
        let Some(level) = level else {
            return Ty::Error;
        };
        let lowered = value.map_class(&mut |_| level);
        // Lowering a classification keeps the trust of the value.
        self.calls
            .result_sources
            .insert(span, vec![args[0].value.span]);
        self.calls.lowered.insert(span);
        if let Some(generic) = callable.instance.first() {
            self.infer.unify(generic, &lowered);
        }
        lowered
    }

    /// The method `name` of the receiver's type, or of the bound that its
    /// type parameter has. `None` once an error is reported.
    fn find_method(&mut self, receiver: &Ty, name: &Ident) -> Option<FnSig> {
        match receiver {
            Ty::Named(type_name, _, _) => self.type_method(receiver, type_name, name),
            Ty::Unit | Ty::Fn { .. } => self.type_method(receiver, &receiver.to_string(), name),
            Ty::Param(p) => self.bound_method(p, name),
            Ty::Var(_) => {
                self.error(
                    codes::CANNOT_INFER,
                    format!("the type must be known before `.{}`", name.name),
                    name.span,
                );
                None
            }
            Ty::Error | Ty::Never => None,
        }
    }

    /// What a method call reaches, for the checked program.
    fn method_callee(
        &mut self,
        receiver: &Ty,
        sig: &FnSig,
        type_name: &str,
        name: &str,
    ) -> Option<Callee> {
        match &sig.trait_name {
            None => {
                // Inherent methods are only declared on the module's own
                // types (`coherence.rs`), so one on a prelude type is an
                // intrinsic.
                let qualified = format!("{type_name}.{}", name);
                let intrinsic = self.decls().get(type_name).is_none_or(|d| d.in_prelude);
                // A `List` method whose body is Oska in `std.core` (ADR
                // 0034) is a call of that function.
                let core = if intrinsic {
                    crate::prelude::core_function(type_name, name)
                } else {
                    None
                };
                Some(if let Some(function) = core {
                    Callee::Function(function)
                } else if intrinsic {
                    Callee::intrinsic(qualified)
                } else {
                    Callee::Function(qualified)
                })
            }
            Some(trait_name) => self.trait_callee(receiver, trait_name, name),
        }
    }

    /// A method of a prelude or `std` type has no body to check, so when
    /// the type holds untrusted text (see
    /// [`crate::items::Items::untrusted_holders`]), text in the result is
    /// untrusted: `IoError(message: arg).to_string()` is untrusted text.
    /// A method the module declares is checked against its signature
    /// instead.
    fn follow_held_trust(&mut self, callable: &mut Callable, type_name: &str, receiver: &Ty) {
        let prelude = self.decls().get(type_name).is_some_and(|d| d.in_prelude);
        if prelude && self.items.untrusted_holders.contains(type_name) {
            self.follow_type_arg(callable, receiver.clone());
        }
    }

    /// Let `callable`'s result follow the trust of `type_arg` as well, as
    /// a generic's instantiation does (see [`Body::instantiate`]).
    fn follow_type_arg(&mut self, callable: &mut Callable, type_arg: Ty) {
        if callable.joined.is_none() && callable.ret.has_low_text() {
            let joined = self.infer.fresh_label();
            callable.ret = callable.ret.follows(joined);
            callable.joined = Some(joined);
        }
        callable.type_args.push(type_arg);
    }

    /// The method `name` of a receiver of type `receiver`, named
    /// `type_name`: its own `impl` first, then its traits. Reports an
    /// unknown method (`E0228`).
    pub(super) fn type_method(
        &mut self,
        receiver: &Ty,
        type_name: &str,
        name: &Ident,
    ) -> Option<FnSig> {
        let inherent = self.items.inherent_methods(type_name, &name.name);
        // One `impl` per type argument, as in `impl Secret<U32>`: the
        // receiver's type arguments choose.
        let resolved = self.infer.resolve(receiver);
        if let Some(sig) = choose_impl(&inherent, &resolved) {
            return Some(sig.clone());
        }
        let found = self.items.trait_methods_named(type_name, &name.name);
        match found.as_slice() {
            [] => {
                if let Some(sig) = self.derived_hash_method(receiver, name) {
                    return Some(sig);
                }
            }
            [sig] => return Some((*sig).clone()),
            _ => {
                self.ambiguous_method(name, &found);
                return None;
            }
        }
        if self.secret_method(receiver, name) {
            return None;
        }
        if !inherent.is_empty() {
            // The method is there, on other type arguments only.
            let owners: Vec<String> = inherent
                .iter()
                .filter_map(|sig| sig.self_ty.as_ref().map(|t| format!("`{t}`")))
                .collect();
            let owners = match owners.split_last() {
                Some((last, [])) => last.clone(),
                Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
                None => String::new(),
            };
            self.error(
                codes::NO_MEMBER,
                format!(
                    "`{receiver}` has no method `{}`: `{}` is a method of {owners} only",
                    name.name, name.name
                ),
                name.span,
            );
            return None;
        }
        if name.name == "cmp" && self.infer.resolve(receiver).is_float() {
            self.error(
                codes::NO_MEMBER,
                "`Float` has no `cmp`: it is not `Ord`, because `NaN` is unordered; \
                 `total_cmp` gives a total order of floats",
                name.span,
            );
            return None;
        }
        if matches!(name.name.as_str(), "unwrap" | "expect")
            && matches!(type_name, "Option" | "Result")
        {
            self.error(
                codes::NO_MEMBER,
                format!(
                    "`{type_name}` has no `{}`: it would crash where the type does not show it; \
                     propagate the failure with `?`, give a default with `unwrap_or`, or handle \
                     each case with `match`",
                    name.name
                ),
                name.span,
            );
            return None;
        }
        let message = format!("`{receiver}` has no method `{}`", name.name);
        if let Some(sig) = self.foreign_method(receiver, type_name, name) {
            // `method_call` adds the suggestion once it has the arguments.
            self.foreign_call = Some((self.out.diagnostics.len(), sig));
            self.error(codes::NO_MEMBER, message, name.span);
            return None;
        }
        let candidates = self.items.method_names(type_name);
        self.report_with_suggestion(codes::NO_MEMBER, message, name, &candidates);
        None
    }

    /// The method of `receiver`, a type named `type_name`, that `name`
    /// means in another language, when this receiver can call it: its
    /// `impl` fits the type arguments, and their bounds hold.
    pub(super) fn foreign_method(
        &mut self,
        receiver: &Ty,
        type_name: &str,
        name: &Ident,
    ) -> Option<FnSig> {
        // The table is about the prelude's and `std`'s types only. `Map`,
        // `Set` and `Deque` are written in Oska, so their keys are their
        // module's.
        let table_name = match type_name.strip_prefix("pkg.std.") {
            Some(key) => key.rsplit('.').next().unwrap_or(key),
            None if self.decls().get(type_name).is_some_and(|d| !d.in_prelude) => return None,
            None => type_name,
        };
        let method = crate::foreign_names::method_for(table_name, &name.name)?;
        let resolved = self.infer.resolve(receiver);
        let inherent = self.items.inherent_methods(type_name, method);
        let sig = choose_impl(&inherent, &resolved).cloned()?;
        let bounds_hold = match (&sig.self_ty, &resolved) {
            (Some(Ty::Named(_, params, _)), Ty::Named(_, args, _)) => sig.bounds.iter().all(|b| {
                params
                    .iter()
                    .zip(args)
                    .filter(|(p, _)| matches!(p, Ty::Param(p) if p.as_str() == b.param.as_str()))
                    .all(|(_, arg)| self.implements(arg, &b.trait_name, &b.args))
            }),
            _ => true,
        };
        (sig.receiver.is_method() && bounds_hold).then_some(sig)
    }

    /// Whether `args`, of the types `arg_tys`, are what the method `sig`
    /// of `receiver` takes, in number and order, so that renaming the
    /// call to `sig` is all it needs.
    fn call_fits(&self, sig: &FnSig, receiver: &Ty, args: &[Arg], arg_tys: &[Ty]) -> bool {
        if args.len() != sig.params.len() {
            return false;
        }
        let mut trial = self.infer.clone();
        let subst: Vec<(String, Ty)> = sig
            .generics
            .iter()
            .map(|g| (g.clone(), trial.fresh()))
            .collect();
        if let Some(self_ty) = &sig.self_ty {
            trial.unify(receiver, &self_ty.substitute(&subst));
        }
        args.iter()
            .zip(arg_tys)
            .zip(&sig.params)
            .all(|((arg, actual), (param, ty))| {
                if arg.label.as_ref().is_some_and(|l| l.name != *param) {
                    return false;
                }
                let ty = ty.substitute(&subst);
                let expected = trial.shallow(&ty);
                match &arg.value.kind {
                    ExprKind::Closure { params, .. } => {
                        matches!(&expected, Ty::Fn { params: p, .. } if p.len() == params.len())
                    }
                    // A literal takes the parameter's width.
                    ExprKind::Int(_) => expected.is_integer() || matches!(expected, Ty::Var(_)),
                    _ => {
                        // Only a function type takes a function.
                        matches!(trial.shallow(actual), Ty::Fn { .. })
                            == matches!(expected, Ty::Fn { .. })
                            && !matches!(trial.flow(actual, &ty), Err(Mismatch::Types))
                    }
                }
            })
    }

    /// The method `name` of a value of the generic parameter `param`,
    /// which only its bounds provide. When they don't (`E0260`) and one
    /// trait has the method, the fix adds that trait as a bound.
    pub(super) fn bound_method(&mut self, param: &str, name: &Ident) -> Option<FnSig> {
        let self_ty = Ty::Param(param.into());
        let mut found: Vec<FnSig> = Vec::new();
        for bound in self.lower.bounds.iter().filter(|b| b.param == param) {
            let Some(info) = self.items.traits.get(&bound.trait_name) else {
                continue;
            };
            for (sig, _) in info.methods.iter().filter(|(s, _)| s.name == name.name) {
                if !found.iter().any(|f| f.trait_name == sig.trait_name) {
                    found.push(info.method_for(sig, &self_ty, &bound.args, None));
                }
            }
        }
        match found.as_slice() {
            [] => {}
            [sig] => return Some(sig.clone()),
            _ => {
                let found: Vec<&FnSig> = found.iter().collect();
                self.ambiguous_method(name, &found);
                return None;
            }
        }
        let mut diagnostic = Diagnostic::new(
            codes::NOT_IN_BOUNDS,
            format!("no bound of `{param}` provides a method `{}`", name.name),
            name.span,
        );
        let mut providers: Vec<&String> = self
            .items
            .traits
            .iter()
            .filter(|(_, info)| {
                info.generics.is_empty() && info.methods.iter().any(|(s, _)| s.name == name.name)
            })
            .map(|(trait_name, _)| trait_name)
            .collect();
        providers.sort();
        let site = self.lower.sites.iter().rev().find(|s| s.name == param);
        if let ([trait_name], Some(site)) = (providers.as_slice(), site) {
            let text = if site.has_bounds {
                format!(" + {trait_name}")
            } else {
                format!(": {trait_name}")
            };
            // A bound on a type parameter is authority after #149: the
            // function then reaches what its type argument can do. A fix
            // that changes authority is never `machine`.
            diagnostic = diagnostic
                .with_fix(
                    format!("add the bound `{param}: {trait_name}`"),
                    vec![Edit::insert(site.end, text)],
                )
                .applicable(Applicability::Maybe);
        }
        self.out.diagnostics.push(diagnostic);
        None
    }

    /// Check `args` against `callable`'s parameters and return its result.
    pub(super) fn apply(
        &mut self,
        callable: Callable,
        args: &[Arg],
        expected: Option<&Ty>,
        span: Span,
    ) -> Ty {
        // Let the expected result type guide the arguments first, as in
        // `let r: Result<U8, E> = Ok(200)`. A mismatch is reported later,
        // against the whole call.
        // For a `#[follows_trust]` operation the hint guides types only:
        // its result's trust comes from its arguments, so untrusted text
        // is reported where the result meets a trusted slot.
        // Read before the arguments are checked: whether the result's type
        // comes from what the call is given, not from its declaration.
        let follows = callable.ret.untrusted_names().is_empty()
            && (callable.joined.is_some()
                || callable.construct.is_some()
                || callable.ret.has_vars());
        if follows {
            let inputs = args
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    callable.construct.is_some()
                        || callable
                            .params
                            .get(*i)
                            .is_some_and(|(_, ty)| ty.untrusted_names().is_empty())
                })
                .map(|(_, arg)| arg.value.span)
                .collect();
            self.calls.result_sources.insert(span, inputs);
        }
        // Read before anything is unified with them: only the levels the
        // declaration writes are fixed here.
        let written = |ty: &Ty| {
            ty.classes()
                .into_iter()
                .filter(|class| class.level().unwrap_or(0) > 0)
                .max_by_key(|class| class.level())
        };
        let declared = super::flow_path::Declared {
            result: written(&callable.ret).unwrap_or_default(),
            args: args
                .iter()
                .zip(&callable.params)
                .filter_map(|(arg, (_, ty))| Some((arg.value.span, written(ty)?)))
                .collect(),
            secret_result: super::flow_path::names_secret(&callable.ret),
            secret_args: args
                .iter()
                .zip(&callable.params)
                .filter(|(_, (_, ty))| super::flow_path::names_secret(ty))
                .map(|(arg, _)| arg.value.span)
                .collect(),
        };
        if declared.result != Class::Public
            || !declared.args.is_empty()
            || declared.secret_result
            || !declared.secret_args.is_empty()
        {
            self.calls.declared.insert(span, declared);
        }
        if let Some(expected) = expected {
            let hint = match callable.joined {
                Some(_) => {
                    let hint = self.infer.resolve(expected);
                    self.infer.loosen(&hint)
                }
                None => expected.clone(),
            };
            self.infer.unify(&callable.ret, &hint);
        }
        if args.len() != callable.params.len() {
            let n = callable.params.len();
            self.error(
                codes::ARGUMENT_COUNT,
                format!(
                    "{} takes {n} argument{}, but {} {} given",
                    callable.description,
                    if n == 1 { "" } else { "s" },
                    args.len(),
                    if args.len() == 1 { "was" } else { "were" },
                ),
                span,
            );
        }
        let mut arg_tys = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let ty = match callable.params.get(i) {
                Some((param, ty)) => {
                    self.label(arg, param.as_deref(), callable.labels);
                    match (i, &callable.checked_first) {
                        (0, Some(first)) => self.expect(first, ty, arg.value.span),
                        _ => {
                            let position = Position::of(callable.intrinsic.as_deref(), param);
                            match callable.intrinsic.as_deref().filter(|n| is_sink(n)) {
                                Some(sink) => self.sink_argument(&arg.value, ty, sink),
                                None => self.argument(&arg.value, ty, position),
                            }
                        }
                    }
                }
                None => self.infer(&arg.value),
            };
            arg_tys.push(ty);
        }
        if self.in_contract {
            self.contract_call(&callable, &arg_tys, span);
        }
        if let Some(joined) = callable.joined {
            for ty in &callable.type_args {
                // A length (`N`, `A.EK`, `32`) is not text: it carries no
                // trust flag.
                let resolved = self.infer.resolve(ty);
                let is_length = match &resolved {
                    Ty::Param(name) => self.lower.const_generics.iter().any(|g| g == &**name),
                    other => crate::length::is_compound_ty(other) || other.length_value().is_some(),
                };
                if is_length {
                    continue;
                }
                let holders = self.items.holders();
                self.infer.join_into(ty, joined, &holders);
            }
        }
        if !callable.obligations.is_empty() {
            // Made only for a call with bounds to check (#572).
            let what = format!("calling {}", callable.description);
            for (ty, bound) in &callable.obligations {
                let key = callable
                    .map_key
                    .filter(|_| Some(ty) == callable.obligations.first().map(|(k, _)| k));
                self.require_trait(ty, &bound.trait_name, &bound.args, span, &what, key);
            }
        }
        callable.ret
    }

    /// Check an argument's label against its parameter.
    pub(super) fn label(&mut self, arg: &Arg, param: Option<&str>, labels: Labels) {
        match (&arg.label, param, labels) {
            (Some(label), Some(param), _) if label.name != param => {
                self.out.diagnostics.push(
                    Diagnostic::new(
                        codes::BAD_LABEL,
                        format!("expected the label `{param}`, found `{}`", label.name),
                        label.span,
                    )
                    .with_fix(
                        format!("replace with `{param}`"),
                        vec![Edit {
                            span: label.span,
                            replacement: param.to_string(),
                        }],
                    )
                    // The label may say what was meant better than the
                    // argument's place does: a guess.
                    .applicable(Applicability::Maybe),
                );
            }
            (Some(label), None, _) => {
                let span = Span {
                    start: label.span.start,
                    end: arg.value.span.start,
                };
                self.out.diagnostics.push(
                    Diagnostic::new(
                        codes::BAD_LABEL,
                        format!("positional arguments take no label, found `{}`", label.name),
                        label.span,
                    )
                    .with_fix("remove the label", vec![Edit::delete(span)])
                    // Applicability is the code's: `E0225`'s other fix is a guess.
                    .applicable(Applicability::Maybe),
                );
            }
            (None, Some(param), Labels::Required) => {
                self.out.diagnostics.push(
                    Diagnostic::new(
                        codes::MISSING_LABEL,
                        format!("named fields are constructed by name: write `{param}: ...`"),
                        arg.value.span,
                    )
                    .with_fix(
                        format!("label the argument `{param}`"),
                        vec![Edit::insert(arg.value.span.start, format!("{param}: "))],
                    ),
                );
            }
            _ => {}
        }
    }

    /// Check `args` of a call that has no parameters to check them
    /// against, and give their types.
    pub(super) fn infer_args(&mut self, args: &[Arg]) -> Vec<Ty> {
        args.iter()
            .map(|arg| {
                if let ExprKind::Closure { params, .. } = &arg.value.kind {
                    // Nothing says what the closure's parameters are, and the
                    // call's own error is the one to report: give them the
                    // error type, which no operation on it reports again.
                    let expected = Ty::Fn {
                        cap: self.infer.fresh_cap(),
                        scoped: false,
                        params: vec![Ty::Error; params.len()],
                        ret: Box::new(Ty::Error),
                    };
                    self.expr(&arg.value, Some(&expected))
                } else {
                    self.infer(&arg.value)
                }
            })
            .collect()
    }
}

/// How `Type.name` is used: called with `args` (the whole call at
/// `span`), or named at `span` as a function value.
#[derive(Clone, Copy)]
pub(super) enum MemberUse<'e> {
    Call { args: &'e [Arg], span: Span },
    Value(Span),
}

/// What a call to `sig`, qualified as `name`, reaches: an intrinsic for a
/// body-less prelude function, otherwise the function itself.
pub(super) fn target(sig: &FnSig, name: String) -> Callee {
    if sig.intrinsic {
        Callee::intrinsic(name)
    } else {
        Callee::Function(name)
    }
}

/// The intrinsics that write text where a person or a log can read it, and
/// so have a classification ceiling (ADR 0029): `Public` by default.
fn is_sink(intrinsic: &str) -> bool {
    matches!(
        intrinsic,
        "Stdout.println" | "Stderr.println" | "dbg" | "Model.ask"
    )
}

impl Body<'_, '_, '_> {
    /// An argument of the sink `sink`: it is refused, with `E0323`, when
    /// it holds text or bytes above the sink's ceiling, `Public`.
    fn sink_argument(&mut self, value: &Expr, param: &Ty, sink: &str) -> Ty {
        let ty = self.expr(value, Some(param));
        let settled = self.infer.settled(&ty);
        let highest = settled
            .classes()
            .into_iter()
            .max_by_key(|class| class.level().unwrap_or(0));
        if let Some(held) = highest.filter(|class| class.level().unwrap_or(0) > 0) {
            self.refused_levels.push((value.span, held));
            let name = held.name();
            let text = self
                .src
                .get(value.span.start..value.span.end)
                .unwrap_or("this value");
            self.error(
                codes::SINK_CEILING,
                format!(
                    "`{text}` is `{name}`, above `Public`, the ceiling of `{sink}`: `{sink}` \
                     accepts only `Public` text and bytes, and code cannot raise its own \
                     ceiling; print a `Public` value, such as a count or a fixed message, or \
                     leave this value out"
                ),
                value.span,
            );
            // The trust rule still applies to what is left of the type.
            let lowered = ty.map_class(&mut |_| crate::ty::Class::Public);
            self.expect(&lowered, param, value.span);
            return Ty::Error;
        }
        self.expect(&ty, param, value.span)
    }

    /// `model.restrict_classification(level)` (ADR 0029): the client's
    /// ceiling is `Public`, since code cannot raise it, so a `level` above
    /// `Public` would raise it and is `E0330`.
    fn ceiling_attenuation(&mut self, type_name: &str, sig: &FnSig, args: &[Arg]) {
        if type_name != "Model" || sig.name != "restrict_classification" {
            return;
        }
        let Some(arg) = args.first() else { return };
        let level = match &arg.value.kind {
            ExprKind::Name(name) => crate::ty::Class::named(&name.name),
            ExprKind::Field { base, name } => match &base.kind {
                ExprKind::Name(ty) if ty.name == crate::builtins::CLASS_LEVEL => {
                    crate::ty::Class::named(&name.name)
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(level) = level.filter(|level| level.level().unwrap_or(0) > 0) {
            self.error(
                codes::CEILING_RAISED,
                format!(
                    "`restrict_classification({})` would raise the ceiling of `Model` above \
                     `Public`: attenuation only lowers a ceiling, and code cannot raise its \
                     own; keep `Public`, or ask for a wider ceiling in the authority baseline",
                    level.name()
                ),
                arg.value.span,
            );
        }
    }
}

impl Callable {
    /// The function type of a callable used as a value.
    pub(super) fn into_fn_type(self) -> Ty {
        Ty::Fn {
            cap: Cap::Plain,
            scoped: false,
            params: self.params.into_iter().map(|(_, t)| t).collect(),
            ret: Box::new(self.ret),
        }
    }
}

/// The `impl`, among `inherent`, whose `Self` the type `receiver` is: the
/// one whose type arguments have the same heads, where its own are not
/// generic parameters. A receiver whose type arguments are not known yet
/// fits an only `impl`.
fn choose_impl<'s>(inherent: &[&'s FnSig], receiver: &Ty) -> Option<&'s FnSig> {
    let fits = |sig: &&FnSig, strict: bool| match &sig.self_ty {
        Some(self_ty) => same_heads(self_ty, receiver, strict),
        None => !strict,
    };
    if let Some(sig) = inherent.iter().find(|sig| fits(sig, true)) {
        return Some(sig);
    }
    match inherent {
        [sig] if fits(sig, false) => Some(sig),
        _ => None,
    }
}

/// The text of `expr`, a string literal with no interpolation hole.
fn literal_text(expr: &Expr) -> Option<String> {
    let ExprKind::Str(parts) = &expr.kind else {
        return None;
    };
    let mut text = String::new();
    for part in parts {
        match part {
            StrPart::Text { value, .. } => text.push_str(value),
            StrPart::Hole { .. } => return None,
        }
    }
    Some(text)
}

/// Whether `receiver` can be the `Self` of an `impl` for `self_ty`: their
/// type arguments have the same heads, where `self_ty`'s is not a generic
/// parameter. Unless `strict`, a type argument of `receiver` that is not
/// known yet fits any.
fn same_heads(self_ty: &Ty, receiver: &Ty, strict: bool) -> bool {
    match (self_ty, receiver) {
        (Ty::Named(a, a_args, _), Ty::Named(b, b_args, _)) => {
            a == b
                && a_args.len() == b_args.len()
                && a_args.iter().zip(b_args).all(|(a, b)| match (a, b) {
                    (Ty::Param(_), _) => true,
                    (_, Ty::Var(_) | Ty::Error | Ty::Never) => !strict,
                    _ => a.head().is_some() && a.head() == b.head(),
                })
        }
        // Not a type with arguments, as `Unit` or a function type: one
        // `impl` at most.
        _ => !strict,
    }
}

/// The classification an expression writes out: `Public`, or
/// `ClassLevel.Public`, and likewise for the other three levels.
fn level_written(expr: &Expr) -> Option<crate::ty::Class> {
    use crate::ty::Class;
    match &expr.kind {
        ExprKind::Name(name) => Class::named(&name.name),
        ExprKind::Field { base, name } => match &base.kind {
            ExprKind::Name(ty) if ty.name == crate::builtins::CLASS_LEVEL => {
                Class::named(&name.name)
            }
            _ => None,
        },
        _ => None,
    }
}
