// SPDX-License-Identifier: Apache-2.0
//! The **context** of a function: what an author, or an agent, may use
//! inside it (spec #1389, ticket #1404). `oskac context --function <name>`
//! prints it.
//!
//! The query reads what checking already found and adds nothing to the
//! checker: the position index (`position.rs`) gives the names and their
//! types, the report gives the authority, the attenuations and the
//! contracts, and the module's own text gives its imports. It works on a
//! program that has errors, for what the checker could solve.
//!
//! Every list is in source order, never in the order of a hash map, and
//! nothing in the output depends on the clock, so two runs on the same
//! files print the same bytes. `docs/checker.md` documents the shape.

use oska_syntax::ast::{FnDecl, Item, ItemKind, Module};
use oska_syntax::{json_escape, Span};

use crate::api::{self, ApiItem, Kind as ApiKind};
use crate::contracts::Contract;
use crate::position::{Entry, Kind, Role};
use crate::{CheckReport, ModuleSource, Package};

/// Why no context could be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextError {
    /// No function has the name asked for.
    UnknownFunction {
        name: String,
        /// The one function whose name is close, when one is.
        suggestion: Option<String>,
        /// Every function of the program, as the authority report names it.
        known: Vec<String>,
    },
    /// The name is the tail of several functions' names.
    Ambiguous { name: String, matches: Vec<String> },
    /// The checker found the function but not where it is written, as for
    /// a file that did not parse.
    NotLocated { name: String },
    /// `--at` names a file the package does not have.
    UnknownFile { path: String, files: Vec<String> },
    /// `--at` names a line or column the file does not have.
    BadPosition { message: String },
    /// The position is not inside a function.
    NotInFunction {
        path: String,
        line: usize,
        column: usize,
        /// Every function of the program, as the authority report names it.
        known: Vec<String>,
    },
}

impl ContextError {
    /// The message, one line.
    pub fn message(&self) -> String {
        match self {
            ContextError::UnknownFunction {
                name, suggestion, ..
            } => match suggestion {
                Some(s) => format!("no function `{name}`; did you mean `{s}`?"),
                None => format!("no function `{name}`"),
            },
            ContextError::Ambiguous { name, matches } => format!(
                "`{name}` names more than one function: {}",
                matches.join(", ")
            ),
            ContextError::NotLocated { name } => {
                format!("`{name}` is in a file the checker could not read")
            }
            ContextError::UnknownFile { path, .. } => format!("no file `{path}` in the package"),
            ContextError::BadPosition { message } => message.clone(),
            ContextError::NotInFunction {
                path, line, column, ..
            } => format!("{path}:{line}:{column} is not inside a function"),
        }
    }

    /// The error as one JSON object, `{"ok":false,"error":...}`, with the
    /// names the author may have meant.
    pub fn to_json(&self) -> String {
        let (error, extra) = match self {
            ContextError::UnknownFunction {
                suggestion, known, ..
            } => (
                "unknown_function",
                format!(
                    ",\"suggestion\":{},\"functions\":{}",
                    suggestion
                        .as_ref()
                        .map_or_else(|| "null".to_string(), |s| quoted(s)),
                    strings(known)
                ),
            ),
            ContextError::Ambiguous { matches, .. } => (
                "ambiguous_function",
                format!(",\"functions\":{}", strings(matches)),
            ),
            ContextError::NotLocated { .. } => ("not_located", String::new()),
            ContextError::UnknownFile { files, .. } => {
                ("unknown_file", format!(",\"files\":{}", strings(files)))
            }
            ContextError::BadPosition { .. } => ("bad_position", String::new()),
            ContextError::NotInFunction { known, .. } => (
                "not_in_function",
                format!(",\"functions\":{}", strings(known)),
            ),
        };
        format!(
            "{{\"ok\":false,\"error\":\"{error}\",\"message\":{}{extra}}}\n",
            quoted(&self.message())
        )
    }
}

/// A parameter or a local name with its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub name: String,
    /// Written as in source, when known.
    pub ty: Option<String>,
    pub span: Span,
}

/// An item of the function's module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleItem {
    /// As the authority report names a function; as written for the rest.
    pub name: String,
    /// `fn`, `method`, `const`, `struct`, `enum` or `trait`.
    pub kind: &'static str,
    /// A function's signature, a constant's type; none for a type.
    pub ty: Option<String>,
}

