// SPDX-License-Identifier: Apache-2.0
//! What a **type** is: its definition, its fields or variants, its methods
//! and traits, whether it is a capability, and how trust and
//! classification flow through it (spec #1389, ticket #1408).
//! `oskac explain-type <Type>` prints it. It is separate from `oskac
//! explain <code>`, which explains a diagnostic code.
//!
//! The query reads the declarations the checker already parses: the
//! prelude, the `std` modules and the program's own modules. It adds no
//! pass. It works on a program that has errors, for the modules that
//! parse. A name that is no type gives the closest names.
//!
//! A bare name is looked up in the program first (a type of the program
//! wins over a toolchain type of the same name, ADR 0052), then the
//! prelude, then the built-in primitives, then the `std` modules. A name
//! written with its module (`std.sql.Db`, `pkg.main.Item`) picks that
//! module's. Every list is in source order, and nothing depends on the
//! clock, so two runs on the same files print the same bytes.
//! `docs/checker.md` documents the shape.

use oska_syntax::ast::{Fields, Item, ItemKind, Module};
use oska_syntax::Span;

use crate::api::{self, PRELUDE};
use crate::authority;
use crate::builtins;
use crate::collect::Decls;
use crate::context::{optional, quoted, span_json, strings};
use crate::prelude;
use crate::ty::{Label, Ty};
use crate::{CheckReport, Package};

/// How many close names a query that finds no type gives.
const SUGGESTIONS: usize = 5;

/// Why no description could be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeError {
    /// No type has the name asked for.
    UnknownType {
        name: String,
        /// The names closest to it, nearest first.
        suggestions: Vec<String>,
    },
    /// Several modules declare a type of the name, and none is the
    /// program's or the prelude's.
    Ambiguous { name: String, matches: Vec<String> },
}

impl TypeError {
    /// The message, one line.
    pub fn message(&self) -> String {
        match self {
            TypeError::UnknownType { name, suggestions } => {
                if suggestions.is_empty() {
                    format!("no type `{name}`")
                } else {
                    let list: Vec<String> = suggestions.iter().map(|s| format!("`{s}`")).collect();
                    format!("no type `{name}`; did you mean {}?", list.join(", "))
                }
            }
            TypeError::Ambiguous { name, matches } => {
                format!(
                    "`{name}` names more than one type: {}; write the module, as `{}`",
                    matches.join(", "),
                    matches.first().map_or("", String::as_str)
                )
            }
        }
    }

    /// The error as one JSON object, `{"ok":false,"error":...}`, with the
    /// names the author may have meant.
    pub fn to_json(&self) -> String {
        let (error, extra) = match self {
            TypeError::UnknownType { suggestions, .. } => (
                "unknown_type",
                format!(",\"suggestions\":{}", strings(suggestions)),
            ),
            TypeError::Ambiguous { matches, .. } => {
                ("ambiguous_type", format!(",\"types\":{}", strings(matches)))
            }
        };
        format!(
            "{{\"ok\":false,\"error\":\"{error}\",\"message\":{}{extra}}}\n",
            quoted(&self.message())
        )
    }
}

/// A field of a struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldInfo {
    /// `None` for a positional field.
    pub name: Option<String>,
    pub ty: String,
    pub public: bool,
}

/// A variant of an enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantInfo {
    pub name: String,
    /// The fields as written, `(T)` or `{ radius: Int }`; none for a unit
    /// variant.
    pub fields: Option<String>,
}

/// A method of the type, or of the trait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodInfo {
    pub name: String,
    pub signature: String,
    /// The type the `impl` is written on, as written, `Secret<U8>` for a
    /// method of `impl Secret<U8>`; the trait's own name for a trait's
    /// method.
    pub on: String,
    pub public: bool,
}

/// A trait the type implements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraitImpl {
    /// The trait as written, `From<String>`.
    pub name: String,
    /// The whole line, `impl From<String> for Id`.
    pub declaration: String,
}

/// Whether the type is a capability, and what authority a value holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityInfo {
    pub is_capability: bool,
    /// A built-in capability, one the toolchain makes: only `main` can be
    /// given one.
    pub builtin: bool,
    /// The built-in capabilities a value of the type holds, in the
    /// authority report's order.
    pub holds: Vec<String>,
}

