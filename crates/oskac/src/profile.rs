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

/// `oskac profile <file>`: check the file and profile its tests.
pub(crate) fn profile_file(path: &str, flags: Flags, limits: Limits) -> ExitCode {
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    let checked = oska_check::check_module(&src);
    let places = Places::File { path, src: &src };
    match checked
        .program
        .as_ref()
        .filter(|_| checked.diagnostics.is_empty())
    {
        Some(program) => finish(&run(program, limits), flags, &places),
        None => finish_refused(checked.diagnostics, flags, &places),
    }
}

/// Profile the tests of a checked `program`.
pub(crate) fn run(program: &oska_check::program::Program, limits: Limits) -> ProfileReport {
    oska_run::profile::profile_tests(program, oska_run::TestOptions::default(), limits)
}

/// Print `report` and return the exit code.
pub(crate) fn finish(report: &ProfileReport, flags: Flags, places: &Places) -> ExitCode {
    if !report.diagnostics.is_empty() {
        return finish_refused(report.diagnostics.clone(), flags, places);
    }
    outln!("{}", to_json(report, places));
    ExitCode::SUCCESS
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
pub(crate) fn to_json(report: &ProfileReport, places: &Places) -> String {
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
        "{{\"version\":{SCHEMA_VERSION},\"measure\":\"steps\",\"size_formula\":{{\"header\":{},\"item\":{}}},\"tests\":[{}],\"functions\":[{}],\"call_sites\":[{}]}}",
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
