// SPDX-License-Identifier: Apache-2.0
//! `oskac test`: run a program's tests and settle their snapshots.

use crate::cache;
use crate::check::print_diagnostics;
use crate::cli::Flags;
use crate::package;
use crate::places::Places;
use crate::run::{refuse_unsupported, Gated};
use crate::source::read_source;
use crate::{native, native_test, DNS_TEST_HOOKS};
use oska_syntax::{Diagnostic, Span};
use std::process::ExitCode;

/// `oskac test`: run the file's `test` blocks, the `#[integration]`
/// ones too, on the real OS, with `--integration`. The report goes to
/// stdout: one line per test, the failures, and a summary, or one JSON
/// object with `--format=json`. A refused file's diagnostics go to stderr
/// as `oskac check` prints them, or into the JSON report. The exit code
/// is 1 when a test failed (see `docs/runtime.md`).
pub(crate) fn test_file(
    path: &str,
    flags: Flags,
    filter: Option<&str>,
    store: Option<&cache::Store>,
) -> ExitCode {
    let Flags {
        json, integration, ..
    } = flags;
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    let cached = cache::Cached::new(store, cache::file_sources(path, &src));
    let options = oska_run::TestOptions {
        integration,
        filter,
        seed: flags.seed,
    };
    let places = Places::File { path, src: &src };
    // `--integration` under a policy key: ask before anything runs.
    if crate::policy_gate::enforced() {
        let report = oska_check::check_file(path, &src, oska_check::CheckOptions::default());
        if !report.diagnostics.is_empty() {
            let refused = oska_run::TestReport {
                tests: Vec::new(),
                diagnostics: report.diagnostics,
                filtered: None,
                snapshots: None,
            };
            return finish_test(refused, json, &places);
        }
        let stopped = crate::policy_gate::Stopped::Run;
        if let Some(code) = crate::policy_gate::refuse(&report, json, path, None, stopped) {
            return code;
        }
    }
    if flags.coverage {
        return covered_file(path, &src, flags, options, &places, &cached);
    }
    if let Some(target) = native::native_target(flags) {
        let checked = oska_check::check_module(&src);
        if let Some(program) = checked
            .program
            .as_ref()
            .filter(|_| checked.diagnostics.is_empty())
        {
            match native_test::test_program(program, target, options, json, &cached) {
                native_test::Tested::Report(mut report) => {
                    settle_snapshots(&mut report, path, &places, flags);
                    return finish_test(report, json, &places);
                }
                native_test::Tested::Ended(code) => return code,
                native_test::Tested::Refused(refusal) => {
                    if let Some(refusal) =
                        native::gate(refusal, oska_run::test_refusal(program), &places)
                    {
                        return refuse_unsupported(Gated::Test, refusal, json);
                    }
                }
            }
        }
    }
    let mut report = oska_run::test(
        &src,
        &mut oska_run::RealHost::new().with_dns_test_hooks(DNS_TEST_HOOKS),
        options,
    );
    settle_snapshots(&mut report, path, &places, flags);
    finish_test(report, json, &places)
}

/// `oskac test --coverage` on the file `path`, whose text is `src`: run
/// its tests, natively where the host can and else on the interpreter,
/// counting lines, and print the report with
/// the coverage summary. A refused file gets its diagnostics and no
/// coverage, as a plain run reports them.
fn covered_file(
    path: &str,
    src: &str,
    flags: Flags,
    options: oska_run::TestOptions,
    places: &Places,
    cached: &cache::Cached,
) -> ExitCode {
    let package = oska_check::Package::single_file(path, src);
    let checked = oska_check::check_package(&package, oska_check::CheckOptions::default());
    match checked
        .program
        .as_ref()
        .filter(|_| checked.diagnostics.is_empty())
    {
        Some(program) => {
            let locator = oska_check::Locator::new(&package);
            covered(program, &locator, path, flags, options, places, cached)
        }
        None => {
            let refused = oska_run::TestReport {
                tests: Vec::new(),
                diagnostics: checked.diagnostics,
                filtered: None,
                snapshots: None,
            };
            finish_test(refused, flags.json, places)
        }
    }
}

/// Run the tests of the checked `program`, counting lines, on the native
/// backend when the host has one and `--interpret` is not given, else on
/// the interpreter; settle snapshots under `target` and print the report,
/// ending with the coverage summary of `locator`'s table.
pub(crate) fn covered(
    program: &oska_check::program::Program,
    locator: &oska_check::Locator,
    target: &str,
    flags: Flags,
    options: oska_run::TestOptions,
    places: &Places,
    cached: &cache::Cached,
) -> ExitCode {
    let native = native::native_target(flags);
    let (mut report, hits) = match native {
        Some(target) => {
            match native_test::test_program_covered(program, target, options, flags.json, cached) {
                (native_test::Tested::Report(report), hits) => (report, hits),
                (native_test::Tested::Ended(code), _) => return code,
                (native_test::Tested::Refused(refusal), _) => {
                    match native::gate(refusal, oska_run::test_refusal(program), places) {
                        Some(refusal) => {
                            return refuse_unsupported(Gated::Test, refusal, flags.json)
                        }
                        None => interpreted(program, options),
                    }
                }
            }
        }
        None => interpreted(program, options),
    };
    settle_snapshots(&mut report, target, places, flags);
    let coverage = crate::coverage::report(locator, program, &hits, flags.json);
    // A filter that matched no test ran nothing: that is an error and
    // writes no tracefile, as a package with no modules does not.
    let ran_nothing = report.filtered.is_some() && report.tests.is_empty();
    let written = if ran_nothing {
        None
    } else {
        crate::coverage::write_lcov(flags, locator, program, &hits)
    };
    let code = finish_test_with(report, flags.json, places, coverage);
    written.unwrap_or(code)
}