/// A `use` of the function's module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub path: String,
    /// The brace group's names; empty without one.
    pub names: Vec<String>,
}

/// A name the toolchain gives, with what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdName {
    pub name: String,
    pub kind: &'static str,
}

/// The names of one imported `std` module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdModuleNames {
    pub module: String,
    pub names: Vec<StdName>,
}

/// A capability the function holds: a parameter or a local whose value
/// holds authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCapability {
    pub name: String,
    /// `param` or `local`.
    pub kind: &'static str,
    pub ty: Option<String>,
    /// The classification ceiling the type carries: `Public` for a plain
    /// `HostConnect`, the level for `HostConnect<Internal>`, and none for
    /// a capability whose type carries none.
    pub ceiling: Option<String>,
    /// For a local, the expression it was made from, as written, such as
    /// `read.restrict_to("docs")`.
    pub from: Option<String>,
}

/// A contract that applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedContract {
    /// The function the clause is on, as the authority report names it.
    pub function: String,
    /// `self` for the function's own clause, `callee` for a function it
    /// calls.
    pub applies: &'static str,
    pub kind: &'static str,
    /// The clause as written, keyword and condition.
    pub text: String,
    pub status: &'static str,
}

/// A `todo()` in the function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoleHere {
    pub span: Span,
    pub expected: Option<String>,
    /// The names in scope whose type is the expected one.
    pub names: Vec<String>,
    /// The capabilities in scope, as `name: Type`.
    pub capabilities: Vec<String>,
}

/// A place in a file, as `--at` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    /// Byte offset into the file.
    pub offset: usize,
    /// Counted from 1.
    pub line: usize,
    /// Counted from 1, in characters.
    pub column: usize,
}

/// Where `--at` points: a file (none for a single-file program), and a
/// line and column counted from 1, the column in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position<'a> {
    pub file: Option<&'a str>,
    pub line: usize,
    pub column: usize,
}

/// Everything the query finds about one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    /// As the authority report names it.
    pub function: String,
    /// The file the function is written in.
    pub path: String,
    /// The position the query was asked at; none for `--function`.
    pub at: Option<At>,
    /// The whole declaration.
    pub span: Span,
    pub signature: String,
    pub parameters: Vec<Binding>,
    /// The `let`, `for`, closure and pattern names in the body, in source
    /// order. For a function, every one of them (a name may be in scope in
    /// part of the body only); for a position, only those in scope there.
    pub locals: Vec<Binding>,
    pub items: Vec<ModuleItem>,
    pub imports: Vec<Import>,
    pub prelude: Vec<StdName>,
    pub std_modules: Vec<StdModuleNames>,
    pub capabilities: Vec<HeldCapability>,
    pub contracts: Vec<AppliedContract>,
    pub holes: Vec<HoleHere>,
    /// How many diagnostics the program has: a context of a program with
    /// errors holds what the checker could solve.
    pub errors: usize,
}

/// The context of the function `name` of `package`, whose check is
/// `report`. `name` is the function's name in the authority report, or
/// the tail of it, such as `main` for `pkg.main.main`.
pub fn function_context(
    package: &Package,
    report: &CheckReport,
    name: &str,
) -> Result<Context, ContextError> {
    let known: Vec<String> = report.functions.iter().map(|f| f.name.clone()).collect();
    let target = resolve(&known, name)?;
    describe(package, report, &known, target, None)
}

