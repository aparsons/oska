// SPDX-License-Identifier: Apache-2.0
//! Collecting declarations: the table of type and trait names in scope,
//! built from the prelude and then the user module.

use std::collections::HashMap;

use oska_syntax::ast::{Fields, Ident, Item, ItemKind, Module, Type};
use oska_syntax::{Diagnostic, Span};

use crate::codes;
use crate::prelude::{self, StdModule};
use crate::suggest;
use crate::ty;

/// What a type-level name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclKind {
    /// A built-in type such as `Int`.
    Primitive,
    /// A struct marked `#[capability]` in the prelude.
    Capability,
    /// A struct or enum.
    Data,
    Trait,
}

/// A type-level declaration.
#[derive(Debug, Clone)]
pub struct Decl<'a> {
    pub kind: DeclKind,
    /// The names of its generic parameters, in order.
    pub generics: Vec<&'a str>,
    /// For each generic parameter, whether it is a length parameter
    /// (`const N: Int`, ADR 0071). Empty for a declaration with none.
    pub const_params: Vec<bool>,
    /// The types of all its fields, across every variant of an enum.
    pub field_types: Vec<&'a Type>,
    /// Declared in the prelude (or built in), not in the user module.
    pub in_prelude: bool,
    /// For a trait, the associated lengths it declares (`const EK: Int`).
    pub lengths: Vec<&'a str>,
}

/// Every type and trait name in scope. Types and traits share one
/// namespace.
pub struct Decls<'a> {
    /// Each declaration, by its key: its name, or for a renamed module
    /// declaration (see `renamed`) its qualified name.
    names: HashMap<String, Decl<'a>>,
    /// The `std.*` modules the user module imports, in `use` order.
    imported: Vec<&'static StdModule>,
    /// The modules a plain `use std.x` binds to the name `x`.
    bound: Vec<&'static StdModule>,
    /// Names declared by an imported module that no brace group imports:
    /// the user module reaches them only qualified, as in `sql.Db`.
    qualified_only: HashMap<&'static str, &'static StdModule>,
    /// The names in `qualified_only` whose module the user module does not
    /// import at all: a test body needs `std.test` and what it uses
    /// (`t`, `t.approver`), but a name of them is written only after a
    /// `use`.
    needs_use: Vec<&'static str>,
    /// Names declared both by an imported module, reached only qualified,
    /// and by the user module, which owns the unqualified name. The
    /// module's declaration is keyed by its qualified name instead, as
    /// `sql.Row`, so the two never clash.
    renamed: HashMap<&'static str, String>,
}

/// The `std.*` modules that `std` itself uses, in prelude mode: the `use`
/// lines of its declarations, which no program writes.
fn std_uses(std: &StdModule) -> Vec<&'static StdModule> {
    if std.written_in_oska {
        return Vec::new();
    }
    std.module()
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Use(u) => {
                let path: Vec<&str> = u.path.iter().map(|s| s.name.as_str()).collect();
                prelude::std_module(&path.join("."))
            }
            _ => None,
        })
        .collect()
}

/// The `std.*` modules that `module` sees without a `use` of its own: the
/// ones that its tests need, which a `use` of theirs would name, and the
/// ones those use. A test body has `t`, a `TestContext`, whose fields
/// hold an `Approver` (ADR 0052).
fn implied(module: &Module, imported: &[&'static StdModule]) -> Vec<&'static StdModule> {
    let mut found: Vec<&'static StdModule> = Vec::new();
    let has_test = module
        .items
        .iter()
        .any(|item| matches!(item.kind, ItemKind::Test(_)));
    let mut queue: Vec<&'static StdModule> = imported.to_vec();
    if has_test {
        queue.extend(prelude::std_module("std.test"));
    }
    while let Some(std) = queue.pop() {
        if found.iter().any(|m| m.path == std.path) {
            continue;
        }
        found.push(std);
        queue.extend(std_uses(std));
    }
    found.retain(|m| !imported.iter().any(|i| i.path == m.path));
    found
}

/// The `std.*` modules `module` imports, the ones it binds by name, and the
/// names it imports unqualified.
#[allow(
    clippy::type_complexity,
    reason = "a one-off return of three lists, used at one call site; a named type adds nothing"
)]
fn imports(module: &Module) -> (Vec<&'static StdModule>, Vec<&'static StdModule>, Vec<&str>) {
    let mut imported: Vec<&'static StdModule> = Vec::new();
    let mut bound: Vec<&'static StdModule> = Vec::new();
    let mut unqualified: Vec<&str> = Vec::new();
    for item in &module.items {
        if let ItemKind::Use(u) = &item.kind {
            let path: Vec<&str> = u.path.iter().map(|s| s.name.as_str()).collect();
            // An unknown module is reported by name resolution.
            let Some(std) = prelude::std_module(&path.join(".")) else {
                continue;
            };
            if !imported.iter().any(|m| m.path == std.path) {
                imported.push(std);
            }
            match &u.names {
                // Only exports can be imported; others stay hidden.
                Some(names) => unqualified.extend(
                    names
                        .iter()
                        .map(|n| n.name.as_str())
                        .filter(|n| std.exports_name(n)),
                ),
                None => {
                    if !bound.iter().any(|m| m.path == std.path) {
                        bound.push(std);
                    }
                }
            }
        }
    }
    (imported, bound, unqualified)
}