/// How a flag (trust or classification) flows through the type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flow {
    /// The type itself carries the flag: only `String` and `Bytes` do.
    pub carries: bool,
    /// Where the flag of a held value shows: the fields, variants and type
    /// arguments of the type that hold a flagged type.
    pub through: Vec<String>,
    pub note: String,
}

/// Everything the query finds about one type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeInfo {
    /// The type's own name, without its module.
    pub name: String,
    /// `user`, `prelude`, `builtin` or `std`.
    pub origin: &'static str,
    /// `pkg.<module>` for the program's, `prelude`, `builtin`, or the
    /// `std` module's path.
    pub module: String,
    /// The file, for a type of the program.
    pub path: Option<String>,
    /// The whole declaration, for a type of the program.
    pub span: Option<Span>,
    /// `struct`, `enum`, `trait`, `capability`, `primitive` or `marker`.
    pub kind: &'static str,
    pub definition: String,
    pub description: String,
    pub generics: Vec<String>,
    pub fields: Vec<FieldInfo>,
    pub variants: Vec<VariantInfo>,
    pub methods: Vec<MethodInfo>,
    pub traits: Vec<TraitImpl>,
    /// For a trait, the types that implement it.
    pub implemented_by: Vec<String>,
    pub capability: CapabilityInfo,
    pub trust: Flow,
    pub classification: Flow,
    /// Whether the type carries a classification ceiling, as
    /// `HostConnect<Confidential>` does.
    pub ceiling: bool,
    /// How many diagnostics the program has.
    pub errors: usize,
}

/// A type the checker builds in, which no source declares.
struct Builtin {
    name: &'static str,
    kind: &'static str,
    definition: &'static str,
    description: &'static str,
}

const BUILTINS: &[Builtin] = &[
    Builtin {
        name: "Int",
        kind: "primitive",
        definition: "Int",
        description: "The default integer, a signed 64-bit value that stops the program on overflow.",
    },
    Builtin {
        name: "I8",
        kind: "primitive",
        definition: "I8",
        description: "A signed 8-bit integer.",
    },
    Builtin {
        name: "I16",
        kind: "primitive",
        definition: "I16",
        description: "A signed 16-bit integer.",
    },
    Builtin {
        name: "I32",
        kind: "primitive",
        definition: "I32",
        description: "A signed 32-bit integer.",
    },
    Builtin {
        name: "I64",
        kind: "primitive",
        definition: "I64",
        description: "A signed 64-bit integer.",
    },
    Builtin {
        name: "U8",
        kind: "primitive",
        definition: "U8",
        description: "An unsigned 8-bit integer.",
    },
    Builtin {
        name: "U16",
        kind: "primitive",
        definition: "U16",
        description: "An unsigned 16-bit integer.",
    },
    Builtin {
        name: "U32",
        kind: "primitive",
        definition: "U32",
        description: "An unsigned 32-bit integer.",
    },
    Builtin {
        name: "U64",
        kind: "primitive",
        definition: "U64",
        description: "An unsigned 64-bit integer.",
    },
    Builtin {
        name: "Float",
        kind: "primitive",
        definition: "Float",
        description: "An IEEE 754 binary64 number.",
    },
    Builtin {
        name: "Bool",
        kind: "primitive",
        definition: "Bool",
        description: "`true` or `false`.",
    },
    Builtin {
        name: "String",
        kind: "primitive",
        definition: "String",
        description: "Text. A `String` is trusted text; `Untrusted<String>` is untrusted text.",
    },
    Builtin {
        name: "Untrusted",
        kind: "marker",
        definition: "Untrusted<T>",
        description: "Marks a `String` or `Bytes` as coming from outside the program. It is written syntax for the flag, not a generic type.",
    },
    Builtin {
        name: "Classified",
        kind: "marker",
        definition: "Classified<T, Level>",
        description: "Marks a `String` or `Bytes` with a classification, `Public`, `Internal`, `Confidential` or `Restricted`. It is written syntax for the flag, not a generic type.",
    },
];

