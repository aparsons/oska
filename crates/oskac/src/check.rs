// SPDX-License-Identifier: Apache-2.0
//! `oskac check`: report diagnostics, authority and audit sites.

use crate::authority_gate::{self, Gate};
use crate::cache;
use crate::cli::Flags;
use crate::source::read_source;
use crate::verdict;
use oska_syntax::{Applicability, Diagnostic};
use std::process::ExitCode;

/// `oskac check`: print every diagnostic, each function's authority with
/// its attenuations, and every audit site, as `{"diagnostics": [...],
/// "functions": [...], "audit": [...], "attenuations": [...]}` with
/// `--format=json`.
/// The exit code is non-zero when there are diagnostics.
/// A result with no diagnostics is reused from the build cache, `store`,
/// when its inputs are unchanged; with a baseline or a grant it is always checked.
pub(crate) fn check_file(
    path: &str,
    flags: Flags,
    gate: Option<Gate>,
    store: Option<&cache::Store>,
) -> ExitCode {
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    check_source(path, &src, flags, gate, store)
}

/// [`check_file`] on `src`, the text of the module `path` names.
pub(crate) fn check_source(
    path: &str,
    src: &str,
    Flags {
        json,
        release,
        fips: flags_fips,
        ..
    }: Flags,
    gate: Option<Gate>,
    store: Option<&cache::Store>,
) -> ExitCode {
    let today = match crate::policy_date::today() {
        Ok(today) => today,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let check = || {
        oska_check::check_file(
            path,
            src,
            oska_check::CheckOptions {
                release,
                policy_date: Some(today),
                crypto: oska_check::CryptoSettings {
                    fips: flags_fips,
                    ..oska_check::CryptoSettings::default()
                },
                ..oska_check::CheckOptions::default()
            },
        )
    };
    match gate {
        Some(_) => finish_check(&check(), json, path, gate),
        // A policy is verified on every check, so nothing is reused.
        None if crate::policy_gate::enforced() => finish_check(&check(), json, path, gate),
        None => cache::Cached::new(store, cache::file_sources(path, src))
            .check(
                &check_flags(json, release, flags_fips, &today.to_string()),
                || render_report(&check(), json, path),
            )
            .emit(),
    }
}

/// The flags that change what `oskac check` prints, for its cache key: the
/// date too, because the algorithm policy has dates.
pub(crate) fn check_flags(json: bool, release: bool, fips: bool, today: &str) -> Vec<Vec<u8>> {
    vec![
        if json {
            b"json".to_vec()
        } else {
            b"text".to_vec()
        },
        if release {
            b"release".to_vec()
        } else {
            b"debug".to_vec()
        },
        today.as_bytes().to_vec(),
        if fips {
            b"fips".to_vec()
        } else {
            b"open".to_vec()
        },
    ]
}

/// Print a check report, then compare it with a baseline or write one
/// when `gate` says so, and return the exit code.
pub(crate) fn finish_check(
    report: &oska_check::CheckReport,
    json: bool,
    path: &str,
    gate: Option<Gate>,
) -> ExitCode {
    if crate::policy_gate::enforced() {
        return crate::policy_gate::check(report, json, path, gate);
    }
    match gate {
        Some(gate) => authority_gate::check(report, json, path, gate),
        None => print_report(report, json, path),
    }
}

/// Print a check report as `oskac check` does, and return its exit code.
/// `path` names the unlocated entries' file in the human report.
pub(crate) fn print_report(report: &oska_check::CheckReport, json: bool, path: &str) -> ExitCode {
    render_report(report, json, path).emit()
}

/// What [`print_report`] prints, and the exit code.
pub(crate) fn render_report(
    report: &oska_check::CheckReport,
    json: bool,
    path: &str,
) -> cache::Printed {
    let verdict = verdict::Verdict::of(report, None);
    let (stdout, stderr) = if json {
        (
            verdict::check_json(report, None, None, verdict),
            String::new(),
        )
    } else {
        (
            report.authority_to_human(path),
            format!(
                "{}{}",
                diagnostics_text(&report.diagnostics),
                notes_text(&report.notes)
            ),
        )
    };
    cache::Printed {
        stdout,
        stderr,
        code: verdict.exit_code(),
    }
}

/// What `oskac check` prints after the diagnostics for each note, such as
/// a `todo()`'s hole note: `path:line:col: note[E0298]: ...`. A note
/// refuses nothing, so it has no fix and changes no exit code.
pub(crate) fn notes_text(notes: &[Diagnostic]) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for note in notes {
        let _ = match &note.location {
            Some(location) => writeln!(text, "{location}: note[{}]: {}", note.code, note.message),
            None => writeln!(text, "note[{}]: {}", note.code, note.message),
        };
    }
    text
}

/// Print diagnostics to stderr, each after its location,
/// `path:line:col`, and with its fix, as `oskac check` does.
pub(crate) fn print_diagnostics(diagnostics: &[Diagnostic]) {
    eprint!("{}", diagnostics_text(diagnostics));
}

/// What [`print_diagnostics`] prints.
pub(crate) fn diagnostics_text(diagnostics: &[Diagnostic]) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for diagnostic in diagnostics {
        let _ = match &diagnostic.location {
            Some(location) => writeln!(text, "{location}: {diagnostic}"),
            None => writeln!(text, "{diagnostic}"),
        };
        if let Some(fix) = &diagnostic.fix {
            let _ = match fix.applicability {
                Applicability::Machine => writeln!(text, "    fix: {}", fix.message),
                other => writeln!(text, "    fix ({}): {}", other.name(), fix.message),
            };
        }
        // The flow path of a refused value, a line for each place.
        if oska_check::has_flow_path(diagnostic.code) {
            for step in &diagnostic.related {
                let _ = match &step.location {
                    Some(location) => writeln!(text, "    flow: {location}: {}", step.message),
                    None => writeln!(text, "    flow: {}", step.message),
                };
            }
        }
        // A panic's call stack, under its line.
        if let Some(frames) = &diagnostic.frames {
            text.push_str(&frames.human());
        }
    }
    text
}
