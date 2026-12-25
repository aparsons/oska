// SPDX-License-Identifier: Apache-2.0
//! `oskac profile`: where a program's steps go (spec #986).
//!
//! The command runs the tests of a file or package on the interpreter
//! (`oska_run::profile`), under the run limits, and prints the steps each
//! function took as JSON. The report holds names, positions and counts,
//! never a value of the program, and the same program gives the same bytes
//! on every run and platform. A profile never fails a build: the exit code
//! is 0 whenever the program checked and ran, whatever its tests did.

use crate::check::print_diagnostics;
use crate::cli::Flags;
use crate::places::Places;
use crate::source::read_source;
use oska_check::limits::Limits;
use oska_run::profile::ProfileReport;
use oska_syntax::{json_escape, Diagnostic};
use std::process::ExitCode;

/// The version of the JSON report's schema. A change to what a field
/// means, or the removal of one, raises it.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// What `oskac profile` profiles and under what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Options<'a> {
    pub(crate) limits: Limits,
    /// With `--main`, the authority grant `main` must stay within.
    pub(crate) grant: Option<&'a str>,
    /// `--filter`: only the tests whose names contain it.
    pub(crate) filter: Option<&'a str>,
    /// `--main`: profile `main` with real capabilities, not the tests.
    pub(crate) main: bool,
}

/// `oskac profile <file>`: check the file and profile its tests, or with
/// `--main` its `main`.
pub(crate) fn profile_file(path: &str, flags: Flags, options: Options) -> ExitCode {
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    let places = Places::File { path, src: &src };
    let checked = oska_check::check_file(path, &src, oska_check::CheckOptions::default());
    let program = match &checked.program {
        Some(program) if checked.diagnostics.is_empty() => program,
        _ => return finish_refused(checked.diagnostics, flags, &places),
    };
    if let Some(code) = crate::policy_gate::refuse(
        &checked,
        flags.json,
        path,
        options.grant,
        crate::policy_gate::Stopped::Run,
    ) {
        return code;
    }
    profile_checked(&checked, program, path, &places, flags, options)
}

/// `oskac profile` on the package in `dir`, already checked as `oskac
/// test` (or with `--main`, `oskac run`) checks it.
pub(crate) fn on_package(
    report: &oska_check::CheckReport,
    program: &oska_check::program::Program,
    dir: &str,
    places: &Places,
    flags: Flags,
    options: Options,
) -> ExitCode {
    profile_checked(report, program, dir, places, flags, options)
}

fn profile_checked(
    checked: &oska_check::CheckReport,
    program: &oska_check::program::Program,
    argv0: &str,
    places: &Places,
    flags: Flags,
    options: Options,
) -> ExitCode {
    let Options {
        limits,
        grant,
        filter,
        main,
    } = options;
    if main {
        // The same grant as `oskac run` compares with, before anything runs.
        if let Some(code) =
            grant.and_then(|file| crate::authority_gate::refuse_run(checked, flags.json, file))
        {
            return code;
        }
        let mut host = oska_run::RealHost::new().with_dns_test_hooks(crate::DNS_TEST_HOOKS);
        let profiled =
            oska_run::profile::profile_main(program, &mut host, &[argv0.to_string()], limits);
        if !profiled.report.diagnostics.is_empty() {
            return finish_refused(profiled.report.diagnostics, flags, places);
        }
        // What the program wrote is already out, as for `oskac run`; its
        // failure is reported there too, and the profile, the last line
        // of stdout, is still the profile of the run it was.
        eprint!("{}", profiled.outcome.stderr);
        let reported: Vec<Diagnostic> = profiled
            .outcome
            .panic
            .into_iter()
            .map(|d| places.locate(d))
            .collect();
        print_diagnostics(&reported);
        outln!(
            "{}",
            to_json(
                &profiled.report,
                places,
                Target::Main(profiled.outcome.exit_code)
            )
        );
        return ExitCode::SUCCESS;
    }
    let options = oska_run::TestOptions {
        integration: false,
        filter,
        seed: None,
    };
    let report = oska_run::profile::profile_tests(program, options, limits);
    if !report.diagnostics.is_empty() {
        return finish_refused(report.diagnostics, flags, places);
    }
    if report.tests.is_empty() {
        return match &report.filtered {
            Some(filtered) if filtered.left_out > 0 => {
                crate::test::no_test_matches(filtered, flags.json)
            }
            _ => no_tests(filter, flags.json),
        };
    }
    print_report(&report, places, flags, Target::Tests);
    ExitCode::SUCCESS
}

