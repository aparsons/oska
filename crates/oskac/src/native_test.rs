// SPDX-License-Identifier: Apache-2.0
//! `oskac test` on Linux and macOS: a program's `test` blocks
//! run as native code for the host (`--interpret` selects the
//! interpreter; see `native.rs`).
//!
//! The program's tests compile into one test executable
//! (`oska_native::build_tests`), written to a private temporary
//! directory (`native::Executable`), which then
//! runs once per test, in source order, given the test's number: one
//! process per test, so each starts on a fresh test host and a panic stops
//! only its own test. A process inherits stderr, where the test's `dbg`
//! lines go, prefixed with its name; its stdout carries only what its
//! snapshot assertions were given (`oska_native::snapshot_records`) and
//! then its panic's report (`oska_native::test_failure`). An `#[integration]` test runs
//! only when asked, and is skipped otherwise without starting a process.
//! A test `--filter` leaves out starts no process and is not reported.
//! A test's duration is the time its process took, from start to exit,
//! process start included (`oska_run::test_duration_ms`); the
//! interpreter times a test's run in-process.
//! The result is the report the interpreter's runner gives
//! (`oska_run::TestReport`), printed by the same code.

use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use oska_check::program::Program;
use oska_run::{test_result, Hits, TestOptions, TestReport};
use oska_syntax::{Diagnostic, SnapshotRecord, Span};

use crate::cache::Cached;
use crate::native::{self, Executable};

/// How a native `oskac test` went.
pub enum Tested {
    /// The tests ran: their report.
    Report(TestReport),
    /// The test executable could not be written (`E0391`), reported as
    /// `oskac run` reports it: the exit code to end with.
    Ended(ExitCode),
    /// The backend refused the program, with this diagnostic, which the
    /// parity gate (`native::gate`) reports.
    Refused(Diagnostic),
}

/// Run the `test` blocks of the checked `program` natively, compiled for
/// `target`, the host's, reporting a failure to write the executable as
/// JSON with `json`.
/// The test executable is reused from the build cache (`cached`) when the
/// program's inputs are unchanged.
pub fn test_program(
    program: &Program,
    target: oska_native::Target,
    options: TestOptions,
    json: bool,
    cached: &Cached,
) -> Tested {
    test_program_counting(program, target, options, json, cached, None)
}

/// [`test_program`] for `oskac test --coverage`: the test executable
/// counts each coverable unit (`oska_native::build_tests_covered`), and
/// the counts of every test process, a test that panicked included, are
/// added to the `Hits` of the interpreter's runner, so that one summary
/// (`coverage::summary`) reads either. Hand-over: each process writes its
/// counts to the end of its stdout as it exits (`oska_native::
/// coverage_counts`), the stream the test protocol already uses, so no
/// file is made and nothing but the pipe is shared. A process that is
/// killed adds none. The cached executable is under a key of its own: the
/// build cache never gives a build without `--coverage` for one with it.
pub fn test_program_covered(
    program: &Program,
    target: oska_native::Target,
    options: TestOptions,
    json: bool,
    cached: &Cached,
) -> (Tested, Hits) {
    let mut hits = Hits::new();
    let tested = test_program_counting(program, target, options, json, cached, Some(&mut hits));
    (tested, hits)
}