/// The context at a position: that of the function the position is in,
/// with the locals narrowed to the names in scope there.
pub fn position_context(
    package: &Package,
    report: &CheckReport,
    position: Position<'_>,
) -> Result<Context, ContextError> {
    let known: Vec<String> = report.functions.iter().map(|f| f.name.clone()).collect();
    let files: Vec<String> = package.modules.iter().map(|m| m.path.clone()).collect();
    let module_source = match position.file {
        Some(file) => package
            .modules
            .iter()
            .find(|m| m.path == file || m.path.ends_with(&format!("/{file}")))
            .ok_or_else(|| ContextError::UnknownFile {
                path: file.to_string(),
                files: files.clone(),
            })?,
        None => match package.modules.as_slice() {
            [only] => only,
            _ => {
                return Err(ContextError::BadPosition {
                    message: "the package has several files: give `--at <file>:<line>:<column>`"
                        .to_string(),
                })
            }
        },
    };
    let offset =
        offset_of(&module_source.source, position.line, position.column).ok_or_else(|| {
            ContextError::BadPosition {
                message: format!(
                    "{}:{}:{} is outside the file",
                    module_source.path, position.line, position.column
                ),
            }
        })?;
    let not_in_function = || ContextError::NotInFunction {
        path: module_source.path.clone(),
        line: position.line,
        column: position.column,
        known: known.clone(),
    };
    let module =
        oska_syntax::parse_module(&module_source.source).map_err(|_| ContextError::NotLocated {
            name: module_source.path.clone(),
        })?;
    let decl = enclosing_fn(&module, offset).ok_or_else(not_in_function)?;
    let single = is_single_file(package);
    let index = report
        .index
        .as_ref()
        .ok_or_else(|| ContextError::NotLocated {
            name: module_source.path.clone(),
        })?;
    let target = index
        .entries
        .iter()
        .filter(|e| e.role == Role::Definition && matches!(e.kind, Kind::Function | Kind::Method))
        .filter(|e| {
            e.span == decl.name.span && index.path(e.file) == Some(module_source.path.as_str())
        })
        .map(|e| authority_name(single, &module_source.module, &e.name))
        .find(|name| known.contains(name))
        .ok_or_else(not_in_function)?;
    let at = At {
        offset,
        line: position.line,
        column: position.column,
    };
    describe(package, report, &known, target, Some(at))
}