/// The error of a package with no tests to profile: it points to `--main`.
fn no_tests(filter: Option<&str>, json: bool) -> ExitCode {
    let message = match filter {
        Some(filter) => format!(
            "the program has no tests, so the filter `{}` matches none; use `--main` to profile `main`",
            oska_run::escape_control(filter)
        ),
        None => "the program has no tests to profile; use `--main` to profile `main`".to_string(),
    };
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"no_tests\",\"message\":\"{}\"}}",
            json_escape(&message)
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::FAILURE
}

/// What a report is of.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target {
    /// The package's tests.
    Tests,
    /// `main`, which ended with this exit code.
    Main(i32),
}

/// Print `report`: as JSON with `--format=json`, else as the table.
fn print_report(report: &ProfileReport, places: &Places, flags: Flags, target: Target) {
    if flags.json {
        outln!("{}", to_json(report, places, target));
    } else {
        out!("{}", to_table(report, places, target));
    }
}

/// How many call sites the table lists.
const TABLE_SITES: usize = 10;

/// The report as a table for people: the functions by steps, the most
/// first, then the costliest call sites. Names are escaped, so a name with
/// a control character cannot move the cursor or fake a line.
pub(crate) fn to_table(report: &ProfileReport, places: &Places, target: Target) -> String {
    let at = |span: Option<oska_syntax::Span>| -> String {
        span.map(|span| places.locate(Diagnostic::new("", "", span)))
            .and_then(|d| d.location)
            .map_or_else(
                || "-".to_string(),
                |l| oska_run::escape_control(&format!("{}:{}:{}", l.path, l.line, l.column)),
            )
    };
    let mut out = String::new();
    match target {
        Target::Tests => {
            let passed = report.tests.iter().filter(|t| t.passed).count();
            out.push_str(&format!(
                "Profile of {} tests ({passed} passed, {} failed)\n",
                report.tests.len(),
                report.tests.len() - passed
            ));
        }
        Target::Main(code) => out.push_str(&format!("Profile of main (exit code {code})\n")),
    }
    out.push_str("Steps are calls and loop back-edges; sizes follow the formula in the docs.\n\n");
    let rows: Vec<[String; 6]> = report
        .functions
        .iter()
        .map(|f| {
            let values: u64 = f.allocs.values().map(|c| c.count).sum();
            let bytes: u64 = f.allocs.values().map(|c| c.bytes).sum();
            [
                f.steps.to_string(),
                f.inclusive.to_string(),
                values.to_string(),
                bytes.to_string(),
                oska_run::escape_control(&f.name),
                at(f.span),
            ]
        })
        .collect();
    out.push_str(&columns(
        &["STEPS", "INCLUSIVE", "VALUES", "BYTES", "FUNCTION", "WHERE"],
        &rows,
    ));
    if !report.sites.is_empty() {
        out.push_str("\nCall sites\n");
        let rows: Vec<[String; 6]> = report
            .sites
            .iter()
            .take(TABLE_SITES)
            .map(|s| {
                [
                    s.steps.to_string(),
                    s.calls.to_string(),
                    String::new(),
                    String::new(),
                    format!(
                        "{} -> {}",
                        oska_run::escape_control(&s.caller),
                        oska_run::escape_control(&s.callee)
                    ),
                    at(Some(s.span)),
                ]
            })
            .collect();
        out.push_str(&columns(
            &["STEPS", "CALLS", "", "", "CALL", "WHERE"],
            &rows,
        ));
    }
    out
}

/// `rows` under `header`, the first four columns right-aligned.
fn columns(header: &[&str; 6], rows: &[[String; 6]]) -> String {
    let mut widths = header.map(str::len);
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let line = |cells: [&str; 6]| -> String {
        let mut line = String::new();
        for (i, cell) in cells.iter().enumerate() {
            if i < 4 {
                line.push_str(&format!("{cell:>w$}  ", w = widths[i]));
            } else if i == 4 {
                line.push_str(&format!("{cell:<w$}  ", w = widths[i]));
            } else {
                line.push_str(cell);
            }
        }
        format!("{}\n", line.trim_end())
    };
    let mut out = line(*header);
    for row in rows {
        out.push_str(&line(row.each_ref().map(String::as_str)));
    }
    out
}