impl<'a> Decls<'a> {
    /// Collect the prelude's declarations, then those of every `std.*`
    /// module `module` imports, then `module`'s, reporting any name
    /// declared twice.
    pub fn collect(module: &'a Module, diagnostics: &mut Vec<Diagnostic>) -> Self {
        let (mut imported, bound, unqualified) = imports(module);
        let implied = implied(module, &imported);
        let own: Vec<&str> = module.items.iter().filter_map(prelude::item_name).collect();
        let mut qualified_only = HashMap::new();
        let mut needs_use = Vec::new();
        let mut renamed = HashMap::new();
        for std in imported.iter().chain(&implied) {
            let hidden = implied.iter().any(|m| m.path == std.path);
            for name in std.declared() {
                if unqualified.contains(&name) {
                    continue;
                }
                if own.contains(&name) {
                    renamed.insert(name, format!("{}.{name}", std.name()));
                } else {
                    qualified_only.insert(name, *std);
                    if hidden {
                        needs_use.push(name);
                    }
                }
            }
        }
        imported.extend(implied);
        let mut decls = Decls {
            names: HashMap::new(),
            imported,
            bound,
            qualified_only,
            needs_use,
            renamed,
        };
        for name in prelude::PRIMITIVES {
            decls.names.insert(
                name.to_string(),
                Decl {
                    kind: DeclKind::Primitive,
                    generics: Vec::new(),
                    const_params: Vec::new(),
                    field_types: Vec::new(),
                    in_prelude: true,
                    lengths: Vec::new(),
                },
            );
        }
        // `Untrusted<String>` is written like a generic type but is the
        // trust flag on text (ADR 0006); lowering turns it into the flag.
        decls.names.insert(
            ty::UNTRUSTED.to_string(),
            Decl {
                kind: DeclKind::Primitive,
                generics: vec!["T"],
                const_params: Vec::new(),
                field_types: Vec::new(),
                in_prelude: true,
                lengths: Vec::new(),
            },
        );
        // `Classified<String, Confidential>` likewise is the classification
        // flag on text (ADR 0029); its second argument is a level, not a type.
        decls.names.insert(
            ty::CLASSIFIED.to_string(),
            Decl {
                kind: DeclKind::Primitive,
                generics: vec!["T", "L"],
                const_params: Vec::new(),
                field_types: Vec::new(),
                in_prelude: true,
                lengths: Vec::new(),
            },
        );
        let prelude_items = decls.prelude_items().collect::<Vec<_>>();
        for item in prelude_items {
            if let Some((name, _, decl)) = declaration(item, true) {
                let key = decls.prelude_key(name).to_string();
                decls.names.insert(key, decl);
            }
        }
        decls.declare_own(module, diagnostics);
        decls
    }

    /// Declare the module's own names, reporting any declared twice.
    fn declare_own(&mut self, module: &'a Module, diagnostics: &mut Vec<Diagnostic>) {
        // Where the module declares each name first.
        let mut first: HashMap<&str, Span> = HashMap::new();
        for item in &module.items {
            let Some((name, span, decl)) = declaration(item, false) else {
                continue;
            };
            match self.names.get(name) {
                Some(previous) => {
                    let place = if previous.in_prelude {
                        "in the prelude"
                    } else {
                        "earlier in this module"
                    };
                    let mut diagnostic = Diagnostic::new(
                        codes::DUPLICATE_NAME,
                        format!("`{name}` is already declared {place}"),
                        span,
                    );
                    if let Some(&at) = first.get(name) {
                        diagnostic = diagnostic.with_related("first defined here", at);
                    }
                    diagnostics.push(diagnostic);
                }
                None => {
                    self.names.insert(name.to_string(), decl);
                    first.insert(name, span);
                }
            }
        }
    }

    /// The prelude's items followed by those of every imported `std.*`
    /// module: everything the user module sees without declaring it.
    pub fn prelude_items(&self) -> impl Iterator<Item = &'static Item> + '_ {
        prelude::module()
            .items
            .iter()
            .chain(self.imported.iter().flat_map(|m| &m.module().items))
    }

    /// Whether the user module imports the `std.*` module `module`.
    pub fn imports(&self, module: &StdModule) -> bool {
        self.imported.iter().any(|m| m.path == module.path)
    }

