// SPDX-License-Identifier: Apache-2.0
//! The embedded prelude: Oska source, parsed once in prelude mode.

use std::sync::OnceLock;

use oska_syntax::ast::{Item, ItemKind, Module};
use oska_syntax::TokenKind;

/// The prelude's source text. Read `prelude.osk` for what is in scope.
pub const SOURCE: &str = include_str!("prelude.osk");

/// Primitive types, which the checker builds in rather than the prelude
/// declaring them.
pub const PRIMITIVES: &[&str] = &[
    "Int", "I8", "I16", "I32", "I64", "U8", "U16", "U32", "U64", "Float", "Bool", "String",
];

/// A `std.*` module, which a module sees only once it imports it with
/// `use`. Add a module with an entry here and a `std/*.osk` file.
///
/// Most are prelude declarations, written in prelude mode like
/// `prelude.osk`, whose functions the runtime implements. A module
/// [`written in Oska`](StdModule::written_in_oska), such as `std.json`, is
/// ordinary Oska source instead: a program that imports it is checked and
/// run with the module's text as one more module of the program
/// (`link.rs`), so the checker, both backends and the differential suite
/// cover it as they cover user code.
pub struct StdModule {
    /// The path written after `use`, such as `std.sql`.
    pub path: &'static str,
    pub source: &'static str,
    /// The sink literal this module provides, if it is a sink module.
    pub sink_literal: Option<SinkLiteral>,
    /// The module is Oska source with bodies, parsed as user code, not
    /// prelude declarations.
    pub written_in_oska: bool,
}

/// A sink literal's tag and the type of a literal with that tag: with
/// `use std.sql`, `sql"..."` is an `SqlLiteral`.
pub struct SinkLiteral {
    pub tag: &'static str,
    /// A struct its module declares.
    pub ty: &'static str,
}

