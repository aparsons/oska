// SPDX-License-Identifier: Apache-2.0
//! The capabilities `--target wasm32` cannot honour (ADR 0047, spec #974),
//! and the build-time refusal of a program that needs one.
//!
//! [`REFUSED`] is the one table. The checker reads it to refuse; the page
//! `docs/guide/cli-reference.md` (section "The `wasm32` refused set")
//! prints it, and `tests/wasm_refusal.rs` fails when the two differ.
//!
//! A program needs a capability when a function that `main` can reach,
//! `main` included, calls an intrinsic of a refused capability's type or
//! declares a parameter whose type holds one. The walk follows calls from
//! `main`, not the modules a program links, so a program that links
//! `std.http` and never calls it is not refused. A call through a trait
//! reaches every implementation of that method, and a closure's body
//! counts where the closure is written.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::ControlFlow;

use oska_syntax::{Diagnostic, Span};

use crate::program::{walk, Callee, Program, Type, TypeDeclKind, Visit};

/// One capability the `wasm32` target cannot honour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    /// The capability's type name, as the prelude declares it.
    pub capability: &'static str,
    /// Why WASI 0.1 cannot give it. One line, no `|`.
    pub reason: &'static str,
    /// What to do instead. One line, no `|`.
    pub fix: &'static str,
}

/// The refused set (ADR 0047), in the order the docs list it.
pub const REFUSED: [Refused; 7] = [
    Refused {
        capability: "HostConnect",
        reason: "Opens a connection to a host, and WASI 0.1 has no call to connect. The TLS client and `std.http` need it.",
        fix: "Do the network work in a native build, or hand the module its data on standard input or in a file.",
    },
    Refused {
        capability: "NetConnect",
        reason: "Opens connections, and WASI 0.1 has no call to connect.",
        fix: "Do the network work in a native build, or hand the module its data on standard input or in a file.",
    },
    Refused {
        capability: "Net",
        reason: "Grants connecting and listening, and WASI 0.1 has neither.",
        fix: "Do the network work in a native build, or hand the module its data on standard input or in a file.",
    },
    Refused {
        capability: "NetListen",
        reason: "Accepts connections, and WASI 0.1 has no call to listen.",
        fix: "Serve in a native build, or read the request from standard input.",
    },
    Refused {
        capability: "LoopbackListen",
        reason: "Listens on the loopback address, and WASI 0.1 has no call to listen; it can only accept a socket the host opened before the program started.",
        fix: "Serve in a native build, or read the request from standard input.",
    },
    Refused {
        capability: "Spawn",
        reason: "Starts a process (`std.proc`), and WASI 0.1 has no call that starts a process.",
        fix: "Run the other program from a native build, or do its work in Oska.",
    },
    Refused {
        capability: "Sched",
        reason: "Needs threads for channels and `select`, and WASI 0.1 has none.",
        fix: "Use a native build for channels and `select`.",
    },
];

/// The refused entry named `name`, as a type is named.
fn refused(name: &str) -> Option<&'static Refused> {
    REFUSED.iter().find(|r| r.capability == name)
}

/// Where a refused capability is needed.
struct Need {
    capability: &'static Refused,
    /// What needs it, such as "its call `HostConnect.connect`".
    what: String,
    /// The function that has it.
    function: String,
    /// Where the diagnostic points: the call in `main` that starts the way
    /// there, or the call or parameter in `main` itself.
    span: Span,
}