    /// The imported module that declares `name` when the user module may
    /// reach it only qualified: `Db` after a plain `use std.sql`.
    pub fn qualified_only(&self, name: &str) -> Option<&'static StdModule> {
        self.qualified_only.get(name).copied()
    }

    /// The refusal of `name` written unqualified, though it is declared by
    /// `module` and the user module reaches it only another way: qualified
    /// after a plain `use`, or after a `use` it has not written.
    pub fn refuse_unqualified(&self, module: &StdModule, span: Span, name: &str) -> Diagnostic {
        if !self.needs_use.contains(&name) || !module.exports_name(name) {
            return suggest::qualify(module, span, name);
        }
        Diagnostic::new(
            codes::QUALIFIED_ONLY,
            format!(
                "`{name}` is in `{path}`: add `use {path}.{{{name}}}`, or `use {path}` and \
                 write `{prefix}.{name}`",
                path = module.path,
                prefix = module.name()
            ),
            span,
        )
    }

    /// The key of `name` as the prelude or a `std.*` module declares it:
    /// its qualified name when the user module declares the same name
    /// (see `renamed`), and `name` itself otherwise.
    pub fn prelude_key<'s>(&'s self, name: &'s str) -> &'s str {
        self.renamed.get(name).map_or(name, String::as_str)
    }

    /// The module a plain `use` binds to `name`, as `sql` for `use std.sql`.
    pub fn bound_module(&self, name: &str) -> Option<&'static StdModule> {
        self.bound.iter().copied().find(|m| m.name() == name)
    }

    /// The declared name a written path refers to, when the user module
    /// may write it: a name in scope unqualified (`Db` after
    /// `use std.sql.{Db}`), or a module's export reached through the
    /// module's name (`sql.Db`). With `see_all`, as inside the prelude and
    /// the `std` modules themselves, every declared name is in scope.
    pub fn path_name<'s>(&'s self, segments: &'s [Ident], see_all: bool) -> Option<&'s str> {
        match segments {
            [ident] if see_all => Some(self.prelude_key(&ident.name)),
            [ident] if self.qualified_only(&ident.name).is_none() => Some(ident.name.as_str()),
            [module, ident] => self
                .bound_module(&module.name)?
                .exports_name(&ident.name)
                .then(|| self.prelude_key(&ident.name)),
            _ => None,
        }
    }

    /// The declaration of `name`, whether or not the user module can
    /// write it unqualified.
    pub fn get(&self, name: &str) -> Option<&Decl<'a>> {
        self.names.get(name)
    }

    /// The declaration of `name` when the user module can write it
    /// unqualified.
    pub fn visible(&self, name: &str) -> Option<&Decl<'a>> {
        self.qualified_only(name)
            .is_none()
            .then(|| self.names.get(name))
            .flatten()
    }

    /// All names the user module can write unqualified, for "did you
    /// mean" suggestions.
    /// For each declaration with a length parameter (`const N: Int`), which
    /// of its generic parameters are lengths.
    pub fn length_positions(&self) -> HashMap<String, Vec<bool>> {
        self.names
            .iter()
            .filter(|(_, decl)| decl.const_params.iter().any(|c| *c))
            .map(|(name, decl)| (name.clone(), decl.const_params.clone()))
            .collect()
    }

    pub fn names(&self) -> impl Iterator<Item = (&str, &Decl<'a>)> + '_ {
        self.names
            .iter()
            .filter(|(name, _)| {
                self.qualified_only(name).is_none() && !self.renamed.values().any(|k| k == *name)
            })
            .map(|(name, decl)| (name.as_str(), decl))
    }
}

/// The type-level name an item declares, with the span of that name.
fn declaration(item: &Item, in_prelude: bool) -> Option<(&str, Span, Decl<'_>)> {
    let (name, generics, field_types, kind) = match &item.kind {
        ItemKind::Struct(s) => {
            let capability = item.attributes.iter().any(|a| a.name.name == "capability");
            let kind = if capability {
                DeclKind::Capability
            } else {
                DeclKind::Data
            };
            (&s.name, &s.generics, field_types(&s.fields), kind)
        }
        ItemKind::Enum(e) => {
            let types = e.variants.iter().flat_map(|v| field_types(&v.fields));
            (&e.name, &e.generics, types.collect(), DeclKind::Data)
        }
        ItemKind::Trait(t) => (&t.name, &t.generics, Vec::new(), DeclKind::Trait),
        _ => return None,
    };
    let decl = Decl {
        kind,
        generics: generics.iter().map(|g| g.name.name.as_str()).collect(),
        const_params: generics.iter().map(|g| g.is_const).collect(),
        field_types,
        in_prelude,
        lengths: match &item.kind {
            ItemKind::Trait(t) => t.lengths.iter().map(|l| l.name.name.as_str()).collect(),
            _ => Vec::new(),
        },
    };
    Some((name.name.as_str(), name.span, decl))
}

/// The types of `fields`, in order.
pub fn field_types(fields: &Fields) -> Vec<&Type> {
    match fields {
        Fields::Named(fields) | Fields::Positional(fields) => {
            fields.iter().map(|f| &f.ty).collect()
        }
        Fields::Unit => Vec::new(),
    }
}