/// Where a declaration is written.
struct Source<'a> {
    origin: &'static str,
    label: String,
    path: Option<&'a str>,
    src: &'a str,
    module: &'a Module,
}

/// A struct, enum or trait declaration.
struct Def<'a> {
    source: usize,
    item: &'a Item,
    name: &'a str,
}

/// The declaration a name resolves to.
enum Found<'a> {
    Def(&'a Def<'a>),
    Builtin(&'static Builtin),
}

/// The description of the type `name`, in the program `package` whose
/// check is `report`.
pub fn explain_type(
    package: &Package,
    report: &CheckReport,
    name: &str,
) -> Result<TypeInfo, TypeError> {
    explain(package, report.diagnostics.len(), name)
}

/// [`explain_type`] for a program that was not checked, as one that has
/// no package: only the toolchain's types, and no errors.
pub fn explain_toolchain_type(name: &str) -> Result<TypeInfo, TypeError> {
    explain(&Package::default(), 0, name)
}

fn explain(package: &Package, errors: usize, name: &str) -> Result<TypeInfo, TypeError> {
    // The program's modules that parse; the checker reports the rest.
    let parsed: Vec<Option<Module>> = package
        .modules
        .iter()
        .map(|m| oska_syntax::parse_module(&m.source).ok())
        .collect();
    let mut sources: Vec<Source<'_>> = Vec::new();
    for (module, parsed) in package.modules.iter().zip(&parsed) {
        if let Some(ast) = parsed {
            sources.push(Source {
                origin: "user",
                label: format!("pkg.{}", module.module),
                path: Some(module.path.as_str()),
                src: &module.source,
                module: ast,
            });
        }
    }
    let user_count = sources.len();
    sources.push(Source {
        origin: "prelude",
        label: PRELUDE.to_string(),
        path: None,
        src: prelude::SOURCE,
        module: prelude::module(),
    });
    for path in api::MODULES.iter().filter(|p| **p != PRELUDE) {
        if let Some(std) = prelude::std_module(path) {
            sources.push(Source {
                origin: "std",
                label: (*path).to_string(),
                path: None,
                src: std.source,
                module: std.module(),
            });
        }
    }
    let defs = definitions(&sources);

    let found = resolve(&sources, &defs, name)?;
    let mut info = match found {
        Found::Def(def) => describe_def(&sources, user_count, def),
        Found::Builtin(builtin) => describe_builtin(&sources, builtin),
    };
    info.errors = errors;
    Ok(info)
}

/// Every struct, enum and trait of every source. The toolchain's are only
/// the `pub` ones, as the API reference lists.
fn definitions<'a>(sources: &[Source<'a>]) -> Vec<Def<'a>> {
    let mut out = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        for item in &source.module.items {
            let name = match &item.kind {
                ItemKind::Struct(s) => s.name.name.as_str(),
                ItemKind::Enum(e) => e.name.name.as_str(),
                ItemKind::Trait(t) => t.name.name.as_str(),
                _ => continue,
            };
            if source.origin == "user" || item.is_public() {
                out.push(Def {
                    source: index,
                    item,
                    name,
                });
            }
        }
    }
    out
}