fn describe(
    package: &Package,
    report: &CheckReport,
    known: &[String],
    target: String,
    at: Option<At>,
) -> Result<Context, ContextError> {
    let not_located = || ContextError::NotLocated {
        name: target.clone(),
    };
    let index = report.index.as_ref().ok_or_else(not_located)?;
    let single = is_single_file(package);
    // The definition of the function.
    let (entry, module_source) = index
        .entries
        .iter()
        .filter(|e| e.role == Role::Definition && matches!(e.kind, Kind::Function | Kind::Method))
        .find_map(|e| {
            let source = module_of(package, index.path(e.file)?)?;
            (authority_name(single, &source.module, &e.name) == target).then_some((e, source))
        })
        .ok_or_else(not_located)?;
    let module = oska_syntax::parse_module(&module_source.source).map_err(|_| not_located())?;
    let (item, decl) = find_fn(&module, entry.span).ok_or_else(not_located)?;
    let extent = item.span;
    let within = |span: Span| extent.start <= span.start && span.end <= extent.end;
    let in_file = |e: &&Entry| index.path(e.file) == Some(module_source.path.as_str());

    let text_of = |span: Span| -> String {
        module_source
            .source
            .get(span.start..span.end)
            .unwrap_or_default()
            .trim()
            .to_string()
    };

    let defined = |kind: Kind| {
        index
            .entries
            .iter()
            .filter(in_file)
            .filter(move |e| e.role == Role::Definition && e.kind == kind && within(e.span))
    };
    let binding = |e: &Entry| Binding {
        name: e.name.clone(),
        ty: e.ty.clone(),
        span: e.span,
    };
    let parameters: Vec<Binding> = defined(Kind::Param).map(binding).collect();
    // A name is in scope from the end of its `let` to the end of the block
    // that holds it: at a position, only those names are usable.
    let usable = |e: &Entry| match (at, e.scope) {
        (Some(at), Some(scope)) => scope.start <= at.offset && at.offset < scope.end,
        _ => true,
    };
    let locals: Vec<Binding> = defined(Kind::Local)
        .filter(|e| usable(e))
        .map(binding)
        .collect();

    // The module's items, in source order.
    let types = type_kinds(&module);
    let items: Vec<ModuleItem> = index
        .entries
        .iter()
        .filter(in_file)
        .filter(|e| e.role == Role::Definition)
        .filter_map(|e| {
            let kind = match e.kind {
                Kind::Function => "fn",
                Kind::Method => "method",
                Kind::Const => "const",
                Kind::Trait => "trait",
                Kind::Type => types.iter().find(|(n, _)| *n == e.name)?.1,
                _ => return None,
            };
            let name = match e.kind {
                Kind::Function | Kind::Method => {
                    authority_name(single, &module_source.module, &e.name)
                }
                _ => e.name.clone(),
            };
            Some(ModuleItem {
                name,
                kind,
                ty: e.ty.clone(),
            })
        })
        .collect();

    let imports: Vec<Import> = module
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Use(u) => Some(Import {
                path: u
                    .path
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join("."),
                names: u.names.iter().flatten().map(|n| n.name.clone()).collect(),
            }),
            _ => None,
        })
        .collect();

    let toolchain = api::toolchain_items();
    let prelude = std_names(&toolchain, api::PRELUDE);
    let mut std_modules: Vec<StdModuleNames> = Vec::new();
    for import in &imports {
        let mut parts = import.path.split('.');
        if parts.next() != Some("std") {
            continue;
        }
        let Some(second) = parts.next() else { continue };
        let path = format!("std.{second}");
        if std_modules.iter().any(|m| m.module == path) {
            continue;
        }
        let names = std_names(&toolchain, &path);
        if !names.is_empty() {
            std_modules.push(StdModuleNames {
                module: path,
                names,
            });
        }
    }

    let capabilities: Vec<HeldCapability> = index
        .entries
        .iter()
        .filter(in_file)
        .filter(|e| {
            e.role == Role::Definition
                && e.authority
                && matches!(e.kind, Kind::Param | Kind::Local)
                && within(e.span)
                && usable(e)
        })
        .map(|e| HeldCapability {
            name: e.name.clone(),
            kind: if e.kind == Kind::Param {
                "param"
            } else {
                "local"
            },
            ceiling: e.ty.as_deref().and_then(ceiling_of),
            ty: e.ty.clone(),
            from: e.initializer.map(text_of),
        })
        .collect();

    // The function's own clauses, then those of each function it calls, in
    // the order of the first call.
    let mut callees: Vec<String> = Vec::new();
    for e in index.entries.iter().filter(in_file).filter(|e| {
        e.role == Role::Reference
            && matches!(e.kind, Kind::Function | Kind::Method)
            && within(e.span)
    }) {
        let callee = authority_name(single, &module_source.module, &e.name);
        let callee = if known.contains(&e.name) {
            e.name.clone()
        } else {
            callee
        };
        if callee != target && !callees.contains(&callee) {
            callees.push(callee);
        }
    }
    let mut contracts: Vec<AppliedContract> = Vec::new();
    for (applies, function) in
        std::iter::once(("self", &target)).chain(callees.iter().map(|c| ("callee", c)))
    {
        for contract in report.contracts.iter().filter(|c| &c.function == function) {
            contracts.push(applied(package, contract, applies));
        }
    }

    let holes: Vec<HoleHere> = index
        .holes
        .iter()
        .filter(|h| index.path(h.file) == Some(module_source.path.as_str()) && within(h.span))
        .map(|h| HoleHere {
            span: h.span,
            expected: h.expected.clone(),
            names: h
                .expected
                .as_ref()
                .map(|expected| {
                    h.names
                        .iter()
                        .filter(|n| n.ty.as_ref() == Some(expected))
                        .map(|n| n.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            capabilities: h
                .names
                .iter()
                .filter(|n| n.authority)
                .map(|n| match &n.ty {
                    Some(ty) => format!("{}: {ty}", n.name),
                    None => n.name.clone(),
                })
                .collect(),
        })
        .collect();

    Ok(Context {
        function: target,
        path: module_source.path.clone(),
        at,
        span: extent,
        signature: crate::position::fn_signature(decl),
        parameters,
        locals,
        items,
        imports,
        prelude,
        std_modules,
        capabilities,
        contracts,
        holes,
        errors: report.diagnostics.len(),
    })
}

/// The byte offset of the 1-based `line` and `column` (in characters) of
/// `source`; a column one past the end of its line is the line's end.
fn offset_of(source: &str, line: usize, column: usize) -> Option<usize> {
    if line == 0 || column == 0 {
        return None;
    }
    let mut start = 0;
    for (n, text) in source.split_inclusive('\n').enumerate() {
        if n + 1 == line {
            let body = text.trim_end_matches(['\n', '\r']);
            let mut chars = body.char_indices();
            return match chars.nth(column - 1) {
                Some((at, _)) => Some(start + at),
                None if body.chars().count() + 1 == column => Some(start + body.len()),
                None => None,
            };
        }
        start += text.len();
    }
    (line == source.split_inclusive('\n').count() + 1 && column == 1).then_some(source.len())
}

/// The declaration of the narrowest function whose item holds `offset`.
fn enclosing_fn(module: &Module, offset: usize) -> Option<&FnDecl> {
    fn visit<'a>(item: &'a Item, offset: usize, best: &mut Option<(usize, &'a FnDecl)>) {
        let holds = item.span.start <= offset && offset <= item.span.end;
        match &item.kind {
            ItemKind::Fn(f) if holds => {
                let width = item.span.end - item.span.start;
                if best.is_none_or(|(w, _)| width < w) {
                    *best = Some((width, f));
                }
            }
            ItemKind::Impl(i) => i.methods.iter().for_each(|m| visit(m, offset, best)),
            ItemKind::Trait(t) => t.methods.iter().for_each(|m| visit(m, offset, best)),
            _ => {}
        }
    }
    let mut best = None;
    module
        .items
        .iter()
        .for_each(|i| visit(i, offset, &mut best));
    best.map(|(_, f)| f)
}

/// The report's name for the function `name` asks for.
pub(crate) fn resolve(known: &[String], name: &str) -> Result<String, ContextError> {
    if known.iter().any(|k| k == name) {
        return Ok(name.to_string());
    }
    let tail = format!(".{name}");
    let matches: Vec<String> = known
        .iter()
        .filter(|k| k.ends_with(&tail))
        .cloned()
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.clone()),
        [] => {
            let names: Vec<&str> = known.iter().map(String::as_str).collect();
            Err(ContextError::UnknownFunction {
                name: name.to_string(),
                suggestion: crate::suggest::closest(name, &names).map(str::to_string),
                known: known.to_vec(),
            })
        }
        _ => Err(ContextError::Ambiguous {
            name: name.to_string(),
            matches,
        }),
    }
}