/// Run the tests of `program` on the interpreter, counting lines.
fn interpreted(
    program: &oska_check::program::Program,
    options: oska_run::TestOptions,
) -> (oska_run::TestReport, oska_run::Hits) {
    let mut host = oska_run::RealHost::new().with_dns_test_hooks(DNS_TEST_HOOKS);
    oska_run::test_program_covered(program, &mut host, options)
}

/// Compare the snapshots the tests of `report` recorded with their files,
/// or with `--update` write the new and changed ones
/// (`oska_run::snapshots::settle`). `target` is the single file or the
/// package directory as given. The human report names each snapshot
/// written from the current directory.
pub(crate) fn settle_snapshots(
    report: &mut oska_run::TestReport,
    target: &str,
    places: &Places,
    flags: Flags,
) {
    let dir = match places {
        Places::Package { locator, .. } => {
            let file_of = |span| package_test_file(locator, span);
            settle_in(report, target, &file_of, flags.update);
            target.to_string()
        }
        _ => {
            let (dir, stem) = file_snapshots(target);
            settle_in(report, &dir, &|_| Some(stem.clone()), flags.update);
            dir
        }
    };
    if !flags.json {
        for written in report.snapshots.iter_mut().flatten() {
            written.path = package::from_here(&dir, &written.path);
        }
    }
}

/// [`oska_run::snapshots::settle`] under the directory `dir`, the current
/// one when it is empty.
pub(crate) fn settle_in(
    report: &mut oska_run::TestReport,
    dir: &str,
    file_of: &dyn Fn(Span) -> Option<String>,
    update: bool,
) {
    let dir = if dir.is_empty() { "." } else { dir };
    oska_run::snapshots::settle(report, std::path::Path::new(dir), file_of, update);
}

/// Where the snapshots of the single file `path` go: its directory, as
/// `path` names it, and its `<test-file>`, its name without `.osk`.
pub(crate) fn file_snapshots(path: &str) -> (String, String) {
    let path = std::path::Path::new(path);
    let dir = path
        .parent()
        .map_or_else(String::new, |dir| dir.to_string_lossy().into_owned());
    let stem = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    (dir, stem)
}

/// The `<test-file>` of a package's snapshots for the test at `span`: its
/// file under `src/` without `.osk`, such as `lib` or `util/text`, or
/// `None` when the span is in no file of the package under `src/`.
pub(crate) fn package_test_file(locator: &oska_check::Locator, span: Span) -> Option<String> {
    let located = locator.locate(Diagnostic::new(oska_run::codes::SNAPSHOT_FAILED, "", span));
    let path = located.location?.path;
    let module = path.strip_prefix("src/")?.strip_suffix(".osk")?;
    (!module.is_empty()).then(|| module.to_string())
}

/// Print a test report and return its exit code. `places` names the file
/// of each failure and refusal, as for [`finish_run`], and each test's
/// module in a package. A `--filter` that left out every test is an
/// error, so a typo is never a passing run.
pub(crate) fn finish_test(report: oska_run::TestReport, json: bool, places: &Places) -> ExitCode {
    finish_test_with(report, json, places, None)
}

/// [`finish_test`], ending the human report with the coverage summary, and
/// adding the coverage to the JSON report, if any.
pub(crate) fn finish_test_with(
    mut report: oska_run::TestReport,
    json: bool,
    places: &Places,
    coverage: Option<crate::coverage::Coverage>,
) -> ExitCode {
    if let (Some(filtered), true) = (&report.filtered, report.tests.is_empty()) {
        return no_test_matches(filtered, json);
    }
    for test in &mut report.tests {
        test.module = places.module_of(test.span);
        test.failure = test.failure.take().map(|d| places.locate(d));
    }
    report.diagnostics = report
        .diagnostics
        .drain(..)
        .map(|d| places.locate(d))
        .collect();
    if json {
        outln!(
            "{}",
            report.to_json_with_coverage(coverage.as_ref().map(|c| c.json.as_str()))
        );
    } else if !report.diagnostics.is_empty() {
        print_diagnostics(&report.diagnostics);
    } else {
        out!("{}", report.to_human(""));
        if let Some(coverage) = coverage {
            out!("\n{}", coverage.text);
        }
    }
    ExitCode::from(u8::try_from(report.exit_code()).unwrap_or(u8::MAX))
}

/// The error of a `--filter` that matched none of the program's tests,
/// as text on stderr or as JSON on stdout. A program with no tests at
/// all is told apart, so the filter is not blamed for it.
pub(crate) fn no_test_matches(filtered: &oska_run::Filtered, json: bool) -> ExitCode {
    let oska_run::Filtered {
        substring,
        left_out,
    } = filtered;
    let shown = oska_run::escape_control(substring);
    let (code, message) = if *left_out == 0 {
        (
            "no_tests",
            format!("the program has no tests, so the filter `{shown}` matches none"),
        )
    } else {
        (
            "no_test_matches",
            format!("no test name contains `{shown}`; {left_out} tests filtered out"),
        )
    };
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"{code}\",\"message\":\"{}\",\"filter\":\"{}\",\"filtered\":{left_out}}}",
            oska_syntax::json_escape(&message),
            oska_syntax::json_escape(substring)
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::FAILURE
}
