// SPDX-License-Identifier: Apache-2.0
//! The contract report: every `requires` and `ensures` clause of a
//! function, `impl` method or trait method, with its **contract status**
//! (ADR 0045). Only `runtime-checked` is produced; `proved` and
//! `counterexample` are reserved for a prover that a separate spec may
//! add, so a consumer written now accepts all three.

use oska_syntax::ast::{FnDecl, Item, ItemKind, Module};
use oska_syntax::{json_escape, Location, Span};

use crate::authority::impl_method_name;
use crate::items::Items;
use crate::link::Modules;
use crate::path_json;

/// What the checker knows about one contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractStatus {
    /// Evaluated each time the function runs; a false result panics.
    RuntimeChecked,
    /// Shown to hold for every input that meets the `requires` clauses.
    /// Reserved: nothing produces it yet.
    Proved,
    /// An input that breaks the contract was found. Reserved.
    Counterexample,
}

impl ContractStatus {
    /// Every status, in the order the report's counts list them.
    pub const ALL: [ContractStatus; 3] = [
        ContractStatus::RuntimeChecked,
        ContractStatus::Proved,
        ContractStatus::Counterexample,
    ];

    /// The status as the report spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            ContractStatus::RuntimeChecked => "runtime-checked",
            ContractStatus::Proved => "proved",
            ContractStatus::Counterexample => "counterexample",
        }
    }

    /// The status a report spelled `text`; `None` for any other text.
    pub fn parse(text: &str) -> Option<ContractStatus> {
        ContractStatus::ALL.into_iter().find(|s| s.as_str() == text)
    }
}

/// Which clause a contract is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractKind {
    Requires,
    Ensures,
}

impl ContractKind {
    /// The kind as the report spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            ContractKind::Requires => "requires",
            ContractKind::Ensures => "ensures",
        }
    }
}

/// One contract clause in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    /// The function or method the clause is on, named as in `functions`.
    pub function: String,
    pub kind: ContractKind,
    pub status: ContractStatus,
    /// The clause: its keyword and condition.
    pub span: Span,
    /// The file the clause is in, named by a package check.
    pub location: Option<Location>,
}

impl Contract {
    /// Render as a single-line JSON object, with a `path` before `span`
    /// when the contract names its file.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"function\":\"{}\",\"kind\":\"{}\",{}\"span\":{{\"start\":{},\"end\":{}}},\"status\":\"{}\"}}",
            json_escape(&self.function),
            self.kind.as_str(),
            path_json(&self.location),
            self.span.start,
            self.span.end,
            self.status.as_str()
        )
    }
}

/// The number of `contracts` with each status, as the report's
/// `contract_counts` object: every status is a key, even at zero.
pub fn counts_json(contracts: &[Contract]) -> String {
    let fields: Vec<String> = ContractStatus::ALL
        .iter()
        .map(|status| {
            let n = contracts.iter().filter(|c| c.status == *status).count();
            format!("\"{}\":{n}", status.as_str())
        })
        .collect();
    format!("{{{}}}", fields.join(","))
}

/// Every contract of `module`, in source order, as the authority report
/// walks it. A trait's contracts are listed once, on the trait method;
/// an `impl` lists only the clauses it writes itself.
pub fn report(module: &Module, items: &Items, modules: &Modules) -> Vec<Contract> {
    let mut out = Vec::new();
    for item in module
        .items
        .iter()
        .filter(|i| !modules.in_std(i.span.start))
    {
        match &item.kind {
            ItemKind::Fn(f) => {
                let name = modules.function_name(item.span.start, None, &f.name.name);
                clauses(&name, f, &mut out);
            }
            ItemKind::Impl(imp) => {
                for method in &imp.methods {
                    if let ItemKind::Fn(f) = &method.kind {
                        let name = impl_method_name(modules, items, item, imp, method, f);
                        clauses(&name, f, &mut out);
                    }
                }
            }
            ItemKind::Trait(t) => {
                for method in &t.methods {
                    let Item {
                        kind: ItemKind::Fn(f),
                        ..
                    } = method
                    else {
                        continue;
                    };
                    let name =
                        modules.function_name(method.span.start, Some(&t.name.name), &f.name.name);
                    clauses(&name, f, &mut out);
                }
            }
            _ => {}
        }
    }
    out
}

fn clauses(function: &str, f: &FnDecl, out: &mut Vec<Contract>) {
    let mut push = |kind, span| {
        out.push(Contract {
            function: function.to_string(),
            kind,
            status: ContractStatus::RuntimeChecked,
            span,
            location: None,
        })
    };
    for r in &f.requires {
        push(ContractKind::Requires, r.span);
    }
    for e in &f.ensures {
        push(ContractKind::Ensures, e.span);
    }
}