fn test_program_counting(
    program: &Program,
    target: oska_native::Target,
    options: TestOptions,
    json: bool,
    cached: &Cached,
    mut hits: Option<&mut Hits>,
) -> Tested {
    let offsets = hits
        .as_ref()
        .map(|_| oska_native::coverage_offsets(program));
    // The test executable reports unplaced, whatever the format.
    let command = if hits.is_some() {
        "test --coverage"
    } else {
        "test"
    };
    let bytes = match cached.native(command, target, false, &[], || {
        if hits.is_some() {
            oska_native::build_tests_covered(program, target, crate::DNS_TEST_HOOKS)
        } else {
            oska_native::build_tests_hooked(program, target, crate::DNS_TEST_HOOKS)
        }
    }) {
        Ok(bytes) => bytes,
        Err(refusal) => return Tested::Refused(refusal),
    };
    let exe = match Executable::create(&bytes) {
        Ok(exe) => exe,
        Err(err) => return Tested::Ended(native::fail(&native::cannot("write", &err), json)),
    };
    let tests = program
        .tests
        .iter()
        .enumerate()
        .filter(|(_, test)| options.selects(&test.name))
        .map(|(index, test)| {
            let started = Instant::now();
            let (outcome, recorded) = if test.integration && !options.integration {
                (None, Vec::new())
            } else {
                let (failure, recorded, counts) = run_counting(exe.path(), index, hits.is_some());
                if let (Some(hits), Some(offsets)) = (hits.as_deref_mut(), &offsets) {
                    for (offset, count) in offsets.iter().zip(counts) {
                        *hits.entry(*offset).or_default() += count;
                    }
                }
                (Some(failure.map_or(Ok(()), Err)), recorded)
            };
            test_result(test, outcome, recorded, started)
        })
        .collect();
    Tested::Report(TestReport {
        tests,
        diagnostics: Vec::new(),
        filtered: options.filtered(program),
        snapshots: None,
    })
}