/// A refusal for each refused capability that `main` can reach, in the
/// order of [`REFUSED`]; empty when none is reached, or when the program
/// has no `main`. A callee or a type that the program does not hold is a
/// refusal too: the walk cannot tell what it needs, and a build must not
/// go on past what it did not see.
pub fn refusals(program: &Program) -> Vec<Diagnostic> {
    let mut found: BTreeMap<usize, Need> = BTreeMap::new();
    let mut unresolved: Vec<(String, Span)> = Vec::new();
    let mut reached = BTreeSet::new();
    // The function, and the span in `main` of the first call on the way.
    let mut queue: VecDeque<(&str, Span)> = VecDeque::new();
    let Some(main) = program.functions.get("main") else {
        return Vec::new();
    };
    reached.insert("main");
    queue.push_back(("main", main.span));
    while let Some((name, origin)) = queue.pop_front() {
        let function = &program.functions[name];
        let at_main = name == "main";
        for param in &function.params {
            match holds(&param.ty, program, &mut BTreeSet::new()) {
                Ok(Some(hit)) => record(
                    &mut found,
                    hit,
                    format!("its parameter `{}`", param.name),
                    name,
                    origin,
                ),
                Ok(None) => {}
                Err(ty) => unresolved.push((format!("the type `{ty}`"), origin)),
            }
        }
        let mut calls: Vec<(&Callee, Span)> = Vec::new();
        let _ = walk(&function.body, &mut |visit| {
            if let Visit::Callee(callee, span) = visit {
                calls.push((callee, span));
            }
            ControlFlow::<()>::Continue(())
        });
        for (callee, span) in calls {
            let here = if at_main { span } else { origin };
            match callee {
                Callee::Intrinsic(intrinsic) => {
                    let type_name = intrinsic.as_str().split('.').next().unwrap_or_default();
                    if let Some(hit) = refused(type_name) {
                        record(
                            &mut found,
                            hit,
                            format!("its call `{}`", intrinsic.as_str()),
                            name,
                            here,
                        );
                    }
                }
                Callee::Function(callee) => {
                    match program.functions.get_key_value(callee.as_str()) {
                        Some((key, _)) => {
                            if reached.insert(key.as_str()) {
                                queue.push_back((key.as_str(), here));
                            }
                        }
                        None => unresolved.push((format!("the function `{callee}`"), here)),
                    }
                }
                Callee::Trait { trait_name, method } => {
                    let tail = format!(" as {trait_name}>.{method}");
                    for key in program.functions.keys() {
                        if key.starts_with('<') && key.ends_with(&tail) && reached.insert(key) {
                            queue.push_back((key, here));
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<Diagnostic> = found.into_values().map(diagnostic).collect();
    out.extend(unresolved.into_iter().map(|(what, span)| {
        Diagnostic::new(
            crate::codes::WASM_REFUSED,
            format!(
                "`--target wasm32` cannot tell what the program needs: {what} is not in the program. This is a compiler fault, not a fault in the program. Fix: Report it, and build for a native platform meanwhile."
            ),
            span,
        )
    }));
    out
}

/// Keep the first need of each capability.
fn record(
    found: &mut BTreeMap<usize, Need>,
    capability: &'static Refused,
    what: String,
    function: &str,
    span: Span,
) {
    #[expect(
        clippy::expect_used,
        reason = "`capability` came from the `REFUSED` table, so its entry is in it"
    )]
    let index = REFUSED
        .iter()
        .position(|r| r.capability == capability.capability)
        .expect("an entry of the table");
    found.entry(index).or_insert(Need {
        capability,
        what,
        function: function.to_string(),
        span,
    });
}

/// The refused capability that a value of `ty` can hold: the type itself,
/// a type argument, a field of a struct or an enum variant, or what a
/// function value takes or returns. `Err` names a type that the program
/// does not hold.
fn holds<'p>(
    ty: &'p Type,
    program: &'p Program,
    seen: &mut BTreeSet<&'p str>,
) -> Result<Option<&'static Refused>, &'p str> {
    match ty {
        Type::Named { name, args } => {
            // A length written as a type argument (`CryptoKey<4032>`) is a
            // number, not a type of the program.
            if name.bytes().all(|b| b.is_ascii_digit()) && !name.is_empty() {
                return Ok(None);
            }
            if let Some(hit) = refused(name) {
                return Ok(Some(hit));
            }
            if let Some(hit) = first_of(args, program, seen)? {
                return Ok(Some(hit));
            }
            if !seen.insert(name.as_str()) {
                return Ok(None);
            }
            let Some(decl) = program.types.get(name) else {
                return Err(name);
            };
            match &decl.kind {
                TypeDeclKind::Struct(fields) => {
                    let types: Vec<&Type> = fields.iter().map(|f| &f.ty).collect();
                    first_of(types, program, seen)
                }
                TypeDeclKind::Enum(variants) => {
                    let types: Vec<&Type> = variants
                        .iter()
                        .flat_map(|v| &v.fields)
                        .map(|f| &f.ty)
                        .collect();
                    first_of(types, program, seen)
                }
            }
        }
        Type::Fn { params, ret, .. } => {
            first_of(params.iter().chain(std::iter::once(&**ret)), program, seen)
        }
        _ => Ok(None),
    }
}

/// The first refused capability that one of `types` can hold.
fn first_of<'p>(
    types: impl IntoIterator<Item = &'p Type>,
    program: &'p Program,
    seen: &mut BTreeSet<&'p str>,
) -> Result<Option<&'static Refused>, &'p str> {
    for ty in types {
        if let Some(hit) = holds(ty, program, seen)? {
            return Ok(Some(hit));
        }
    }
    Ok(None)
}

/// The error for one need.
fn diagnostic(need: Need) -> Diagnostic {
    let Refused {
        capability,
        reason,
        fix,
    } = *need.capability;
    let function = need.function.strip_prefix("pkg.").unwrap_or(&need.function);
    let who = if function == "main" {
        "`main`".to_string()
    } else {
        format!("`{function}`, which `main` reaches,")
    };
    Diagnostic::new(
        crate::codes::WASM_REFUSED,
        format!(
            "`--target wasm32` cannot honour the capability `{capability}`: {who} needs it through {}. {reason} Fix: {fix}",
            need.what
        ),
        need.span,
    )
}