/// A package of one module and no manifest is a single file, whose
/// functions the report names plainly.
pub(crate) fn is_single_file(package: &Package) -> bool {
    package.modules.len() == 1 && package.manifest.is_none() && package.dependencies.is_empty()
}

/// The authority report's name of the function written `local` in the
/// module `module`.
pub(crate) fn authority_name(single: bool, module: &str, local: &str) -> String {
    if single {
        local.to_string()
    } else {
        format!("pkg.{module}.{local}")
    }
}

fn module_of<'p>(package: &'p Package, path: &str) -> Option<&'p ModuleSource> {
    package.modules.iter().find(|m| m.path == path)
}

/// The item and declaration of the function whose name is at `name`.
fn find_fn(module: &Module, name: Span) -> Option<(&Item, &FnDecl)> {
    fn visit(item: &Item, name: Span) -> Option<(&Item, &FnDecl)> {
        match &item.kind {
            ItemKind::Fn(f) if f.name.span == name => Some((item, f)),
            ItemKind::Impl(i) => i.methods.iter().find_map(|m| visit(m, name)),
            ItemKind::Trait(t) => t.methods.iter().find_map(|m| visit(m, name)),
            _ => None,
        }
    }
    module.items.iter().find_map(|item| visit(item, name))
}

/// `struct` or `enum`, for each type the module declares.
fn type_kinds(module: &Module) -> Vec<(&str, &'static str)> {
    module
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Struct(s) => Some((s.name.name.as_str(), "struct")),
            ItemKind::Enum(e) => Some((e.name.name.as_str(), "enum")),
            _ => None,
        })
        .collect()
}

/// The functions, types and traits of `module`, in the reference's order.
fn std_names(items: &[ApiItem], module: &str) -> Vec<StdName> {
    items
        .iter()
        .filter(|item| item.module == module)
        .filter_map(|item| {
            let kind = match item.kind {
                ApiKind::Fn => "fn",
                ApiKind::Struct => "struct",
                ApiKind::Enum => "enum",
                ApiKind::Trait => "trait",
                ApiKind::Capability => "capability",
                ApiKind::Module | ApiKind::Method | ApiKind::Impl => return None,
            };
            Some(StdName {
                name: item.name.clone(),
                kind,
            })
        })
        .collect()
}