/// Run test `index` of the test executable at `exe`: why it failed, or
/// `None` when it passed, what its snapshot assertions recorded, and with
/// `counting` the counts the process handed over, one
/// for each of `oska_native::coverage_offsets`, or none when it ended
/// before it could.
fn run_counting(
    exe: &Path,
    index: usize,
    counting: bool,
) -> (Option<Diagnostic>, Vec<SnapshotRecord>, Vec<u64>) {
    let output = Command::new(exe)
        .arg(index.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output();
    let output = match output {
        Ok(output) => output,
        Err(err) => {
            return (
                Some(abnormal(&format!("could not start: {err}"))),
                Vec::new(),
                Vec::new(),
            )
        }
    };
    let (counts, stdout) = match counting.then(|| oska_native::coverage_counts(&output.stdout)) {
        Some(Some((counts, rest))) => (counts, rest),
        _ => (Vec::new(), &output.stdout[..]),
    };
    let Some((recorded, report)) = oska_native::snapshot_records(stdout) else {
        let what = format!(
            "wrote a snapshot record that is not one: {:?}",
            String::from_utf8_lossy(stdout)
        );
        return (Some(abnormal(&what)), Vec::new(), counts);
    };
    (failure(output.status, report), recorded, counts)
}

/// Why a test process that ended with `status` failed, from `report`, what
/// it wrote to stdout after its snapshot records, or `None` when it passed.
fn failure(status: std::process::ExitStatus, report: &[u8]) -> Option<Diagnostic> {
    match status.code() {
        Some(0) if report.is_empty() => None,
        Some(101) => oska_native::test_failure(report).or_else(|| {
            Some(abnormal(&format!(
                "panicked with a report that is not one: {:?}",
                String::from_utf8_lossy(report)
            )))
        }),
        Some(0) => Some(abnormal(&format!(
            "passed but printed {:?}",
            String::from_utf8_lossy(report)
        ))),
        _ => Some(abnormal(&ending(status))),
    }
}

/// The failure of a test whose process ended in a way no test can make
/// it end (`E0392`): a fault in the native backend, as a Rust panic in the
/// interpreter would be one in the interpreter. A test's own failures are
/// panics, reported as the interpreter reports them.
fn abnormal(what: &str) -> Diagnostic {
    Diagnostic::new(
        oska_native::codes::PROCESS_FAULT,
        format!(
            "the native test process {what}: a fault in the native backend, not in the test; \
             run the test with `--interpret`"
        ),
        Span { start: 0, end: 0 },
    )
}

/// How a test process ended that no test can make it end: killed by a
/// signal, named, or an exit code other than a pass's or a panic's.
fn ending(status: std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return match native::signal_name(signal) {
                Some(name) => format!("was killed by signal {signal} ({name})"),
                None => format!("was killed by signal {signal}"),
            };
        }
    }
    match status.code() {
        Some(code) => match native::windows_exception(code) {
            Some(exception) => format!("faulted with exception {exception:#010X}"),
            None => format!("exited with code {code}"),
        },
        None => format!("ended with {status}"),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Run the shell script `script` as a test process.
    fn run_script(name: &str, script: &str) -> Option<Diagnostic> {
        use std::os::unix::fs::PermissionsExt;
        // One at a time: a script written while another test's process is
        // being forked is held open in that child, and cannot be run
        // ("Text file busy") until it has exec'd.
        static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let path =
            std::env::temp_dir().join(format!("oskac-native-test-{}-{name}", std::process::id()));
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("the script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("making the script executable");
        let (failure, _, _) = run_counting(&path, 0, false);
        let _ = std::fs::remove_file(&path);
        failure
    }

    #[test]
    fn a_test_process_killed_by_a_signal_is_a_fault_of_the_backend() {
        let failure = run_script("segv", "kill -SEGV $$").expect("a failure");
        assert_eq!(failure.code, "E0392");
        assert_eq!(
            failure.message,
            "the native test process was killed by signal 11 (SIGSEGV): a fault in the native \
             backend, not in the test; run the test with `--interpret`"
        );
    }

    #[test]
    fn a_test_process_that_ends_with_no_report_is_a_fault_of_the_backend() {
        let failure = run_script("exit3", "exit 3").expect("a failure");
        assert_eq!(failure.code, "E0392");
        assert!(failure
            .message
            .starts_with("the native test process exited with code 3:"));
        let failure = run_script("garbled", "echo nonsense; exit 101").expect("a failure");
        assert_eq!(failure.code, "E0392");
        assert!(
            failure
                .message
                .starts_with("the native test process panicked with a report that is not one"),
            "{}",
            failure.message
        );
        assert_eq!(run_script("pass", "exit 0"), None);
    }

    /// The lines and hit counts of `fixture`'s tests, from the native
    /// backend and from the interpreter, as `Locator::line_hits` gives them.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn line_hits_of(
        fixture: &str,
    ) -> Result<(Vec<oska_check::FunctionHits>, Vec<oska_check::FunctionHits>), String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(fixture);
        let src = std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
        let name = path.to_string_lossy();
        let package = oska_check::Package::single_file(&name, &src);
        let checked = oska_check::check_package(&package, oska_check::CheckOptions::default());
        let program = checked.program.ok_or("the fixture should check")?;
        let locator = oska_check::Locator::new(&package);
        let options = TestOptions {
            integration: false,
            filter: None,
        };
        let cached = Cached::new(None, crate::cache::file_sources(&name, &src));
        let (tested, native) = test_program_covered(
            &program,
            oska_native::Target::LinuxX86_64,
            options,
            false,
            &cached,
        );
        if !matches!(tested, Tested::Report(_)) {
            return Err("the native tests should run".to_string());
        }
        let mut host = oska_run::RealHost::new();
        let (_, interpreted) = oska_run::test_program_covered(&program, &mut host, options);
        let lines = |hits: &Hits| {
            locator
                .line_hits(&program, hits)
                .ok_or("the package has modules")
        };
        Ok((lines(&native)?, lines(&interpreted)?))
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn native_hit_counts_are_the_interpreters() -> Result<(), String> {
        for fixture in [
            "tests/fixtures/coverage_counts.osk",
            "tests/fixtures/coverage.osk",
        ] {
            let (native, interpreted) = line_hits_of(fixture)?;
            assert_eq!(native, interpreted, "{fixture}");
        }
        let (native, _) = line_hits_of("tests/fixtures/coverage_counts.osk")?;
        let most = native.iter().flat_map(|f| f.lines.values()).max().copied();
        assert!(most > Some(1), "a line runs more than once: {most:?}");
        Ok(())
    }
}
