// SPDX-License-Identifier: Apache-2.0
//! Authority: which built-in capabilities a type can reach, whether it is
//! **capability-bearing**, and the report of what each function can reach
//! through its receiver and parameters.
//!
//! [`capability_bearing`] is the one definition of capability-bearing:
//! the `cap` rule on declarations, function purity, closure capture, and
//! contract purity all use it.

use oska_syntax::ast::{FnDecl, ImplDecl, Item, ItemKind, Module, Param, Type, TypeKind};

use crate::collect::{DeclKind, Decls};
use crate::items::{Bound, ImplInfo, Items, Lower};
use crate::link::Modules;
use crate::ty::{Cap, Ty, SELF};
use crate::{FunctionAuthority, Via};

mod tools;

/// What a type can reach.
#[derive(Debug, Clone, Default)]
struct Reach {
    /// Built-in capabilities, in order of first appearance.
    capabilities: Vec<String>,
    /// Bounded type parameters, in order of first appearance: their type
    /// arguments may be capability-bearing, and the bounds give a body
    /// methods to call on them.
    generics: Vec<String>,
    /// Capability-bearing. True whenever `capabilities` or `generics` is
    /// non-empty, and also for a `cap fn`, whose capabilities are not
    /// written out.
    bearing: bool,
}

impl Reach {
    fn add(&mut self, other: Reach) {
        for capability in other.capabilities {
            if !self.capabilities.contains(&capability) {
                self.capabilities.push(capability);
            }
        }
        for generic in other.generics {
            if !self.generics.contains(&generic) {
                self.generics.push(generic);
            }
        }
        self.bearing |= other.bearing;
    }
}

/// Whether `ty` is **capability-bearing**: it contains a built-in
/// capability or a `cap fn`, through type arguments and the fields of
/// structs and enums. A generic parameter is not: a generic type is
/// capability-bearing only once instantiated. Resolve inference variables
/// first; an unsolved one is not capability-bearing.
pub fn capability_bearing(ty: &Ty, decls: &Decls) -> bool {
    reach(ty, decls, &[], &mut Vec::new()).bearing
}

/// The authority entry of a capability type: its name, and its ceiling
/// when that is above `Public` (`HostConnect<Internal>`), so that a
/// ceiling shows in the report and raising one is a widening (ADR 0029).
fn capability_entry(ty: &Ty) -> String {
    let Ty::Named(name, _, _) = ty else {
        return String::new();
    };
    match ty.ceiling() {
        Some(class) if class.level().is_some_and(|l| l > 0) => {
            format!("{name}<{}>", class.name())
        }
        _ => name.to_string(),
    }
}

/// The `std.store` types that are a line of their own in the report, by the
/// name the checker gives them in a package or in a single file, and the line
/// each shows. A type has its line because of what it is, not because of how
/// a program got it: a `History` made with `narrow` is the same line.
const STORE_LINES: [(&str, &str, &str); 5] = [
    (
        "pkg.std.store.CheckpointCapability",
        "store.CheckpointCapability",
        "CheckpointCapability",
    ),
    ("pkg.std.store.History", "store.History", "History"),
    ("pkg.std.store.Erasure", "store.Erasure", "Erasure"),
    // A store handle narrowed to a key prefix, or to appending (ADR 0081):
    // less than the `Store` it came from, so `authority_diff::covers` lets a
    // `Store` become either and never the other way round. A `Reader` needs
    // no line, it reaches `DirRead` alone.
    ("pkg.std.store.Scoped", "store.Scoped", "Scoped"),
    ("pkg.std.store.Inbox", "store.Inbox", "Inbox"),
];

/// The report line of a `std.store` type that has one of its own.
fn store_line(name: &str) -> Option<&'static str> {
    STORE_LINES
        .iter()
        .find(|(package, single, _)| name == *package || name == *single)
        .map(|(_, _, line)| *line)
}

/// Whether `name` is `std.store`'s `KeyRecovery`, the authority to replace a
/// store's checkpoint key when the signing key is lost.
fn is_key_recovery(name: &str) -> bool {
    matches!(name, "pkg.std.store.KeyRecovery" | "store.KeyRecovery")
}