/// The classification ceiling a capability type carries.
fn ceiling_of(ty: &str) -> Option<String> {
    let rest = ty.strip_prefix("HostConnect")?;
    match rest.strip_prefix('<').and_then(|r| r.strip_suffix('>')) {
        Some(level) => Some(level.to_string()),
        None if rest.is_empty() => Some("Public".to_string()),
        None => None,
    }
}

fn applied(package: &Package, contract: &Contract, applies: &'static str) -> AppliedContract {
    let source = contract
        .location
        .as_ref()
        .and_then(|l| module_of(package, &l.path))
        .and_then(|m| m.source.get(contract.span.start..contract.span.end))
        .unwrap_or_default();
    AppliedContract {
        function: contract.function.clone(),
        applies,
        kind: contract.kind.as_str(),
        text: source.trim().to_string(),
        status: contract.status.as_str(),
    }
}

// ---- JSON ----------------------------------------------------------------

pub(crate) fn quoted(text: &str) -> String {
    format!("\"{}\"", json_escape(text))
}

pub(crate) fn strings(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|s| quoted(s)).collect();
    format!("[{}]", quoted.join(","))
}

pub(crate) fn optional(text: &Option<String>) -> String {
    text.as_ref()
        .map_or_else(|| "null".to_string(), |t| quoted(t))
}

pub(crate) fn span_json(span: Span) -> String {
    format!("{{\"start\":{},\"end\":{}}}", span.start, span.end)
}

fn binding_json(b: &Binding) -> String {
    format!(
        "{{\"name\":{},\"type\":{},\"span\":{}}}",
        quoted(&b.name),
        optional(&b.ty),
        span_json(b.span)
    )
}

fn std_name_json(n: &StdName) -> String {
    format!("{{\"name\":{},\"kind\":\"{}\"}}", quoted(&n.name), n.kind)
}

impl Context {
    /// The context as the JSON `docs/checker.md` documents: keys in this
    /// order, arrays one element per line, a trailing newline.
    pub fn to_json(&self) -> String {
        let lines = |items: Vec<String>| crate::json_lines(&items);
        let parameters = lines(self.parameters.iter().map(binding_json).collect());
        let locals = lines(self.locals.iter().map(binding_json).collect());
        let items = lines(
            self.items
                .iter()
                .map(|i| {
                    format!(
                        "{{\"name\":{},\"kind\":\"{}\",\"type\":{}}}",
                        quoted(&i.name),
                        i.kind,
                        optional(&i.ty)
                    )
                })
                .collect(),
        );
        let imports = lines(
            self.imports
                .iter()
                .map(|i| {
                    format!(
                        "{{\"path\":{},\"names\":{}}}",
                        quoted(&i.path),
                        strings(&i.names)
                    )
                })
                .collect(),
        );
        let prelude = lines(self.prelude.iter().map(std_name_json).collect());
        let modules = lines(
            self.std_modules
                .iter()
                .map(|m| {
                    let names: Vec<String> = m.names.iter().map(std_name_json).collect();
                    format!(
                        "{{\"module\":{},\"names\":[{}]}}",
                        quoted(&m.module),
                        names.join(",")
                    )
                })
                .collect(),
        );
        let capabilities = lines(
            self.capabilities
                .iter()
                .map(|c| {
                    format!(
                        "{{\"name\":{},\"kind\":\"{}\",\"type\":{},\"ceiling\":{},\"from\":{}}}",
                        quoted(&c.name),
                        c.kind,
                        optional(&c.ty),
                        optional(&c.ceiling),
                        optional(&c.from)
                    )
                })
                .collect(),
        );
        let contracts = lines(
            self.contracts
                .iter()
                .map(|c| {
                    format!(
                        "{{\"function\":{},\"applies\":\"{}\",\"kind\":\"{}\",\"text\":{},\"status\":\"{}\"}}",
                        quoted(&c.function),
                        c.applies,
                        c.kind,
                        quoted(&c.text),
                        c.status
                    )
                })
                .collect(),
        );
        let holes = lines(
            self.holes
                .iter()
                .map(|h| {
                    format!(
                        "{{\"span\":{},\"expected\":{},\"names\":{},\"capabilities\":{}}}",
                        span_json(h.span),
                        optional(&h.expected),
                        strings(&h.names),
                        strings(&h.capabilities)
                    )
                })
                .collect(),
        );
        format!(
            "{{\n  \"command\": \"context\",\n  \"function\": {},\n  \"path\": {},\n  \"at\": {},\n  \"span\": {},\n  \"signature\": {},\n  \"errors\": {},\n  \"parameters\": {parameters},\n  \"locals\": {locals},\n  \"items\": {items},\n  \"imports\": {imports},\n  \"prelude\": {prelude},\n  \"std\": {modules},\n  \"capabilities\": {capabilities},\n  \"contracts\": {contracts},\n  \"holes\": {holes}\n}}\n",
            quoted(&self.function),
            quoted(&self.path),
            self.at.map_or_else(
                || "null".to_string(),
                |a| format!(
                    "{{\"offset\":{},\"line\":{},\"column\":{}}}",
                    a.offset, a.line, a.column
                )
            ),
            span_json(self.span),
            quoted(&self.signature),
            self.errors
        )
    }

