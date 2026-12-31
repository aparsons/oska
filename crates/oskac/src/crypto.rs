// SPDX-License-Identifier: Apache-2.0
//! `oskac crypto`: the crypto report of a program, a CycloneDX 1.6 CBOM,
//! and the crypto baseline (ADR 0062, ticket #1371).
//!
//! The report lists each algorithm and parameter set the program's own
//! code can reach through the static call graph, with the call sites, the
//! NIST post-quantum security level, whether a quantum computer breaks it,
//! the algorithm policy's verdict at the date of the check (the system
//! clock's, or `--today`) and, when a function called for it takes the
//! `Random` capability (hedged signing, say), that it does. `--update-baseline=<file>` writes the report;
//! `--baseline=<file>` compares it with a saved one and exits with 3 when
//! anything differs: an algorithm added or removed, or its level, quantum
//! status or verdict changed. A call site moving is no difference.

use crate::authority::Gate;
use crate::json::{quote, Json};
use oska_check::crypto_policy::{self, Reached, Verdict};
use oska_check::CheckOptions;
use oska_syntax::Diagnostic;
use std::collections::BTreeMap;
use std::process::ExitCode;

/// One algorithm of the report, with where it is reached.
struct Entry {
    name: String,
    family: String,
    set: String,
    level: u8,
    vulnerable: bool,
    verdict: Verdict,
    /// Whether a call of it here takes the `Random` capability.
    random: bool,
    /// `(path, line, column, function)`, in order.
    sites: Vec<(String, usize, usize, String)>,
}

/// The `primitive` of CycloneDX's algorithm properties.
fn primitive(family: &str) -> &'static str {
    match family {
        "ML-KEM" => "kem",
        "X25519" | "ECDH P-256" => "key-agree",
        _ => "signature",
    }
}

fn status(vulnerable: bool) -> &'static str {
    if vulnerable {
        "quantum-vulnerable"
    } else {
        "quantum-safe"
    }
}

/// The entries of `reached`, one per algorithm, sorted by name.
fn entries(locator: &oska_check::Locator<'_>, reached: &[Reached]) -> Vec<Entry> {
    let mut by_name: BTreeMap<String, Entry> = BTreeMap::new();
    for r in reached {
        let name = crypto_policy::name_of(&r.algorithm);
        let entry = by_name.entry(name.clone()).or_insert_with(|| Entry {
            name,
            family: r.algorithm.family.clone(),
            set: r.algorithm.set.clone(),
            level: crypto_policy::nist_level(&r.algorithm),
            vulnerable: crypto_policy::quantum_vulnerable(&r.algorithm),
            verdict: r.verdict,
            random: false,
            sites: Vec::new(),
        });
        entry.random |= r.random;
        let located = locator.locate(Diagnostic::new("", "", r.span));
        if let Some(at) = located.location {
            entry
                .sites
                .push((at.path, at.line, at.column, r.function.clone()));
        }
    }
    let mut all: Vec<Entry> = by_name.into_values().collect();
    for entry in &mut all {
        entry.sites.sort();
        entry.sites.dedup();
    }
    all
}

/// The CBOM of `entries`, as pretty JSON that is the same on every run.
fn cbom(entries: &[Entry], profile: &str, today: &str) -> String {
    let mut out = String::new();
    out.push_str(
        "{\n  \"bomFormat\": \"CycloneDX\",\n  \"specVersion\": \"1.6\",\n  \"version\": 1,\n",
    );
    out.push_str("  \"metadata\": {\n    \"tools\": {\n      \"components\": [\n        {\"type\": \"application\", \"name\": \"oskac\"}\n      ]\n    },\n");
    out.push_str(&format!(
        "    \"properties\": [\n      {{\"name\": \"oska:policy-profile\", \"value\": {}}},\n      {{\"name\": \"oska:policy-date\", \"value\": {}}}\n    ]\n  }},\n",
        quote(profile),
        quote(today)
    ));
    out.push_str("  \"components\": [");
    for (i, e) in entries.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str("    {\n      \"type\": \"cryptographic-asset\",\n");
        out.push_str(&format!(
            "      \"bom-ref\": {},\n      \"name\": {},\n",
            quote(&format!("crypto/algorithm/{}", e.name)),
            quote(&e.name)
        ));
        out.push_str("      \"cryptoProperties\": {\n        \"assetType\": \"algorithm\",\n        \"algorithmProperties\": {\n");
        out.push_str(&format!(
            "          \"primitive\": {},\n",
            quote(primitive(&e.family))
        ));
        if !e.set.is_empty() {
            out.push_str(&format!(
                "          \"parameterSetIdentifier\": {},\n",
                quote(&e.set)
            ));
        }
        out.push_str(&format!(
            "          \"nistQuantumSecurityLevel\": {}\n        }}\n      }},\n",
            e.level
        ));
        out.push_str("      \"evidence\": {\n        \"occurrences\": [");
        for (j, (path, line, column, function)) in e.sites.iter().enumerate() {
            out.push_str(if j == 0 { "\n" } else { ",\n" });
            out.push_str(&format!(
                "          {{\"location\": {}, \"line\": {line}, \"offset\": {column}, \"additionalContext\": {}}}",
                quote(path),
                quote(function)
            ));
        }
        out.push_str("\n        ]\n      },\n");
        out.push_str(&format!(
            "      \"properties\": [\n        {{\"name\": \"oska:quantum-status\", \"value\": {}}},\n        {{\"name\": \"oska:policy-verdict\", \"value\": {}}}",
            quote(status(e.vulnerable)),
            quote(e.verdict.word())
        ));
        if e.random {
            out.push_str(",\n        {\"name\": \"oska:capability\", \"value\": \"Random\"}");
        }
        out.push_str("\n      ]\n    }");
    }
    out.push_str("\n  ]\n}\n");
    out
}