/// What `ty` reaches. Type arguments are expanded, and so are the fields
/// of structs and enums, with their generics bound to the arguments. A
/// type parameter named in `bounded` reaches itself; any other reaches
/// nothing. `expanding` holds the types being expanded, so recursive types
/// end. The line of a `std.store` capability comes from its type alone (see
/// `STORE_LINES`), whatever made the value.
fn reach(ty: &Ty, decls: &Decls, bounded: &[String], expanding: &mut Vec<String>) -> Reach {
    match ty {
        Ty::Fn { cap, .. } => Reach {
            capabilities: Vec::new(),
            generics: Vec::new(),
            bearing: *cap == Cap::Bearing,
        },
        Ty::Named(name, args, _) => {
            let Some(decl) = decls.get(name) else {
                return Reach::default();
            };
            match decl.kind {
                DeclKind::Capability => Reach {
                    capabilities: vec![capability_entry(ty)],
                    generics: Vec::new(),
                    bearing: true,
                },
                DeclKind::Primitive | DeclKind::Trait => Reach::default(),
                // A store capability is its own line in the report, not the
                // directories and the key it holds (ADR 0053 for the
                // checkpoint, ADR 0056 for history, ADR 0057 for erasure): a
                // program that gains one has gained that authority, which the
                // baseline shows as a widening.
                DeclKind::Data if store_line(name).is_some() => Reach {
                    capabilities: store_line(name).map(str::to_string).into_iter().collect(),
                    generics: Vec::new(),
                    bearing: true,
                },
                // So is the recovery capability that replaces a lost key: a
                // program that gains it can move a store to a key of its own.
                DeclKind::Data if is_key_recovery(name) => Reach {
                    capabilities: vec!["KeyRecovery".to_string()],
                    generics: Vec::new(),
                    bearing: true,
                },
                DeclKind::Data => {
                    let mut total = Reach::default();
                    if !expanding.iter().any(|e| e == name) {
                        expanding.push(name.to_string());
                        let lower = Lower::in_scope(decls, decl.in_prelude)
                            .with_generic_names(&decl.generics);
                        let subst: Vec<(String, Ty)> = decl
                            .generics
                            .iter()
                            .map(|g| g.to_string())
                            .zip(args.iter().cloned())
                            .collect();
                        for field in &decl.field_types {
                            let field = lower.ty(field).substitute(&subst);
                            total.add(reach(&field, decls, bounded, expanding));
                        }
                        expanding.pop();
                    }
                    for arg in args {
                        total.add(reach(arg, decls, bounded, expanding));
                    }
                    total
                }
            }
        }
        Ty::Param(name) if bounded.iter().any(|b| b == name) => Reach {
            capabilities: Vec::new(),
            generics: vec![name.to_string()],
            bearing: true,
        },
        Ty::Unit | Ty::Param(_) | Ty::Var(_) | Ty::Never | Ty::Error => Reach::default(),
    }
}

/// One entry per function and `impl` method, in source order, named as
/// [`Modules::function_name`] names it, or [`impl_method_name`] for a
/// method.
pub fn report(
    module: &Module,
    decls: &Decls,
    items: &Items,
    modules: &Modules,
) -> Vec<FunctionAuthority> {
    entries(module, decls, items, modules, false)
}

/// As [`report`], with an entry for each trait method that has no body
/// too, named `Trait.method`: what the API reference shows for a
/// signature.
pub(crate) fn signatures(
    module: &Module,
    decls: &Decls,
    items: &Items,
    modules: &Modules,
) -> Vec<FunctionAuthority> {
    entries(module, decls, items, modules, true)
}

/// The built-in capabilities a value of `ty` reaches, in order of first
/// appearance.
pub(crate) fn capabilities_of(ty: &Ty, decls: &Decls) -> Vec<String> {
    reach(ty, decls, &[], &mut Vec::new()).capabilities
}

