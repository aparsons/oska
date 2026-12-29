// SPDX-License-Identifier: Apache-2.0
//! `oskac test` on Linux, macOS and Windows: a program's `test` blocks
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
/// (`coverage::report`) reads either. Hand-over: each process writes its
/// counts to the end of its stdout as it exits (`oska_native::
/// coverage_counts`), the stream the test protocol already uses, so no
/// file is made. The trailer carries a nonce `oskac` made for that one
/// process and the test cannot read, so a program that prints a trailer
/// of its own is not believed, and a trailer that is missing, short or
/// not exact fails the test as a fault of the backend (`E0392`). The
/// cached executable is under a key of its own: the build cache never
/// gives a build without `--coverage` for one with it.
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
                let counting = offsets.as_deref().map(|offsets| (nonce(), offsets.len()));
                let (failure, recorded, counts) = match counting {
                    Some((Err(why), _)) => (Some(abnormal(&why)), Vec::new(), Vec::new()),
                    Some((Ok(nonce), units)) => {
                        run_counting(exe.path(), index, Some((nonce, units)))
                    }
                    None => run_counting(exe.path(), index, None),
                };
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

/// A nonce for one test process: 32 hex digits from the operating
/// system's random source (`oska_sys::fill_random`: `getentropy` on Unix,
/// `ProcessPrng` on Windows), which the test cannot predict. An error when
/// it cannot be read: a count is never taken on a guess.
fn nonce() -> Result<String, String> {
    let mut bytes = [0u8; oska_native::COVERAGE_NONCE_LEN / 2];
    oska_sys::fill_random(&mut bytes)
        .map_err(|err| format!("could not read a random nonce: {err}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Run test `index` of the test executable at `exe`: why it failed, or
/// `None` when it passed, what its snapshot assertions recorded, and, when
/// `counting` gives the nonce the process echoes and the number of
/// units (`oska_native::coverage_offsets`), the counts it handed over,
/// one for each unit. A process that ends by a signal hands over none;
/// any other that does not hand over exactly its counts has failed.
fn run_counting(
    exe: &Path,
    index: usize,
    counting: Option<(String, usize)>,
) -> (Option<Diagnostic>, Vec<SnapshotRecord>, Vec<u64>) {
    let mut command = Command::new(exe);
    command.arg(index.to_string());
    if let Some((nonce, _)) = &counting {
        command.env("OSKA_COVERAGE_NONCE", nonce);
    }
    let output = command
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
    let (counts, stdout) = match &counting {
        None => (Vec::new(), &output.stdout[..]),
        Some((nonce, units)) => match oska_native::coverage_counts(&output.stdout, nonce, *units) {
            Some((counts, rest)) => (counts, rest),
            // Killed by a signal, or ended by a Windows exception its
            // handler could not report: `failure` names that.
            None if output
                .status
                .code()
                .is_none_or(|code| native::windows_exception(code).is_some()) =>
            {
                (Vec::new(), &output.stdout[..])
            }
            None => {
                return (
                    Some(abnormal(
                        "ended without exactly the coverage counts it was to hand over",
                    )),
                    Vec::new(),
                    Vec::new(),
                )
            }
        },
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
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::*;

    /// Run the shell script `script` as a test process.
    fn run_script(name: &str, script: &str) -> Option<Diagnostic> {
        run_script_counting(name, script, None).0
    }

    /// Run `script` as a test process asked for `units` counts: why it
    /// failed and the counts it handed over.
    fn run_script_counting(
        name: &str,
        script: &str,
        units: Option<usize>,
    ) -> (Option<Diagnostic>, Vec<u64>) {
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
        // No nonce makes every count fail closed, which a test then sees.
        let counting = units.map(|units| (nonce().unwrap_or_default(), units));
        let (failure, _, counts) = run_counting(&path, 0, counting);
        let _ = std::fs::remove_file(&path);
        (failure, counts)
    }

    /// The trailer of a process that echoes its nonce and hands over
    /// the one count, 7.
    const ECHO: &str = "printf 'oska-coverage-counts %s' \"$OSKA_COVERAGE_NONCE\"; \
                        printf '\\007\\000\\000\\000\\000\\000\\000\\000'";

    #[test]
    fn a_process_that_hands_over_its_counts_exactly_is_believed() {
        let (failure, counts) = run_script_counting("exact", ECHO, Some(1));
        assert_eq!((failure, counts), (None, vec![7]));
        // A panic or a non-zero exit keeps the counts too.
        let panicked = format!("echo 'error[P0004]: x (bytes 0..1)'; {ECHO}; exit 101");
        let (failure, counts) = run_script_counting("panics", &panicked, Some(1));
        assert_eq!(failure.map(|d| d.code), Some("P0004"));
        assert_eq!(counts, vec![7]);
    }

    #[test]
    fn a_missing_short_or_forged_trailer_fails_the_test() -> Result<(), String> {
        let forged = "printf 'oska-coverage-counts ffffffffffffffffffffffffffffffff'; \
                      printf '\\007\\000\\000\\000\\000\\000\\000\\000'";
        for (name, script) in [
            ("missing", "exit 0"),
            ("forged", forged),
            (
                "short",
                "printf 'oska-coverage-counts %s' \"$OSKA_COVERAGE_NONCE\"",
            ),
            ("two", ECHO),
        ] {
            let units = if name == "two" { 2 } else { 1 };
            let (failure, counts) = run_script_counting(name, script, Some(units));
            let failure = failure.ok_or(format!("{name}: no failure"))?;
            assert_eq!(failure.code, "E0392", "{name}");
            assert!(failure.message.contains("coverage counts"), "{name}");
            assert!(counts.is_empty(), "{name}");
        }
        Ok(())
    }

    #[test]
    fn a_program_that_prints_a_trailer_of_its_own_is_not_believed() {
        // It prints a forged trailer, then ends with the real one.
        let script = format!(
            "printf 'oska-coverage-counts ffffffffffffffffffffffffffffffff'; \
             printf '\\011\\000\\000\\000\\000\\000\\000\\000'; {ECHO}"
        );
        let (failure, counts) = run_script_counting("own", &script, Some(1));
        assert_eq!(counts, vec![7]);
        assert_eq!(
            failure.map(|d| d.code),
            Some("E0392"),
            "the stray text fails it"
        );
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
    #[cfg(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        target_os = "macos"
    ))]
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
            seed: None,
        };
        let authority = crate::authority::Authority::new(&crate::flag_rules::TEST, None, None);
        let cached = Cached::new(&authority, None, crate::cache::file_sources(&name, &src));
        let (tested, native) = test_program_covered(
            &program,
            oska_native::Target::host().ok_or("the host runs native tests")?,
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

    #[cfg(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        target_os = "macos"
    ))]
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