/// The declaration `name` asks for.
fn resolve<'a>(
    sources: &[Source<'_>],
    defs: &'a [Def<'a>],
    name: &str,
) -> Result<Found<'a>, TypeError> {
    let (qualifier, base) = match name.rfind('.') {
        Some(at) => (Some(&name[..at]), &name[at + 1..]),
        None => (None, name),
    };
    let wanted = |label: &str| match qualifier {
        None => true,
        Some(q) => label == q || label.strip_prefix("std.") == Some(q),
    };
    let mut matches: Vec<(u8, String, Found<'a>)> = Vec::new();
    for def in defs.iter().filter(|d| d.name == base) {
        let source = &sources[def.source];
        if wanted(&source.label) {
            let tier = match source.origin {
                "user" => 0,
                "prelude" => 1,
                _ => 3,
            };
            matches.push((
                tier,
                format!("{}.{}", source.label, def.name),
                Found::Def(def),
            ));
        }
    }
    for builtin in BUILTINS.iter().filter(|b| b.name == base) {
        if wanted("builtin") {
            matches.push((
                2,
                format!("builtin.{}", builtin.name),
                Found::Builtin(builtin),
            ));
        }
    }
    if let Some(best) = matches.iter().map(|m| m.0).min() {
        let mut in_tier: Vec<(String, Found<'a>)> = matches
            .into_iter()
            .filter(|m| m.0 == best)
            .map(|m| (m.1, m.2))
            .collect();
        if in_tier.len() == 1 {
            if let Some((_, found)) = in_tier.pop() {
                return Ok(found);
            }
        }
        return Err(TypeError::Ambiguous {
            name: name.to_string(),
            matches: in_tier.into_iter().map(|m| m.0).collect(),
        });
    }
    // No type: the closest names, over every type there is.
    let mut known: Vec<&str> = defs.iter().map(|d| d.name).collect();
    known.extend(BUILTINS.iter().map(|b| b.name));
    known.sort_unstable();
    known.dedup();
    let suggestions = crate::suggest::closest_many(base, &known, SUGGESTIONS)
        .into_iter()
        .map(str::to_string)
        .collect();
    Err(TypeError::UnknownType {
        name: name.to_string(),
        suggestions,
    })
}

fn describe_builtin(sources: &[Source<'_>], builtin: &'static Builtin) -> TypeInfo {
    // The methods and traits a primitive has are `impl` blocks of the
    // prelude.
    let scope: Vec<&Source<'_>> = sources.iter().filter(|s| s.origin == "prelude").collect();
    let (methods, traits) = impls_of(&scope, builtin.name);
    let (trust, classification) = flows(builtin.name, &[], &[]);
    TypeInfo {
        name: builtin.name.to_string(),
        origin: "builtin",
        module: "builtin".to_string(),
        path: None,
        span: None,
        kind: builtin.kind,
        definition: builtin.definition.to_string(),
        description: builtin.description.to_string(),
        generics: Vec::new(),
        fields: Vec::new(),
        variants: Vec::new(),
        methods,
        traits,
        implemented_by: Vec::new(),
        capability: CapabilityInfo {
            is_capability: false,
            builtin: false,
            holds: Vec::new(),
        },
        trust,
        classification,
        ceiling: false,
        errors: 0,
    }
}

fn describe_def(sources: &[Source<'_>], user_count: usize, def: &Def<'_>) -> TypeInfo {
    let source = &sources[def.source];
    let src = source.src;
    let user = source.origin == "user";
    let item = def.item;
    let mut fields: Vec<FieldInfo> = Vec::new();
    let mut variants: Vec<VariantInfo> = Vec::new();
    let mut generic_params = Vec::new();
    let kind: &'static str;
    let definition: String;
    let mut declared_cap = false;
    // The text of each field and variant that can hold a flagged type, and
    // the name `through` gives it.
    let mut held: Vec<(String, String)> = Vec::new();
    match &item.kind {
        ItemKind::Struct(s) => {
            let builtin_capability = item.attributes.iter().any(|a| a.name.name == "capability");
            kind = if builtin_capability {
                "capability"
            } else {
                "struct"
            };
            declared_cap = s.cap;
            generic_params = s.generics.clone();
            definition = if user {
                api::one_line(api::text(src, item.span.start, item.span.end))
            } else {
                api::struct_signature(src, item, s).1
            };
            let list = match &s.fields {
                Fields::Named(list) | Fields::Positional(list) => list.as_slice(),
                Fields::Unit => &[],
            };
            for (at, field) in list.iter().enumerate() {
                let ty = api::one_line(api::text(src, field.ty.span.start, field.ty.span.end));
                let shown = user || field.public;
                let field_name = field.name.as_ref().map(|n| n.name.clone());
                if shown {
                    held.push((
                        field_name.clone().unwrap_or_else(|| at.to_string()),
                        ty.clone(),
                    ));
                } else {
                    // A private field of a toolchain type is not shown; its
                    // generic arguments still flow.
                    held.push((String::new(), ty.clone()));
                }
                if shown {
                    fields.push(FieldInfo {
                        name: field_name,
                        ty,
                        public: field.public,
                    });
                }
            }
        }
        ItemKind::Enum(e) => {
            kind = "enum";
            declared_cap = e.cap;
            generic_params = e.generics.clone();
            definition = if user {
                api::one_line(api::text(src, item.span.start, item.span.end))
            } else {
                api::enum_signature(src, e)
            };
            for variant in &e.variants {
                let whole = api::one_line(api::text(src, variant.span.start, variant.span.end));
                let rest = whole
                    .strip_prefix(variant.name.name.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let shown = (!matches!(variant.fields, Fields::Unit)).then_some(rest.clone());
                held.push((variant.name.name.clone(), rest));
                variants.push(VariantInfo {
                    name: variant.name.name.clone(),
                    fields: shown,
                });
            }
        }
        ItemKind::Trait(t) => {
            kind = "trait";
            generic_params = t.generics.clone();
            definition = format!(
                "{}trait {}{}",
                if item.is_public() { "pub " } else { "" },
                t.name.name,
                api::generics(src, &t.generics)
            );
        }
        _ => {
            kind = "struct";
            definition = String::new();
        }
    }
    let generics: Vec<String> = generic_params
        .iter()
        .map(|g| api::one_line(api::text(src, g.span.start, g.span.end)))
        .collect();
    let generic_names: Vec<String> = generic_params.iter().map(|g| g.name.name.clone()).collect();

    // The impls: the program's own for its types, the home module's for a
    // toolchain type.
    let scope: Vec<&Source<'_>> = if user {
        sources[..user_count].iter().collect()
    } else {
        vec![source]
    };
    let (mut methods, traits) = impls_of(&scope, def.name);
    let mut implemented_by = Vec::new();
    if let ItemKind::Trait(t) = &item.kind {
        for m in &t.methods {
            if let ItemKind::Fn(f) = &m.kind {
                methods.push(MethodInfo {
                    name: f.name.name.clone(),
                    signature: api::fn_signature(src, m, f),
                    on: t.name.name.clone(),
                    public: true,
                });
            }
        }
        implemented_by = implementors(sources, def.name);
    }

    // The capabilities a value holds, computed as the authority report
    // does.
    let builtin_capability = !user && builtins::is_capability(def.name);
    let holds = if builtin_capability {
        vec![def.name.to_string()]
    } else {
        let mut diagnostics = Vec::new();
        let decls = if source.origin == "prelude" {
            let empty = Module {
                items: Vec::new(),
                span: Span::at(0),
            };
            Decls::collect(&empty, &mut diagnostics).clone_capabilities(def.name, &generic_names)
        } else {
            Decls::collect(source.module, &mut diagnostics)
                .clone_capabilities(def.name, &generic_names)
        };
        decls
    };
    let capability = CapabilityInfo {
        is_capability: builtin_capability || declared_cap || !holds.is_empty(),
        builtin: builtin_capability,
        holds,
    };

    let field_texts: Vec<(&str, &str)> =
        held.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    let (trust, classification) = flows(def.name, &field_texts, &generic_names);
    let ceiling = builtins_ceiling(def.name)
        || held
            .iter()
            .any(|(_, text)| words(text).any(|w| CEILING_WORDS.contains(&w)));

    TypeInfo {
        name: def.name.to_string(),
        origin: source.origin,
        module: source.label.clone(),
        path: source.path.map(str::to_string),
        span: user.then_some(item.span),
        kind,
        definition,
        description: api::description(src, item.span.start),
        generics,
        fields,
        variants,
        methods,
        traits,
        implemented_by,
        capability,
        trust,
        classification,
        ceiling,
        errors: 0,
    }
}

/// The methods and trait impls written on the type `name` in `scope`.
fn impls_of(scope: &[&Source<'_>], name: &str) -> (Vec<MethodInfo>, Vec<TraitImpl>) {
    let mut methods = Vec::new();
    let mut traits = Vec::new();
    for source in scope {
        let toolchain = source.origin != "user";
        for item in &source.module.items {
            let ItemKind::Impl(imp) = &item.kind else {
                continue;
            };
            if authority::type_name(&imp.target) != name {
                continue;
            }
            let target = api::one_line(api::text(
                source.src,
                imp.target.span.start,
                imp.target.span.end,
            ));
            if let Some(trait_ref) = &imp.trait_ref {
                let trait_text = api::one_line(api::text(
                    source.src,
                    trait_ref.span.start,
                    trait_ref.span.end,
                ));
                traits.push(TraitImpl {
                    declaration: api::one_line(&format!(
                        "impl{} {trait_text} for {target}",
                        api::generics(source.src, &imp.generics)
                    )),
                    name: trait_text,
                });
                continue;
            }
            for method in &imp.methods {
                if let ItemKind::Fn(f) = &method.kind {
                    if toolchain && !method.is_public() {
                        continue;
                    }
                    methods.push(MethodInfo {
                        name: f.name.name.clone(),
                        signature: api::fn_signature(source.src, method, f),
                        on: target.clone(),
                        public: method.is_public(),
                    });
                }
            }
        }
    }
    (methods, traits)
}

/// The types, as written, that implement the trait `name`.
fn implementors(sources: &[Source<'_>], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for source in sources {
        for item in &source.module.items {
            let ItemKind::Impl(imp) = &item.kind else {
                continue;
            };
            let Some(trait_ref) = &imp.trait_ref else {
                continue;
            };
            if authority::type_name(trait_ref) == name {
                out.push(api::one_line(api::text(
                    source.src,
                    imp.target.span.start,
                    imp.target.span.end,
                )));
            }
        }
    }
    out
}

// ---- Trust and classification ---------------------------------------------

/// The types whose values carry a trust flag and a classification flag, or
/// are the syntax for one.
const FLAG_WORDS: &[&str] = &["String", "Bytes", "Untrusted", "Classified"];
/// The capability types that carry a classification ceiling.
const CEILING_WORDS: &[&str] = &["HostConnect", "Connection"];

fn builtins_ceiling(name: &str) -> bool {
    crate::ty::carries_ceiling(name)
}

/// The identifiers in `text`.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
}

/// Where in a type a word of `flagged` shows: the names of the fields and
/// variants whose type mentions one, then the generic parameters that a
/// field mentions.
fn through(held: &[(&str, &str)], generics: &[String], flagged: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, text) in held {
        if !name.is_empty() && words(text).any(|w| flagged.contains(&w)) {
            out.push((*name).to_string());
        }
    }
    for generic in generics {
        let mentioned = held
            .iter()
            .any(|(_, text)| words(text).any(|w| w == generic));
        if mentioned && !out.contains(generic) {
            out.push(generic.clone());
        }
    }
    out
}

/// The trust and the classification flows of the type `name`.
fn flows(name: &str, held: &[(&str, &str)], generics: &[String]) -> (Flow, Flow) {
    let carries = crate::ty::carries_trust_flag(name);
    let marker = matches!(name, "Untrusted" | "Classified");
    let flowing = through(held, generics, FLAG_WORDS);
    let ceiling = through(held, generics, CEILING_WORDS);
    let where_text = |list: &[String]| list.join(", ");
    let trust_note = match name {
        "String" | "Bytes" => format!(
            "carries a trust flag: a `{name}` is trusted, an `Untrusted<{name}>` comes from outside the program. Trusted flows into an untrusted slot, never the other way; a validator turns untrusted into trusted (ADR 0006, ADR 0079)."
        ),
        "Untrusted" => "the syntax for the untrusted flag on a `String` or `Bytes`, written `Untrusted<String>`. Untrusted never flows into a trusted slot; a validator makes it trusted, and `assume_trusted` is a human's decision, never a repair (ADR 0006, ADR 0079).".to_string(),
        "Classified" => "does not change trust: `Classified<String, Level>` is as trusted as the `String` it wraps.".to_string(),
        "Secret" => "a secret value is not text: it has no `Display`, `Eq` or `Hash` and cannot be interpolated, so it never reaches a trusted or an untrusted text slot except through `expose`, which is an audit site.".to_string(),
        _ if !flowing.is_empty() => format!(
            "the type is itself trusted; it holds values that carry the flag, and they keep it: {}.",
            where_text(&flowing)
        ),
        _ if marker => String::new(),
        _ => "no trust flag, and it holds no `String`, `Bytes` or `Untrusted` value: always trusted.".to_string(),
    };
    let class_note = match name {
        "String" | "Bytes" => format!(
            "carries a classification flag, `Public` unless written: a `{name}` flows into a slot of the same or a higher classification, never a lower one. Only a `Declassify` lowers one, and a tool never applies it as a repair (ADR 0029, ADR 0079)."
        ),
        "Untrusted" => "carries the classification of the `String` or `Bytes` it marks; the two flags are independent.".to_string(),
        "Classified" => "the syntax for the classification flag, `Classified<String, Confidential>`, with the level one of `Public`, `Internal`, `Confidential` or `Restricted`. A value flows into the same or a higher level, never a lower one (ADR 0029).".to_string(),
        "HostConnect" | "Connection" => "a capability that carries a ceiling, `HostConnect<Confidential>`: the highest classification a send through it accepts, `Public` when not written. A capability flows into a slot of the same or a lower ceiling, never a higher one (ADR 0029).".to_string(),
        "Declassify" => "the capability that lowers a classification, one audit site per call. A request for one is for a human to grant (ADR 0029, ADR 0079).".to_string(),
        "Secret" => "a secret is not classified text; it never prints, so no classification flows out of it.".to_string(),
        _ if !flowing.is_empty() || !ceiling.is_empty() => {
            let mut all = flowing.clone();
            for c in &ceiling {
                if !all.contains(c) {
                    all.push(c.clone());
                }
            }
            format!(
                "the type is itself `Public`; it holds values that carry a classification or a ceiling, and they keep it: {}.",
                where_text(&all)
            )
        }
        _ if marker => String::new(),
        _ => "no classification, and it holds no `String`, `Bytes` or `Classified` value: always `Public`.".to_string(),
    };
    let trust_through = if matches!(name, "Secret" | "Classified") {
        Vec::new()
    } else {
        flowing.clone()
    };
    let class_through = if name == "Secret" {
        Vec::new()
    } else {
        let mut all = flowing;
        for c in ceiling {
            if !all.contains(&c) {
                all.push(c);
            }
        }
        all
    };
    (
        Flow {
            carries,
            through: trust_through,
            note: trust_note,
        },
        Flow {
            carries,
            through: class_through,
            note: class_note,
        },
    )
}

/// The built-in capabilities a value of `name` holds, when `decls` is the
/// declarations of the module that declares it.
trait HeldCapabilities {
    fn clone_capabilities(&self, name: &str, params: &[String]) -> Vec<String>;
}

impl HeldCapabilities for Decls<'_> {
    fn clone_capabilities(&self, name: &str, params: &[String]) -> Vec<String> {
        let args = params
            .iter()
            .map(|p| Ty::Param(p.as_str().into()))
            .collect();
        let ty = Ty::Named(name.into(), args, Label::default());
        authority::capabilities_of(&ty, self)
    }
}

// ---- JSON and text ---------------------------------------------------------

fn flow_json(flow: &Flow, ceiling: Option<bool>) -> String {
    let ceiling = ceiling.map_or(String::new(), |c| format!(",\"ceiling\":{c}"));
    format!(
        "{{\"carries_flag\":{}{ceiling},\"through\":{},\"note\":{}}}",
        flow.carries,
        strings(&flow.through),
        quoted(&flow.note)
    )
}

impl TypeInfo {
    /// The description as the JSON `docs/checker.md` documents: keys in
    /// this order, arrays one element per line, a trailing newline.
    pub fn to_json(&self) -> String {
        let lines = |items: Vec<String>| crate::json_lines(&items);
        let fields = lines(
            self.fields
                .iter()
                .map(|f| {
                    format!(
                        "{{\"name\":{},\"type\":{},\"public\":{}}}",
                        optional(&f.name),
                        quoted(&f.ty),
                        f.public
                    )
                })
                .collect(),
        );
        let variants = lines(
            self.variants
                .iter()
                .map(|v| {
                    format!(
                        "{{\"name\":{},\"fields\":{}}}",
                        quoted(&v.name),
                        optional(&v.fields)
                    )
                })
                .collect(),
        );
        let methods = lines(
            self.methods
                .iter()
                .map(|m| {
                    format!(
                        "{{\"name\":{},\"on\":{},\"signature\":{},\"public\":{}}}",
                        quoted(&m.name),
                        quoted(&m.on),
                        quoted(&m.signature),
                        m.public
                    )
                })
                .collect(),
        );
        let traits = lines(
            self.traits
                .iter()
                .map(|t| {
                    format!(
                        "{{\"name\":{},\"impl\":{}}}",
                        quoted(&t.name),
                        quoted(&t.declaration)
                    )
                })
                .collect(),
        );
        format!(
            "{{\n  \"command\": \"explain-type\",\n  \"type\": {},\n  \"origin\": \"{}\",\n  \"module\": {},\n  \"path\": {},\n  \"span\": {},\n  \"kind\": \"{}\",\n  \"errors\": {},\n  \"definition\": {},\n  \"description\": {},\n  \"generics\": {},\n  \"fields\": {fields},\n  \"variants\": {variants},\n  \"methods\": {methods},\n  \"traits\": {traits},\n  \"implemented_by\": {},\n  \"capability\": {{\"is_capability\":{},\"builtin\":{},\"holds\":{}}},\n  \"trust\": {},\n  \"classification\": {}\n}}\n",
            quoted(&self.name),
            self.origin,
            quoted(&self.module),
            optional(&self.path),
            self.span.map_or_else(|| "null".to_string(), span_json),
            self.kind,
            self.errors,
            quoted(&self.definition),
            quoted(&self.description),
            strings(&self.generics),
            strings(&self.implemented_by),
            self.capability.is_capability,
            self.capability.builtin,
            strings(&self.capability.holds),
            flow_json(&self.trust, None),
            flow_json(&self.classification, Some(self.ceiling)),
        )
    }

    /// The same facts as text.
    pub fn to_human(&self) -> String {
        let mut out = format!(
            "{} {} ({}, {})\n",
            self.kind, self.name, self.origin, self.module
        );
        if let Some(path) = &self.path {
            out.push_str(&format!("file: {path}"));
            if let Some(span) = self.span {
                out.push_str(&format!(", bytes {}..{}", span.start, span.end));
            }
            out.push('\n');
        }
        out.push_str(&format!("definition: {}\n", self.definition));
        if !self.description.is_empty() {
            out.push_str(&format!("description: {}\n", self.description));
        }
        let section = |out: &mut String, title: &str, lines: Vec<String>| {
            out.push_str(&format!("{title}:\n"));
            if lines.is_empty() {
                out.push_str("  none\n");
            }
            for line in lines {
                out.push_str(&format!("  {line}\n"));
            }
        };
        section(
            &mut out,
            "fields",
            self.fields
                .iter()
                .map(|f| match &f.name {
                    Some(name) => format!("{}{name}: {}", if f.public { "pub " } else { "" }, f.ty),
                    None => f.ty.clone(),
                })
                .collect(),
        );
        section(
            &mut out,
            "variants",
            self.variants
                .iter()
                .map(|v| format!("{}{}", v.name, v.fields.as_deref().unwrap_or("")))
                .collect(),
        );
        section(
            &mut out,
            "methods",
            self.methods.iter().map(|m| m.signature.clone()).collect(),
        );
        section(
            &mut out,
            "traits",
            self.traits.iter().map(|t| t.declaration.clone()).collect(),
        );
        if self.kind == "trait" {
            section(&mut out, "implemented by", self.implemented_by.clone());
        }
        out.push_str(&format!(
            "capability: {}{}\n",
            if self.capability.is_capability {
                if self.capability.builtin {
                    "yes, built in"
                } else {
                    "yes"
                }
            } else {
                "no"
            },
            if self.capability.holds.is_empty() {
                String::new()
            } else {
                format!(", holds {}", self.capability.holds.join(", "))
            }
        ));
        out.push_str(&format!("trust: {}\n", self.trust.note));
        out.push_str(&format!("classification: {}\n", self.classification.note));
        if self.errors > 0 {
            out.push_str(&format!(
                "errors: {} (what the checker could solve is shown)\n",
                self.errors
            ));
        }
        out
    }
}