/// What the baseline compares of one algorithm: its NIST level, quantum
/// status and verdict.
type Summary = (String, String, String);

/// The summary of each component of a CBOM, by name.
fn summaries(text: &str) -> Result<BTreeMap<String, Summary>, String> {
    let json = Json::parse(text)?;
    let Some(Json::Arr(components)) = json.get("components") else {
        return Err("no `components` array".to_string());
    };
    let mut found = BTreeMap::new();
    for component in components {
        let Some(Json::Str(name)) = component.get("name") else {
            return Err("a component with no `name`".to_string());
        };
        let level = match component
            .get("cryptoProperties")
            .and_then(|p| p.get("algorithmProperties"))
            .and_then(|p| p.get("nistQuantumSecurityLevel"))
        {
            Some(Json::Num(n)) => n.clone(),
            _ => "?".to_string(),
        };
        let property = |wanted: &str| -> String {
            match component.get("properties") {
                Some(Json::Arr(list)) => list
                    .iter()
                    .find(|p| matches!(p.get("name"), Some(Json::Str(n)) if n == wanted))
                    .and_then(|p| match p.get("value") {
                        Some(Json::Str(v)) => Some(v.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "?".to_string()),
                _ => "?".to_string(),
            }
        };
        found.insert(
            name.clone(),
            (
                level,
                property("oska:quantum-status"),
                property("oska:policy-verdict"),
            ),
        );
    }
    Ok(found)
}

fn describe((level, status, verdict): &Summary) -> String {
    format!("NIST level {level}, {status}, {verdict}")
}

/// The differences between a baseline and a new report, one line each.
fn differences(old: &BTreeMap<String, Summary>, new: &BTreeMap<String, Summary>) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, summary) in new {
        match old.get(name) {
            None => lines.push(format!("added {name} ({})", describe(summary))),
            Some(was) if was != summary => lines.push(format!(
                "changed {name}: {} -> {}",
                describe(was),
                describe(summary)
            )),
            Some(_) => {}
        }
    }
    for (name, summary) in old {
        if !new.contains_key(name) {
            lines.push(format!("removed {name} ({})", describe(summary)));
        }
    }
    lines
}

/// `oskac crypto [path] [--baseline=<file> | --update-baseline=<file>]`.
pub(crate) fn command(path: Option<&str>, gate: Option<Gate<'_>>) -> ExitCode {
    let today = match crate::policy_date::today() {
        Ok(today) => today,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let options = CheckOptions {
        policy_date: Some(today),
        ..CheckOptions::default()
    };
    let (package, report) = match crate::effects::checked(path, "crypto", options) {
        Ok(checked) => checked,
        Err(code) => return code,
    };
    // The policy's own findings are verdicts of the report, not failures
    // of it; any other diagnostic means there is no program to report on.
    let others: Vec<Diagnostic> = report
        .diagnostics
        .iter()
        .filter(|d| d.code != "E0458" && d.code != "E0459")
        .map(|d| oska_check::Locator::new(&package).locate(d.clone()))
        .collect();
    if !others.is_empty() {
        crate::check::print_diagnostics(&others);
        return ExitCode::FAILURE;
    }
    let locator = oska_check::Locator::new(&package);
    let list = entries(&locator, &report.crypto);
    let profile = report.policy.map_or("default", |p| p.profile.name());
    let text = cbom(&list, profile, &today.to_string());
    out!("{text}");
    match gate {
        Some(Gate::UpdateBaseline(file)) => match std::fs::write(file, &text) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: cannot write `{file}`: {error}");
                ExitCode::from(2)
            }
        },
        Some(Gate::Baseline(file)) => {
            let saved = match std::fs::read_to_string(file) {
                Ok(saved) => saved,
                Err(error) => {
                    eprintln!("error: cannot read `{file}`: {error}");
                    return ExitCode::from(2);
                }
            };
            let compared = summaries(&saved)
                .map_err(|e| format!("`{file}` is not a crypto baseline: {e}"))
                .and_then(|old| summaries(&text).map(|new| differences(&old, &new)));
            match compared {
                Ok(lines) if lines.is_empty() => ExitCode::SUCCESS,
                Ok(lines) => {
                    for line in lines {
                        eprintln!("crypto baseline: {line}");
                    }
                    eprintln!(
                        "the crypto changed since `{file}`; review it, then run `oskac crypto --update-baseline={file}`"
                    );
                    ExitCode::from(3)
                }
                Err(message) => {
                    eprintln!("error: {message}");
                    ExitCode::from(2)
                }
            }
        }
        _ => ExitCode::SUCCESS,
    }
}
