// SPDX-License-Identifier: Apache-2.0
//! `oskac audit`: each package of a package's dependency graph with its
//! version, its own authority and the approvals of the direct dependencies
//! that reach it, and whether each covers it (ADR 0041, ADR 0042, #934).
//!
//! The package is checked as `oskac check` does, so a graph with a
//! diagnostic is refused with it, and the cached packages are verified
//! against `oska.lock`. Audit never writes the lockfile or the cache.

use std::collections::BTreeSet;
use std::process::ExitCode;

use oska_check::{AuditEntry, CheckOptions};

use crate::cli::USAGE;
use crate::package::{self, Loaded, Target};
use crate::target::{refuse, Command};

/// `oskac audit [path]`: the dependencies of the package in `path` (the
/// current directory with none).
pub(crate) fn command(path: Option<&str>, json: bool) -> ExitCode {
    let dir = match package::target(path) {
        Target::Dir(dir) => dir,
        Target::File(_) => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (package, refused) = match package::load(&dir, "audit") {
        Loaded::Package {
            package, refused, ..
        } => (package, refused),
        Loaded::Refused(diagnostics) => {
            return refuse(Command::Check(None), diagnostics, json, &dir);
        }
        Loaded::Unreadable(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let report = package::check(&package, &refused, CheckOptions::default());
    if !report.diagnostics.is_empty() {
        return refuse(Command::Check(None), report.diagnostics, json, &dir);
    }
    let manifest = package
        .manifest
        .as_deref()
        .and_then(|text| oska_check::parse_manifest(oska_check::MANIFEST_PATH, text).ok());
    let entries = match &manifest {
        Some(manifest) => {
            let own = oska_check::package_authorities(&report, &package.dependencies);
            oska_check::audit_dependencies(manifest, &package.dependencies, &own)
        }
        None => Vec::new(),
    };
    if json {
        outln!("{}", to_json(&entries));
    } else {
        out!("{}", to_human(&entries));
    }
    ExitCode::SUCCESS
}

fn kinds(kinds: &[String]) -> String {
    if kinds.is_empty() {
        "pure".to_string()
    } else {
        kinds.join(", ")
    }
}

fn to_human(entries: &[AuditEntry]) -> String {
    if entries.is_empty() {
        return "no dependencies\n".to_string();
    }
    let mut out = String::new();
    for e in entries {
        out.push_str(&format!("{}@{}\n", e.url, e.version));
        out.push_str(&format!("  authority: {}\n", kinds(&e.authority)));
        for a in &e.approvals {
            let approved = if a.approved.is_empty() {
                "nothing".to_string()
            } else {
                a.approved.join(", ")
            };
            out.push_str(&format!(
                "  approved by `{}`: {approved} ({})\n",
                a.alias,
                if a.covers { "covers" } else { "does not cover" }
            ));
        }
    }
    out
}

fn string_array(items: &[String]) -> String {
    let items: BTreeSet<&String> = items.iter().collect();
    let quoted: Vec<String> = items
        .iter()
        .map(|i| format!("\"{}\"", oska_syntax::json_escape(i)))
        .collect();
    format!("[{}]", quoted.join(","))
}

/// `{"dependencies":[{"package":..,"version":..,"authority":[..],
/// "approvals":[{"alias":..,"approved":[..],"covers":..}]}]}`.
fn to_json(entries: &[AuditEntry]) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|e| {
            let approvals: Vec<String> = e
                .approvals
                .iter()
                .map(|a| {
                    format!(
                        "{{\"alias\":\"{}\",\"approved\":{},\"covers\":{}}}",
                        oska_syntax::json_escape(&a.alias),
                        string_array(&a.approved),
                        a.covers
                    )
                })
                .collect();
            format!(
                "{{\"package\":\"{}\",\"version\":\"{}\",\"authority\":{},\"approvals\":[{}]}}",
                oska_syntax::json_escape(&e.url),
                oska_syntax::json_escape(&e.version),
                string_array(&e.authority),
                approvals.join(",")
            )
        })
        .collect();
    format!("{{\"dependencies\":[{}]}}", items.join(","))
}