/// Every `std.*` module that `use` can import.
pub static STD_MODULES: &[StdModule] = &[
    StdModule {
        path: "std.sql",
        source: include_str!("std/sql.osk"),
        sink_literal: Some(SinkLiteral {
            tag: "sql",
            ty: "SqlLiteral",
        }),
        written_in_oska: false,
    },
    StdModule {
        path: "std.proc",
        source: include_str!("std/proc.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.budget",
        source: include_str!("std/budget.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.sched",
        source: include_str!("std/sched.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.approval",
        source: include_str!("std/approval.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.test",
        source: include_str!("std/test.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.llm",
        source: include_str!("std/llm.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.html",
        source: include_str!("std/html.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
    StdModule {
        path: "std.sha2",
        source: include_str!("std/sha2.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.sha3",
        source: include_str!("std/sha3.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.mlkem",
        source: include_str!("std/mlkem.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.hybrid",
        source: include_str!("std/hybrid.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.kem",
        source: include_str!("std/kem.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.composite",
        source: include_str!("std/composite.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.mldsa",
        source: include_str!("std/mldsa.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.net_error",
        source: include_str!("std/net_error.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.dns",
        source: include_str!("std/dns.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.base64url",
        source: include_str!("std/base64url.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.jws",
        source: include_str!("std/jws.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.acme",
        source: include_str!("std/acme.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.hmac",
        source: include_str!("std/hmac.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.ed25519",
        source: include_str!("std/ed25519.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.montgomery",
        source: include_str!("std/montgomery.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.ecdsa",
        source: include_str!("std/ecdsa.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.p256_ops",
        source: include_str!("std/p256_ops.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.p256",
        source: include_str!("std/p256.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.rsa",
        source: include_str!("std/rsa.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.x509",
        source: include_str!("std/x509.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.x509_csr",
        source: include_str!("std/x509_csr.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.x509_roots",
        source: include_str!("std/x509_roots.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.sshsig",
        source: include_str!("std/sshsig.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.x25519",
        source: include_str!("std/x25519.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.hkdf",
        source: include_str!("std/hkdf.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.chacha20poly1305",
        source: include_str!("std/chacha20poly1305.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.aes128gcm",
        source: include_str!("std/aes128gcm.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.tls",
        source: include_str!("std/tls.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.http",
        source: include_str!("std/http.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.json",
        source: include_str!("std/json.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.block",
        source: include_str!("std/block.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.deque",
        source: include_str!("std/deque.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.sorted",
        source: include_str!("std/sorted.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.map",
        source: include_str!("std/map.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.store",
        source: include_str!("std/store.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.core",
        source: include_str!("std/core.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.math",
        source: include_str!("std/math.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.tzdata",
        source: include_str!("std/tzdata.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.time",
        source: include_str!("std/time.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.set",
        source: include_str!("std/set.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.regex",
        source: include_str!("std/regex.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.mcp",
        source: include_str!("std/mcp.osk"),
        sink_literal: None,
        written_in_oska: true,
    },
    StdModule {
        path: "std.embedded",
        source: include_str!("std/embedded.osk"),
        sink_literal: None,
        written_in_oska: false,
    },
];

/// The `std` modules written in Oska whose `pub` names are prelude names:
/// a program uses them with no `use`, as it uses `List`. The module is
/// still `std.*` source, written in Oska and run by both backends, so it
/// is joined to a program only when the program's code writes one of the
/// names and does not declare it itself (a program that never says `Map`
/// or `Entry` is unchanged). A type, enum or trait that a program declares
/// wins over the prelude's name (ADR 0052); `use std.map` still works, and
/// `std.map.Map` names the prelude's own.
pub const PRELUDE_STD: &[(&str, &[&str])] = &[
    ("std.map", &["Map", "Entry"]),
    ("std.set", &["Set"]),
    ("std.deque", &["Deque"]),
    ("std.sorted", &["SortedMap", "SortedSet", "SortedEntry"]),
];

/// The methods whose bodies are Oska functions of `std.core` (ADR 0034),
/// by type: `List` (functions `list_<name>`), `Option` (`option_<name>`)
/// and `Result` (`result_<name>`). The prelude declares each body-less; a
/// call of one resolves to that function of `std.core`, so a program whose
/// text calls one is joined to the module.
pub const CORE_METHODS: &[(&str, &[&str])] = &[
    ("Array", &["to_bytes", "from_list", "from_bytes"]),
    (
        "List",
        &[
            "filter",
            "par_map",
            "fold",
            "any",
            "all",
            "find",
            "contains",
            "first",
            "last",
            "is_empty",
            "reverse",
            "concat",
            "sorted",
            "sorted_by",
            "sort",
        ],
    ),
    (
        "Option",
        &["map", "and_then", "unwrap_or_else", "is_none", "filter"],
    ),
    (
        "Result",
        &[
            "map",
            "map_err",
            "and_then",
            "unwrap_or_else",
            "is_err",
            "ok",
            "err",
        ],
    ),
];

/// The `std.core` function that the prelude method `Type.method` calls,
/// by its key in a program, if its body is in `std.core`.
pub fn core_function(type_name: &str, method: &str) -> Option<String> {
    // `sort` changes its receiver: it is `list_sorted`, with the result
    // assigned back (`program/lower.rs`).
    let function = if type_name == "List" && method == "sort" {
        "sorted"
    } else {
        method
    };
    CORE_METHODS
        .iter()
        .find(|(ty, methods)| *ty == type_name && methods.contains(&method))
        .map(|_| format!("pkg.std.core.{}_{function}", type_name.to_lowercase()))
}

/// Whether `source` writes a call of a method named `name`: `.name`, with
/// blanks allowed after the dot. Errs toward yes.
fn calls_method(source: &str, name: &str) -> bool {
    let is_name_char = |c: char| c.is_alphanumeric() || c == '_';
    source.match_indices(name).any(|(at, _)| {
        !source[at + name.len()..]
            .chars()
            .next()
            .is_some_and(is_name_char)
            && source[..at].trim_end().ends_with('.')
    })
}

/// The names of module `path` that the prelude brings into every module.
pub fn prelude_names(path: &str) -> &'static [&'static str] {
    PRELUDE_STD
        .iter()
        .find(|(module, _)| *module == path)
        .map_or(&[], |(_, names)| names)
}

/// Whether `name` is a prelude name of module `path`.
pub fn is_prelude_name(path: &str, name: &str) -> bool {
    prelude_names(path).contains(&name)
}

/// Whether `source` writes the identifier `name`, in code, a comment or a
/// string: a cheap test that errs toward yes.
fn mentions(source: &str, name: &str) -> bool {
    let is_name_char = |c: char| c.is_alphanumeric() || c == '_';
    source.match_indices(name).any(|(at, _)| {
        !source[..at].chars().next_back().is_some_and(is_name_char)
            && !source[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_name_char)
    })
}

/// The identifiers of a source's code, and the text of each of its strings
/// with interpolation.
type Lexed = Option<(std::collections::HashSet<String>, Vec<String>)>;

fn lex_words(source: &str) -> Lexed {
    oska_syntax::lex(source).ok().map(|tokens| {
        let mut idents = std::collections::HashSet::new();
        let mut texts = Vec::new();
        for token in tokens {
            match token.kind {
                TokenKind::Ident(word) => {
                    idents.insert(word);
                }
                TokenKind::Str(text) if text.contains('{') => texts.push(text),
                _ => {}
            }
        }
        (idents, texts)
    })
}

/// The compiled-in sources that write a prelude name ([`PRELUDE_STD`]) in
/// a comment or a plain string and nowhere in code, as `(module, name)`.
/// Lexing `std.rt` or a `std` module, each as large as a program, for every
/// check was most of the time of a plain `oskac build`, so for these
/// sources the text decides, less this list. A test checks it against the
/// lexer: when it fails, a comment of that module now names, or no longer
/// names, a prelude name; fix the list.
const OUTSIDE_CODE: &[(&str, &str)] = &[
    ("std.rt", "Map"),
    ("std.p256_ops", "Entry"),
    ("std.sorted", "Set"),
    ("std.map", "Set"),
    ("std.store", "Set"),
];

/// The module path of `source`, when it is the text of `std.rt` or of a
/// `std` module.
fn compiled_in(source: &str) -> Option<&'static str> {
    if source == crate::toolchain::RT_SOURCE {
        return Some("std.rt");
    }
    STD_MODULES
        .iter()
        .find(|m| m.source == source)
        .map(|m| m.path)
}

/// What the code of a source writes, lexed once: its identifiers, and the
/// text of each string with interpolation (`{Map.new()}` is code). A
/// comment and a plain string are not in it.
struct Written<'s> {
    source: &'s str,
    /// `None` when the source does not lex: then the text decides.
    words: std::cell::OnceCell<Lexed>,
}

impl<'s> Written<'s> {
    fn of(source: &'s str) -> Written<'s> {
        Written {
            source,
            words: std::cell::OnceCell::new(),
        }
    }

    fn lexed(&self) -> &Lexed {
        self.words.get_or_init(|| lex_words(self.source))
    }

    /// Whether the code names the prelude name `name` that `module` does
    /// not declare: a program's own declaration wins over the prelude
    /// (ADR 0052), so it needs no module.
    fn names(&self, module: &Module, name: &str) -> bool {
        if module
            .items
            .iter()
            .any(|item| item_name(item) == Some(name) && !matches!(item.kind, ItemKind::Fn(_)))
        {
            return false;
        }
        // The text is a cheap first test; only a source that writes the
        // word anywhere is lexed.
        if !mentions(self.source, name) {
            return false;
        }
        if let Some(path) = compiled_in(self.source) {
            return !OUTSIDE_CODE.contains(&(path, name));
        }
        match self.lexed() {
            None => mentions(self.source, name),
            Some((idents, texts)) => {
                idents.contains(name) || texts.iter().any(|t| mentions(t, name))
            }
        }
    }
}

/// The `std` modules written in Oska that `module`, parsed from `source`,
/// uses: those it imports, in the order of their first `use`, then those
/// whose prelude names `source` writes ([`PRELUDE_STD`]).
pub fn oska_std_imports(module: &Module, source: &str) -> Vec<&'static StdModule> {
    let mut found: Vec<&'static StdModule> = Vec::new();
    for item in &module.items {
        let ItemKind::Use(u) = &item.kind else {
            continue;
        };
        let path: Vec<&str> = u.path.iter().map(|s| s.name.as_str()).collect();
        let Some(std) = std_module(&path.join(".")) else {
            continue;
        };
        if std.written_in_oska && !found.iter().any(|m| m.path == std.path) {
            found.push(std);
        }
    }
    let written = Written::of(source);
    for (path, names) in PRELUDE_STD {
        let Some(std) = std_module(path) else {
            continue;
        };
        if !found.iter().any(|m| m.path == std.path)
            && names.iter().any(|n| written.names(module, n))
        {
            found.push(std);
        }
    }
    if !found.iter().any(|m| m.path == "std.core")
        && CORE_METHODS
            .iter()
            .any(|(_, names)| names.iter().any(|n| calls_method(source, n)))
    {
        if let Some(std) = std_module("std.core") {
            found.push(std);
        }
    }
    found
}

/// The `std.*` module at `path`.
pub fn std_module(path: &str) -> Option<&'static StdModule> {
    STD_MODULES.iter().find(|m| m.path == path)
}

/// The module whose sink literal has `tag`.
pub fn sink_module(tag: &str) -> Option<&'static StdModule> {
    STD_MODULES
        .iter()
        .find(|m| m.sink_literal.as_ref().is_some_and(|s| s.tag == tag))
}

/// The sink literal whose type is named `ty`, such as `sql` for
/// `SqlLiteral`.
pub fn sink_literal_typed(ty: &str) -> Option<&'static SinkLiteral> {
    STD_MODULES
        .iter()
        .filter_map(|m| m.sink_literal.as_ref())
        .find(|s| s.ty == ty)
}

/// One cell for each of `STD_MODULES`, filled when its module is first
/// asked for.
fn parsed_cells() -> &'static [OnceLock<Module>] {
    static MODULES: OnceLock<Vec<OnceLock<Module>>> = OnceLock::new();
    MODULES.get_or_init(|| STD_MODULES.iter().map(|_| OnceLock::new()).collect())
}

/// How many `std` modules this process has parsed so far.
pub fn parsed_std_modules() -> usize {
    parsed_cells()
        .iter()
        .filter(|cell| cell.get().is_some())
        .count()
}

impl StdModule {
    /// The module's declarations, parsed once.
    pub fn module(&self) -> &'static Module {
        // One cell for each module, so asking for one parses that one: a
        // check of a program asks for the few it imports, and parsing
        // every `std` module for it was most of its time.
        let modules = parsed_cells();
        #[expect(
            clippy::expect_used,
            reason = "`STD_MODULES` lists every `StdModule`, and `self` is one of them"
        )]
        let index = STD_MODULES
            .iter()
            .position(|m| m.path == self.path)
            .expect("every std module is in STD_MODULES");
        modules[index].get_or_init(|| match oska_syntax::parse_prelude(self.source) {
            Ok(module) => module,
            #[expect(
                clippy::panic,
                reason = "the embedded std source is compiled in, so it is never untrusted input, and a test parses every module"
            )]
            Err(err) => panic!("the embedded `{}` should parse: {err}", self.path),
        })
    }

    /// The names of the module's `pub` functions, types, and traits: what
    /// a `use` brace group may name.
    pub fn exports(&self) -> Vec<&'static str> {
        self.module()
            .items
            .iter()
            .filter(|item| item.is_public())
            .filter_map(item_name)
            .collect()
    }

    /// Whether the module exports `name`.
    pub fn exports_name(&self, name: &str) -> bool {
        self.exports().contains(&name)
    }

    /// Every function, type, and trait name the module declares, `pub` or
    /// not.
    pub fn declared(&self) -> Vec<&'static str> {
        self.module().items.iter().filter_map(item_name).collect()
    }

    /// The name a plain `use` binds: the path's last segment, as `sql`
    /// for `std.sql`.
    pub fn name(&self) -> &'static str {
        self.path.rsplit('.').next().unwrap_or(self.path)
    }
}

/// The function, type, or trait name `item` declares.
pub fn item_name(item: &Item) -> Option<&str> {
    match &item.kind {
        ItemKind::Fn(f) => Some(f.name.name.as_str()),
        ItemKind::Struct(s) => Some(s.name.name.as_str()),
        ItemKind::Enum(e) => Some(e.name.name.as_str()),
        ItemKind::Trait(t) => Some(t.name.name.as_str()),
        _ => None,
    }
}

/// Prelude functions that only a `std` module written in Oska can name
/// (ADR 0052): a user program that names one gets the unknown-name error.
pub const STD_ONLY: &[&str] = &["map_entry_limit", "map_probe_limit", "deque_item_limit"];

/// Prelude functions that `--release` rejects.
pub const DBG: &str = "dbg";
pub const TODO: &str = "todo";

/// The items of the prelude and of every `std.*` module, for what the
/// toolchain knows about a type whichever module declares it.
pub fn all_items() -> impl Iterator<Item = &'static Item> {
    module()
        .items
        .iter()
        .chain(STD_MODULES.iter().flat_map(|m| m.module().items.iter()))
}

/// The items of the prelude and of the `std` modules that write a
/// `#[capability]` attribute, the only ones that can declare a built-in
/// capability. A module whose text has no such attribute is not parsed.
pub fn capability_items() -> impl Iterator<Item = &'static Item> {
    module().items.iter().chain(
        STD_MODULES
            .iter()
            .filter(|m| m.source.contains("#[capability]"))
            .flat_map(|m| m.module().items.iter()),
    )
}

/// The parsed prelude.
pub fn module() -> &'static Module {
    static MODULE: OnceLock<Module> = OnceLock::new();
    MODULE.get_or_init(|| match oska_syntax::parse_prelude(SOURCE) {
        Ok(module) => module,
        #[expect(
            clippy::panic,
            reason = "the embedded prelude source is compiled in, so it is never untrusted input, and a test parses it"
        )]
        Err(err) => panic!("the embedded prelude should parse: {err}"),
    })
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use crate::{collect::Decls, resolve};

    #[test]
    fn the_text_of_a_compiled_in_source_decides_less_outside_code() {
        let mut sources = vec![("std.rt", crate::toolchain::RT_SOURCE)];
        sources.extend(super::STD_MODULES.iter().map(|m| (m.path, m.source)));
        for (path, source) in sources {
            let written = super::Written::of(source);
            for (_, names) in super::PRELUDE_STD {
                for name in *names {
                    let in_code = match written.lexed() {
                        None => true,
                        Some((idents, texts)) => {
                            idents.contains(*name) || texts.iter().any(|t| super::mentions(t, name))
                        }
                    };
                    let decided = super::mentions(source, name)
                        && !super::OUTSIDE_CODE.contains(&(path, *name));
                    assert_eq!(
                        decided, in_code,
                        "{path} and `{name}`: `OUTSIDE_CODE` is out of date"
                    );
                }
            }
        }
    }

    #[test]
    fn every_name_in_the_prelude_resolves() {
        let empty = oska_syntax::parse_module("").expect("empty module");
        let mut diagnostics = Vec::new();
        let decls = Decls::collect(&empty, &mut diagnostics);
        resolve::prelude_module(super::module(), &decls, &mut diagnostics);
        let found: Vec<String> = diagnostics
            .iter()
            .map(|d| format!("{d}: {:?}", &super::SOURCE[d.span.start..d.span.end]))
            .collect();
        assert!(found.is_empty(), "prelude.osk: {found:#?}");
    }

    #[test]
    fn every_name_in_each_std_module_resolves_once_imported() {
        for std in super::STD_MODULES {
            // A module written in Oska sees the `std` modules it imports,
            // as a program that imports it does; it is also checked whole,
            // linked with them, as that program is.
            let mut uses = vec![std.path];
            if std.written_in_oska {
                // A module with prelude names cannot be checked as a
                // file: its own declarations would clash with the
                // prelude names that the program it is joined to sees.
                // Programs that use it check it (`tests/map_prelude.rs`).
                if super::prelude_names(std.path).is_empty() {
                    let report = crate::check_module(&crate::without_std_attributes(std.source));
                    assert!(
                        report.diagnostics.is_empty(),
                        "{}: {:#?}",
                        std.path,
                        report.diagnostics
                    );
                }
                let result = oska_syntax::parse_std_module_result_at(std.source, 0);
                assert!(
                    result.errors.is_empty(),
                    "{}: {:?}",
                    std.path,
                    result.errors
                );
                let ast = result.module;
                uses.extend(
                    super::oska_std_imports(&ast, std.source)
                        .iter()
                        .map(|m| m.path)
                        .filter(|path| *path != std.path),
                );
                // A module it imports that is not written in Oska (a
                // signature-only one such as `std.approval`) is visible too.
                for item in &ast.items {
                    if let oska_syntax::ast::ItemKind::Use(u) = &item.kind {
                        let path: Vec<&str> = u.path.iter().map(|s| s.name.as_str()).collect();
                        if let Some(m) = super::std_module(&path.join(".")) {
                            if !m.written_in_oska && !uses.contains(&m.path) {
                                uses.push(m.path);
                            }
                        }
                    }
                }
            }
            let importer: String = uses.iter().map(|path| format!("use {path}\n")).collect();
            let importer = oska_syntax::parse_module(&importer).expect("a use parses");
            let mut diagnostics = Vec::new();
            let decls = Decls::collect(&importer, &mut diagnostics);
            resolve::prelude_module(std.module(), &decls, &mut diagnostics);
            let found: Vec<String> = diagnostics
                .iter()
                .map(|d| format!("{d}: {:?}", &std.source[d.span.start..d.span.end]))
                .collect();
            assert!(found.is_empty(), "{}: {found:#?}", std.path);
        }
    }

    #[test]
    fn each_sink_literal_type_is_exported_by_its_module() {
        for std in super::STD_MODULES {
            if let Some(literal) = &std.sink_literal {
                assert!(
                    std.exports_name(literal.ty),
                    "{} does not export `{}`",
                    std.path,
                    literal.ty
                );
            }
        }
    }
}