    /// The same facts as text, a heading and an indented list for each
    /// section; an empty section says `none`.
    pub fn to_human(&self) -> String {
        let mut out = format!(
            "function {} ({}, bytes {}..{})\nsignature: {}\n",
            self.function, self.path, self.span.start, self.span.end, self.signature
        );
        if let Some(at) = self.at {
            out.push_str(&format!(
                "at: {}:{}:{} (byte {})\n",
                self.path, at.line, at.column, at.offset
            ));
        }
        if self.errors > 0 {
            out.push_str(&format!(
                "errors: {} (what the checker could solve is shown)\n",
                self.errors
            ));
        }
        let typed = |name: &str, ty: &Option<String>| match ty {
            Some(ty) => format!("{name}: {ty}"),
            None => format!("{name}: (unknown)"),
        };
        let mut section = |title: &str, lines: Vec<String>| {
            out.push_str(&format!("\n{title}:\n"));
            if lines.is_empty() {
                out.push_str("  none\n");
            }
            for line in lines {
                out.push_str(&format!("  {line}\n"));
            }
        };
        section(
            "parameters",
            self.parameters
                .iter()
                .map(|b| typed(&b.name, &b.ty))
                .collect(),
        );
        section(
            "locals",
            self.locals.iter().map(|b| typed(&b.name, &b.ty)).collect(),
        );
        section(
            "items",
            self.items
                .iter()
                .map(|i| match &i.ty {
                    Some(ty) => format!("{} {}: {ty}", i.kind, i.name),
                    None => format!("{} {}", i.kind, i.name),
                })
                .collect(),
        );
        section(
            "imports",
            self.imports
                .iter()
                .map(|i| {
                    if i.names.is_empty() {
                        i.path.clone()
                    } else {
                        format!("{}.{{{}}}", i.path, i.names.join(", "))
                    }
                })
                .collect(),
        );
        section(
            "prelude",
            vec![self
                .prelude
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")],
        );
        section(
            "std",
            self.std_modules
                .iter()
                .map(|m| {
                    format!(
                        "{}: {}",
                        m.module,
                        m.names
                            .iter()
                            .map(|n| n.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })
                .collect(),
        );
        section(
            "capabilities",
            self.capabilities
                .iter()
                .map(|c| {
                    let mut line = typed(&c.name, &c.ty);
                    if let Some(ceiling) = &c.ceiling {
                        line.push_str(&format!(" (ceiling {ceiling})"));
                    }
                    if let Some(from) = &c.from {
                        line.push_str(&format!(" from {from}"));
                    }
                    line
                })
                .collect(),
        );
        section(
            "contracts",
            self.contracts
                .iter()
                .map(|c| format!("{} ({}, {}): {}", c.function, c.applies, c.status, c.text))
                .collect(),
        );
        section(
            "holes",
            self.holes
                .iter()
                .map(|h| {
                    let expected = h.expected.as_deref().unwrap_or("(unknown)");
                    format!(
                        "bytes {}..{}: expects {expected}; names of that type: {}; capabilities: {}",
                        h.span.start,
                        h.span.end,
                        or_none(&h.names),
                        or_none(&h.capabilities)
                    )
                })
                .collect(),
        );
        out
    }
}

fn or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}