/// A program that did not check, or that cannot run its tests: its
/// diagnostics, as `oskac test` prints them.
pub(crate) fn finish_refused(
    diagnostics: Vec<Diagnostic>,
    flags: Flags,
    places: &Places,
) -> ExitCode {
    let diagnostics: Vec<Diagnostic> = diagnostics.into_iter().map(|d| places.locate(d)).collect();
    if flags.json {
        let rendered: Vec<String> = diagnostics.iter().map(Diagnostic::to_json).collect();
        outln!(
            "{{\"ok\":false,\"error\":\"refused\",\"diagnostics\":[{}]}}",
            rendered.join(",")
        );
    } else {
        print_diagnostics(&diagnostics);
    }
    ExitCode::FAILURE
}

/// The JSON report: `version`, `measure`, the `tests` by name, and the
/// `functions`, the most steps first, each with its `module` (a
/// package's), position, exclusive `steps` and `inclusive` steps, and the
/// `call_sites`; each function's `allocations` are its values made, by kind,
/// with their size by the formula in `size_formula`. Positions are 1-based; a frame with none (a closure) has
/// `null`.
pub(crate) fn to_json(report: &ProfileReport, places: &Places, target: Target) -> String {
    let tests: Vec<String> = report
        .tests
        .iter()
        .map(|t| {
            format!(
                "{{\"name\":\"{}\",\"passed\":{},\"steps\":{}}}",
                json_escape(&t.name),
                t.passed,
                t.steps
            )
        })
        .collect();
    let functions: Vec<String> = report
        .functions
        .iter()
        .map(|f| {
            let place = place(places, f.span);
            let module = match f.span.and_then(|span| places.module_of(span)) {
                Some(module) => format!("\"{}\"", json_escape(&module)),
                None => "null".into(),
            };
            let allocations: Vec<String> = f
                .allocs
                .iter()
                .map(|(kind, c)| {
                    format!(
                        "\"{}\":{{\"count\":{},\"bytes\":{},\"released\":{},\"released_bytes\":{}}}",
                        kind_name(*kind),
                        c.count,
                        c.bytes,
                        c.released,
                        c.released_bytes
                    )
                })
                .collect();
            format!(
                "{{\"name\":\"{}\",\"module\":{module},{place},\"steps\":{},\"inclusive\":{},\"allocations\":{{{}}}}}",
                json_escape(&f.name),
                f.steps,
                f.inclusive,
                allocations.join(",")
            )
        })
        .collect();
    let sites: Vec<String> = report
        .sites
        .iter()
        .map(|site| {
            format!(
                "{{\"caller\":\"{}\",\"callee\":\"{}\",{},\"calls\":{},\"steps\":{}}}",
                json_escape(&site.caller),
                json_escape(&site.callee),
                place(places, Some(site.span)),
                site.calls,
                site.steps
            )
        })
        .collect();
    format!(
        "{{\"version\":{SCHEMA_VERSION},\"measure\":\"steps\",{},\"size_formula\":{{\"header\":{},\"item\":{}}},\"tests\":[{}],\"functions\":[{}],\"call_sites\":[{}]}}",
        match target {
            Target::Tests => "\"target\":\"tests\"".to_string(),
            Target::Main(code) => format!("\"target\":\"main\",\"exit_code\":{code}"),
        },
        oska_run::profile::HEADER,
        oska_run::profile::ITEM,
        tests.join(","),
        functions.join(","),
        sites.join(",")
    )
}

/// The `file`, `line` and `column` fields of the place at `span`, `null`
/// where it has none.
fn place(places: &Places, span: Option<oska_syntax::Span>) -> String {
    let location = span
        .map(|span| places.locate(Diagnostic::new("", "", span)))
        .and_then(|d| d.location);
    match location {
        Some(l) => format!(
            "\"file\":\"{}\",\"line\":{},\"column\":{}",
            json_escape(&l.path),
            l.line,
            l.column
        ),
        None => "\"file\":null,\"line\":null,\"column\":null".into(),
    }
}

/// The name of an allocation kind in the report.
fn kind_name(kind: oska_run::profile::AllocKind) -> &'static str {
    use oska_run::profile::AllocKind;
    match kind {
        AllocKind::Text => "text",
        AllocKind::List => "list",
        AllocKind::Bytes => "bytes",
        AllocKind::Struct => "struct",
        AllocKind::Enum => "enum",
        AllocKind::Closure => "closure",
    }
}