fn entries(
    module: &Module,
    decls: &Decls,
    items: &Items,
    modules: &Modules,
    with_signatures: bool,
) -> Vec<FunctionAuthority> {
    let mut functions = Vec::new();
    // A `std` module written in Oska is the toolchain's code: the report
    // is about the program's. Leaving it out hides no authority only
    // because such a module reaches no capability, which its own test
    // checks (`tests/std_json.rs`); one that does must not be left out.
    for item in module
        .items
        .iter()
        .filter(|i| !modules.in_std(i.span.start))
    {
        match &item.kind {
            ItemKind::Fn(f) => {
                let name = modules.function_name(item.span.start, None, &f.name.name);
                functions.push(function(name, item, f, Lower::new(decls)));
            }
            ItemKind::Impl(imp) => {
                let lower = Lower::new(decls).with_generics(&imp.generics);
                let target = lower.ty(&imp.target);
                let lower = lower.with_self(target);
                let toolset = items
                    .impls
                    .iter()
                    .find(|info| info.span == Some(item.span))
                    .is_some_and(|info| tools::is_toolset(&info.trait_name));
                for method in &imp.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        let name = impl_method_name(modules, items, item, imp, method, f);
                        let mut entry = function(name, method, f, lower.clone());
                        if toolset && f.name.name == "call" {
                            if let Some(target) = &lower.self_ty {
                                entry.toolset = Some(tools::toolset(
                                    module, decls, items, imp, f, target, &lower,
                                ));
                            }
                        }
                        functions.push(entry);
                    }
                }
            }
            ItemKind::Trait(t) => {
                // A default method is code like any other, so it is
                // reported; a method with no body is only a signature.
                // Its `Self` is bounded by the trait, as in the body
                // checker, so a receiver reaches whatever an impl's does.
                let lower = Lower::new(decls)
                    .with_generics(&t.generics)
                    .with_self(Ty::Param(SELF.into()))
                    .with_bound(Bound {
                        param: SELF.to_string(),
                        trait_name: t.name.name.clone(),
                        args: t
                            .generics
                            .iter()
                            .map(|g| Ty::Param(g.name.name.as_str().into()))
                            .collect(),
                    });
                for method in &t.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        if f.body.is_some() || with_signatures {
                            let name = modules.function_name(
                                method.span.start,
                                Some(&t.name.name),
                                &f.name.name,
                            );
                            functions.push(function(name, method, f, lower.clone()));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    functions
}

/// The name the authority report gives `method`, declared in the `impl`
/// `item`: `Type.method` for an inherent impl and `<Type as
/// Trait>.method` for `impl Trait for Type`, so that the two never share
/// a name (#123). A generic type's arguments are part of `Type`, as in
/// `<Pair<Int> as Show>.show`, so two impls of one trait for two
/// instances of it are told apart too (#265). An attenuation's `function`
/// names its method the same way.
pub(crate) fn impl_method_name(
    modules: &Modules,
    items: &Items,
    item: &Item,
    imp: &ImplDecl,
    method: &Item,
    f: &FnDecl,
) -> String {
    let target = type_name(&imp.target);
    let Some(trait_ref) = &imp.trait_ref else {
        return modules.function_name(method.span.start, Some(&target), &f.name.name);
    };
    // The impl's arguments tell two impls of one generic trait, or of one
    // trait for two instances of a generic type, apart. An impl the
    // checker could not record has only its names.
    let info = items.impls.iter().find(|info| info.span == Some(item.span));
    let trait_ref = info.map_or_else(|| type_name(trait_ref), ImplInfo::trait_ref);
    let target_args = info.map(ImplInfo::target_args).unwrap_or_default();
    modules.trait_method_name(&format!("{target}{target_args}"), &trait_ref, &f.name.name)
}

/// `lower` has the enclosing impl's generics and `Self` in scope.
fn function(name: String, item: &Item, f: &FnDecl, lower: Lower) -> FunctionAuthority {
    let decls = lower.decls();
    let lower = lower.with_generics(&f.generics);
    let bounded: Vec<String> = lower.bounds.iter().map(|b| b.param.clone()).collect();
    let mut sources: Vec<(String, Reach)> = Vec::new();
    if f.receiver.is_some() {
        let receiver = lower
            .self_ty
            .as_ref()
            .map(|ty| reach(ty, decls, &bounded, &mut Vec::new()))
            .unwrap_or_default();
        sources.push(("self".to_string(), receiver));
    }
    for param in &f.params {
        let r = reach(&lower.ty(&param.ty), decls, &bounded, &mut Vec::new());
        sources.push((param.name.name.clone(), r));
    }

    let mut total = Reach::default();
    let mut via = Vec::new();
    for (param, r) in sources {
        if r.bearing {
            via.push(Via {
                param,
                capabilities: r.capabilities.clone(),
                generics: r.generics.clone(),
            });
        }
        total.add(r);
    }
    FunctionAuthority {
        name,
        public: item.is_public(),
        authority: total.capabilities,
        via,
        pure: !total.bearing,
        toolset: None,
        package: None,
    }
}

/// The parameters of `f` (not its receiver) that are capability-bearing,
/// as the authority report lists them in `via`. `lower` has the
/// enclosing impl's generics and `Self` in scope.
pub(crate) fn bearing_params<'f>(f: &'f FnDecl, lower: Lower) -> Vec<&'f Param> {
    let decls = lower.decls();
    let lower = lower.with_generics(&f.generics);
    let bounded: Vec<String> = lower.bounds.iter().map(|b| b.param.clone()).collect();
    f.params
        .iter()
        .filter(|param| reach(&lower.ty(&param.ty), decls, &bounded, &mut Vec::new()).bearing)
        .collect()
}

/// Whether the field type `ty`, written in a declaration whose generics
/// `lower` has in scope, is capability-bearing: as
/// [`capability_bearing`], except that a type parameter with a bound is,
/// as ADR 0002 says.
pub(crate) fn bearing_field(ty: &Type, lower: &Lower) -> bool {
    let bounded: Vec<String> = lower.bounds.iter().map(|b| b.param.clone()).collect();
    reach(&lower.ty(ty), lower.decls(), &bounded, &mut Vec::new()).bearing
}

/// The last segment of a type's path, such as `Logger` for
/// `Logger<T>`.
pub(crate) fn type_name(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Path { segments, .. } => {
            segments.last().map(|s| s.name.clone()).unwrap_or_default()
        }
        TypeKind::Unit => "()".to_string(),
        TypeKind::Length(digits) => digits.clone(),
        TypeKind::LengthExpr { .. } => crate::position::type_text(ty),
        TypeKind::Fn { .. } => "fn".to_string(),
    }
}
