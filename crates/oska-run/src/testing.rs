// SPDX-License-Identifier: Apache-2.0
//! `oskac test`: running a file's `test` blocks.
//!
//! [`test`] checks the file, refuses it as [`crate::run`] would, and then
//! runs each `test` block in source order, each in a fresh interpreter
//! with `t`, a `TestContext`, in slot 0:
//!
//! - A plain test runs on a fresh [`FakeHost`], so `t.fs` is an empty
//!   in-memory filesystem, `t.clock` is fixed at the Unix epoch, and
//!   `t.random` starts from [`crate::FAKE_SEED`]. Nothing one test does is
//!   seen by another, and the same file gives the same report every time.
//! - An `#[integration]` test runs only when [`TestOptions::integration`]
//!   is set, on the host [`test`] was given: the real OS under `oskac
//!   test --integration`.
//!
//! Either way the test runs on a [`TestHost`]: its stdout is recorded, so
//! `t.printed()` works and the report stays the only thing on stdout, and
//! what it writes to stderr, `dbg` included, goes to the given host's
//! stderr, each line prefixed with the test's name.
//!
//! An assertion that fails panics with its own `P`-code (`P0010` to
//! `P0013`). A panic, from an assertion or a bug, stops only its own test,
//! which is reported failed with the panic as its failure.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use oska_check::builtins;
use oska_check::program::{Program, Test};
use oska_syntax::{json_escape, Diagnostic, SnapshotRecord, Span};

use crate::host::{FakeHost, Host, Meta, Output, RootHandle};
use crate::interp::Interpreter;
use crate::intrinsics::Intrinsic::{HigherOrder, Plain};
use crate::intrinsics::{debug, Args, Table};
use crate::panics::{codes, Panic};
use crate::snapshots::{Written, ASSERT_SNAPSHOT};
use crate::value::{Capability, Value};
use crate::{on_interpreter_stack, support, unimplemented_module, UNSUPPORTED_EXIT_CODE};

/// What `oskac test` was asked to run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TestOptions<'a> {
    /// Also run the `#[integration]` tests, on the given host.
    pub integration: bool,
    /// `--filter`: run only the tests whose names contain this text,
    /// case-sensitive. The others are neither run nor reported as tests.
    pub filter: Option<&'a str>,
    /// `--seed`: the seed of every test's `t.sched`, which chooses the
    /// order of the tasks of a `scope(t.sched)` (ADR 0046). `None` is
    /// [`DEFAULT_SEED`].
    pub seed: Option<u64>,
}

/// The seed of `t.sched` when `--seed` is not given: a fixed value, so a
/// test is reproducible without one.
pub const DEFAULT_SEED: u64 = 0x05CA_5EED;

impl TestOptions<'_> {
    /// Whether the test named `name` is run: the filter, if any, is in it.
    pub fn selects(&self, name: &str) -> bool {
        match self.filter {
            Some(filter) => name.contains(filter),
            None => true,
        }
    }

    /// The filter, if any, and how many of `program`'s tests it leaves out.
    pub fn filtered(&self, program: &Program) -> Option<Filtered> {
        Some(Filtered {
            substring: self.filter?.to_string(),
            left_out: program
                .tests
                .iter()
                .filter(|t| !self.selects(&t.name))
                .count(),
        })
    }
}

/// What `--filter` did to a run: its substring, and how many tests it
/// left out, neither run nor reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filtered {
    pub substring: String,
    pub left_out: usize,
}

/// How one test ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStatus {
    Passed,
    /// An assertion failed, or the test panicked.
    Failed,
    /// An `#[integration]` test, not run without
    /// [`TestOptions::integration`].
    Skipped,
}

impl TestStatus {
    /// The status as the report prints it: `passed`, `failed`, `skipped`.
    pub fn as_str(self) -> &'static str {
        match self {
            TestStatus::Passed => "passed",
            TestStatus::Failed => "failed",
            TestStatus::Skipped => "skipped",
        }
    }
}

/// The result of one test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    /// The name as written.
    pub name: String,
    /// The module the test is in, such as `util.text`, in a package; a
    /// single file has none. The runtime leaves it empty: `oskac` names it
    /// from [`TestResult::span`] (`oska_check::Locator::module_of`).
    pub module: Option<String>,
    /// The test item's span in the program.
    pub span: Span,
    pub status: TestStatus,
    /// How long the test took, in whole milliseconds, rounded down: on the
    /// interpreter its run in an interpreter of its own, natively its
    /// process from start to exit. 0 for a skipped test, which does not
    /// run. See [`test_duration_ms`].
    pub duration_ms: u64,
    /// Why a failed test failed: the panic that stopped it, shaped like a
    /// diagnostic, with a `P`-code and the span where it happened.
    pub failure: Option<Diagnostic>,
    /// What its snapshot assertions were given, in the order they ran,
    /// for the test runner to compare with their files
    /// ([`crate::snapshots::settle`]).
    pub snapshots: Vec<SnapshotRecord>,
    /// The seed of the scheduler, when the test used its `t.sched`: a
    /// failure that depends on the order of tasks happens again with it
    /// (`oskac test --seed`). `None` for a test that never used it.
    pub seed: Option<u64>,
}

impl TestResult {
    /// The test as the human report names it: its name, after its module
    /// and `: ` in a package, as in `util.text: shouts`.
    pub fn label(&self) -> String {
        match &self.module {
            Some(module) => format!("{module}: {}", self.name),
            None => self.name.clone(),
        }
    }
}

/// The result of running a file's tests.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TestReport {
    /// Every test, in source order. Empty when the file was refused.
    pub tests: Vec<TestResult>,
    /// The diagnostics that refused the file before any test ran: the
    /// checker's, or the runtime's (`E0371`, `E0380`).
    pub diagnostics: Vec<Diagnostic>,
    /// The `--filter` and how many tests it left out, or `None` without
    /// a filter.
    pub filtered: Option<Filtered>,
    /// The snapshots `--update` wrote, or `None` without `--update`.
    pub snapshots: Option<Vec<Written>>,
}

impl TestReport {
    /// How many tests ended with `status`.
    pub fn count(&self, status: TestStatus) -> usize {
        self.tests.iter().filter(|t| t.status == status).count()
    }

    /// The exit code of `oskac test`: 0 when no test failed, 1 when one
    /// did or the checker refused the file, and 2 when the runtime
    /// refused it (`docs/runtime.md`).
    pub fn exit_code(&self) -> i32 {
        if self
            .diagnostics
            .iter()
            .any(|d| codes::ALL.contains(&d.code))
        {
            UNSUPPORTED_EXIT_CODE
        } else if !self.diagnostics.is_empty() || self.count(TestStatus::Failed) > 0 {
            1
        } else {
            0
        }
    }

    /// The report as `oskac test` prints it without `--format=json`: a
    /// line per test, then each failure, named by its test, as a
    /// diagnostic in `path`, then a summary. Control characters in names
    /// and messages are escaped, so a message cannot forge a line of the
    /// report.
    pub fn to_human(&self, path: &str) -> String {
        let mut out = String::new();
        for test in &self.tests {
            let status = match test.status {
                TestStatus::Passed => "ok",
                TestStatus::Failed => "FAILED",
                TestStatus::Skipped => "skipped (#[integration]; run with --integration)",
            };
            out.push_str(&format!(
                "test {} ... {status}\n",
                escape_control(&test.label())
            ));
        }
        let failures: Vec<(String, &Diagnostic)> = self
            .tests
            .iter()
            .filter_map(|t| Some((t.label(), t.failure.as_ref()?)))
            .collect();
        if !failures.is_empty() {
            out.push_str("\nfailures:\n");
            for (name, failure) in failures {
                let place = failure
                    .location
                    .as_ref()
                    .map_or_else(|| path.to_string(), |l| l.to_string());
                // A snapshot's difference follows its message's first
                // line: it is printed a line each, after the call stack.
                let (head, difference) = match failure.message.split_once('\n') {
                    Some((head, difference)) if failure.code == codes::SNAPSHOT_FAILED => {
                        (head, Some(difference))
                    }
                    _ => (failure.message.as_str(), None),
                };
                let shown = Diagnostic {
                    message: head.to_string(),
                    ..failure.clone()
                };
                let line = format!("test {name}: {place}: {shown}");
                out.push_str(&escape_control(&line));
                out.push('\n');
                if let Some(seed) = seed_of(&self.tests, &name) {
                    out.push_str(&format!(
                        "    seed: {seed} (run again with --seed {seed})\n"
                    ));
                }
                // The call stack, a line a frame, each escaped.
                if let Some(frames) = &failure.frames {
                    for line in frames.human().lines() {
                        out.push_str(&escape_control(line));
                        out.push('\n');
                    }
                }
                for line in difference.iter().flat_map(|d| d.split('\n')) {
                    out.push_str("    ");
                    out.push_str(&escape_control(line));
                    out.push('\n');
                }
            }
        }
        if let Some(written) = self.snapshots.as_ref().filter(|w| !w.is_empty()) {
            out.push_str("\nsnapshots written:\n");
            for snapshot in written {
                out.push_str(&format!(
                    "{} {}\n",
                    snapshot.status(),
                    escape_control(&snapshot.path)
                ));
            }
        }
        out.push_str(&format!(
            "\n{} tests: {} passed, {} failed, {} skipped",
            self.tests.len(),
            self.count(TestStatus::Passed),
            self.count(TestStatus::Failed),
            self.count(TestStatus::Skipped)
        ));
        if let Some(filtered) = &self.filtered {
            out.push_str(&format!(", {} filtered out", filtered.left_out));
        }
        if let Some(written) = &self.snapshots {
            let plural = if written.len() == 1 { "" } else { "s" };
            out.push_str(&format!(", {} snapshot{plural} written", written.len()));
        }
        out.push('\n');
        out
    }

    /// The report as one JSON object:
    /// `{"tests":[{"name":...,"module":...,"status":...,"duration_ms":n,
    /// "failure":...}],"passed":n,"failed":n,"skipped":n,"diagnostics":[...]}`.
    /// A test's `duration_ms` is an integer, the milliseconds it took; its
    /// `failure` is a diagnostic object, or `null` when it did not fail;
    /// `module` is there only for a test in a package; `"seed":n` after
    /// `failure` is there only for a test that used `t.sched`. With `--filter`,
    /// `"filtered":n` after `skipped` counts the tests it left out. With
    /// `--update`, `"snapshots":[{"path":...,"status":...}]` after those
    /// lists the snapshots it wrote, each `new` or `changed`.
    pub fn to_json(&self) -> String {
        self.to_json_with_coverage(None)
    }

    /// [`TestReport::to_json`] with `"coverage":<coverage>` after the
    /// snapshots, when `coverage` is the JSON of a coverage report
    /// (`oskac test --coverage`).
    pub fn to_json_with_coverage(&self, coverage: Option<&str>) -> String {
        let coverage = coverage.map_or_else(String::new, |c| format!(",\"coverage\":{c}"));
        let tests: Vec<String> = self
            .tests
            .iter()
            .map(|t| {
                let module = t.module.as_ref().map_or_else(String::new, |m| {
                    format!(",\"module\":\"{}\"", json_escape(m))
                });
                let seed = t
                    .seed
                    .map_or_else(String::new, |seed| format!(",\"seed\":{seed}"));
                format!(
                    "{{\"name\":\"{}\"{module},\"status\":\"{}\",\"duration_ms\":{},\"failure\":{}{seed}}}",
                    json_escape(&t.name),
                    t.status.as_str(),
                    t.duration_ms,
                    t.failure
                        .as_ref()
                        .map_or_else(|| "null".to_string(), Diagnostic::to_json)
                )
            })
            .collect();
        let diagnostics: Vec<String> = self.diagnostics.iter().map(Diagnostic::to_json).collect();
        let filtered = self
            .filtered
            .as_ref()
            .map_or_else(String::new, |f| format!(",\"filtered\":{}", f.left_out));
        let snapshots = self.snapshots.as_ref().map_or_else(String::new, |written| {
            let written: Vec<String> = written
                .iter()
                .map(|w| {
                    format!(
                        "{{\"path\":\"{}\",\"status\":\"{}\"}}",
                        json_escape(&w.path),
                        w.status()
                    )
                })
                .collect();
            format!(",\"snapshots\":[{}]", written.join(","))
        });
        format!(
            "{{\"tests\":[{}],\"passed\":{},\"failed\":{},\"skipped\":{}{filtered}{snapshots}{coverage},\"diagnostics\":[{}]}}",
            tests.join(","),
            self.count(TestStatus::Passed),
            self.count(TestStatus::Failed),
            self.count(TestStatus::Skipped),
            diagnostics.join(",")
        )
    }
}

/// `text` with each control character escaped, as `\n`, `\r`, `\t`, or
/// `\u{..}`: on one line, whatever it holds.
pub fn escape_control(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// Check `src` and run its `test` blocks: the plain ones each on a fresh
/// [`FakeHost`], and the `#[integration]` ones, only when `options` asks
/// for them, on `host`.
pub fn test(src: &str, host: &mut dyn Host, options: TestOptions) -> TestReport {
    test_report(oska_check::check_module(src), host, options)
}

/// Run the tests of what `report` checked, or refuse it with the report's
/// diagnostics and run none: a report with no program (an error node, ADR
/// 0066, or any error) runs nothing.
pub fn test_report(
    report: oska_check::CheckReport,
    host: &mut dyn Host,
    options: TestOptions,
) -> TestReport {
    let Some(program) = report.runnable() else {
        return TestReport {
            tests: Vec::new(),
            diagnostics: report.diagnostics,
            filtered: None,
            snapshots: None,
        };
    };
    test_program(program, host, options)
}

/// Why [`test_program`] would refuse to run `program`'s tests at all
/// (`E0371`, `E0380`), if it would.
pub fn test_refusal(program: &Program) -> Option<Diagnostic> {
    unimplemented_module(program).or_else(|| support::unsupported_with_tests(program))
}

/// Run the `test` blocks of an already **checked program**, as [`test`]
/// does after it has checked its source: `oskac test` on a package passes
/// the program of `oska_check::check_package` here.
pub fn test_program(program: &Program, host: &mut dyn Host, options: TestOptions) -> TestReport {
    run_tests(program, host, options, None)
}

/// How many times each coverable unit ran, by the byte offset where it
/// starts in the program's text (ADR 0030): what a run counted under
/// `oskac test --coverage`. `oska_check::Locator::line_hits` turns it into
/// lines.
pub type Hits = std::collections::BTreeMap<usize, u64>;

/// [`test_program`], counting the coverable units the tests run (`oskac
/// test --coverage`). The counts of a test that panics are kept, and the
/// tests that are filtered out or skipped add none. Counting changes
/// nothing the tests do or report.
pub fn test_program_covered(
    program: &Program,
    host: &mut dyn Host,
    options: TestOptions,
) -> (TestReport, Hits) {
    let mut hits = Hits::new();
    let report = run_tests(program, host, options, Some(&mut hits));
    (report, hits)
}

fn run_tests(
    program: &Program,
    host: &mut dyn Host,
    options: TestOptions,
    mut hits: Option<&mut Hits>,
) -> TestReport {
    if let Some(refusal) = test_refusal(program) {
        return TestReport {
            tests: Vec::new(),
            diagnostics: vec![refusal],
            filtered: None,
            snapshots: None,
        };
    }
    let covered = hits.is_some();
    let tests = program
        .tests
        .iter()
        .filter(|test| options.selects(&test.name))
        .map(|test| {
            let started = Instant::now();
            let seed = options.seed.unwrap_or(DEFAULT_SEED);
            let outcome = match (test.integration, options.integration) {
                (false, _) => Some(on_interpreter_stack(|| {
                    let world = Some(FakeHost::new());
                    let mut host = TestHost::new(world, &mut *host, test);
                    let (outcome, counted) = run_one(program, test, &mut host, covered, seed);
                    (
                        outcome,
                        host.snapshots,
                        counted,
                        crate::tasks::take_seeded(),
                    )
                })),
                (true, true) => Some(on_interpreter_stack(|| {
                    let mut host = TestHost::new(None, &mut *host, test);
                    let (outcome, counted) = run_one(program, test, &mut host, covered, seed);
                    (
                        outcome,
                        host.snapshots,
                        counted,
                        crate::tasks::take_seeded(),
                    )
                })),
                (true, false) => None,
            };
            let (outcome, recorded, seeded) = match outcome {
                None => (None, Vec::new(), false),
                Some((outcome, recorded, counted, seeded)) => {
                    if let Some(hits) = hits.as_deref_mut() {
                        for (at, count) in counted {
                            *hits.entry(at).or_default() += count;
                        }
                    }
                    (
                        Some(outcome.map_err(Panic::into_diagnostic)),
                        recorded,
                        seeded,
                    )
                }
            };
            let mut result = test_result(test, outcome, recorded, started);
            result.seed = seeded.then_some(seed);
            result
        })
        .collect();
    TestReport {
        tests,
        diagnostics: Vec::new(),
        filtered: options.filtered(program),
        snapshots: None,
    }
}

/// The result of `test`, started at `started`, as it ends: with
/// `outcome`, `Err` with its failure, or skipped (`None`), having
/// recorded `snapshots`, in the order its snapshot assertions ran. Each
/// backend calls it as its test ends, which times it
/// ([`test_duration_ms`]).
pub fn test_result(
    test: &Test,
    outcome: Option<Result<(), Diagnostic>>,
    snapshots: Vec<SnapshotRecord>,
    started: Instant,
) -> TestResult {
    let (status, failure) = match outcome {
        None => (TestStatus::Skipped, None),
        Some(Ok(())) => (TestStatus::Passed, None),
        Some(Err(failure)) => (TestStatus::Failed, Some(failure)),
    };
    let duration_ms = test_duration_ms(status, started);
    TestResult {
        name: test.name.clone(),
        module: None,
        span: test.span,
        status,
        duration_ms,
        failure,
        snapshots,
        seed: None,
    }
}

/// The `duration_ms` of a test that ended with `status` and was started
/// at `started`: the whole milliseconds since then, rounded down, or 0
/// for a skipped test, which did not run. Each backend calls it as its
/// test ends.
pub fn test_duration_ms(status: TestStatus, started: Instant) -> u64 {
    match status {
        TestStatus::Skipped => 0,
        TestStatus::Passed | TestStatus::Failed => whole_millis(started.elapsed()),
    }
}

/// `took` in whole milliseconds, rounded down.
fn whole_millis(took: Duration) -> u64 {
    u64::try_from(took.as_millis()).unwrap_or(u64::MAX)
}

/// Run one test on `host`, in an interpreter of its own, with the
/// coverable units it ran when `covered`.
fn run_one(
    program: &Program,
    test: &Test,
    host: &mut dyn Host,
    covered: bool,
    seed: u64,
) -> (Result<(), Panic>, Hits) {
    let mut interpreter =
        Interpreter::new(program, host).with_root(&oska_syntax::Frame::test(&test.name));
    if covered {
        interpreter = interpreter.with_coverage();
    }
    let outcome = interpreter.run_test(&test.body, test_context(seed));
    (outcome, interpreter.take_coverage())
}

/// The seed of the test named `label` in `tests`, if it used its `t.sched`.
fn seed_of(tests: &[TestResult], label: &str) -> Option<u64> {
    tests.iter().find(|t| t.label() == label)?.seed
}

/// `t`: a `TestContext`, holding the capabilities the prelude declares
/// it with, in order. Which world they reach is the host's business.
fn test_context(seed: u64) -> Value {
    let fields = builtins::test_context_fields()
        .iter()
        .map(|ty| {
            if *ty == builtins::APPROVER {
                // `t.approver`, which answers from the test's script.
                return Value::Struct {
                    ty: builtins::APPROVER.into(),
                    fields: std::sync::Arc::new(vec![
                        Value::Capability(Capability::Stdin),
                        Value::Capability(Capability::Stderr),
                    ]),
                };
            }
            if *ty == builtins::SCHED {
                // `t.sched`, which carries the seed.
                return Value::Capability(Capability::Sched(seed));
            }
            #[expect(
                clippy::expect_used,
                reason = "the checker builds a `TestContext` only from capabilities that have a runtime"
            )]
            let capability =
                Capability::granted(ty).expect("a `TestContext` capability has a runtime");
            Value::Capability(capability)
        })
        .collect();
    Value::Struct {
        ty: builtins::TEST_CONTEXT.into(),
        fields: std::sync::Arc::new(fields),
    }
}

/// The host a test runs on. Its world, what `t.fs`, `t.clock`, and
/// `t.random` reach, is a fresh [`FakeHost`] for a plain test and the
/// given host for an `#[integration]` one. Either way stdout is recorded,
/// for `t.printed()`, and stderr goes to the given host, each line
/// prefixed with `[name] `, so the output of each test can be told apart.
struct TestHost<'h> {
    /// The stand-ins, or `None` to use `given`.
    fake: Option<FakeHost>,
    given: &'h mut dyn Host,
    /// `[name] `, the name escaped.
    prefix: String,
    printed: Vec<String>,
    /// What each snapshot assertion was given, with its span, in order.
    snapshots: Vec<SnapshotRecord>,
    /// Whether the next stderr text starts a line.
    line_start: bool,
}

impl<'h> TestHost<'h> {
    fn new(fake: Option<FakeHost>, given: &'h mut dyn Host, test: &Test) -> Self {
        TestHost {
            fake,
            given,
            prefix: format!("[{}] ", escape_control(&test.name)),
            printed: Vec::new(),
            snapshots: Vec::new(),
            line_start: true,
        }
    }

    fn world(&mut self) -> &mut dyn Host {
        match &mut self.fake {
            Some(fake) => fake,
            None => &mut *self.given,
        }
    }
}

impl Host for TestHost<'_> {
    fn write_stdout(&mut self, text: &str) -> io::Result<()> {
        self.printed
            .push(text.strip_suffix('\n').unwrap_or(text).to_string());
        Ok(())
    }

    fn printed(&self) -> Vec<String> {
        self.printed.clone()
    }

    fn record_snapshot(&mut self, record: SnapshotRecord) {
        self.snapshots.push(record);
    }

    fn write_stderr(&mut self, text: &str) -> io::Result<()> {
        let mut prefixed = String::with_capacity(text.len() + self.prefix.len());
        for piece in text.split_inclusive('\n') {
            if self.line_start {
                prefixed.push_str(&self.prefix);
            }
            prefixed.push_str(piece);
            self.line_start = piece.ends_with('\n');
        }
        self.given.write_stderr(&prefixed)
    }

    fn read_line(&mut self) -> io::Result<Option<String>> {
        self.world().read_line()
    }

    fn env_var(&mut self, name: &str) -> Option<String> {
        self.world().env_var(name)
    }

    fn embedded_asset(&mut self, name: &str) -> Option<Vec<u8>> {
        self.world().embedded_asset(name)
    }

    fn now_millis(&mut self) -> i128 {
        self.world().now_millis()
    }

    fn next_random(&mut self) -> u64 {
        self.world().next_random()
    }

    fn secure_bytes(&mut self, len: usize) -> io::Result<Vec<u8>> {
        self.world().secure_bytes(len)
    }

    fn open_root(&mut self, path: &Path) -> io::Result<RootHandle> {
        self.world().open_root(path)
    }

    fn open_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<RootHandle> {
        self.world().open_beneath(root, names)
    }

    fn open_file_root(&mut self, path: &Path) -> io::Result<RootHandle> {
        self.world().open_file_root(path)
    }

    fn open_file_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<RootHandle> {
        self.world().open_file_beneath(root, names)
    }

    fn read_file_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<Vec<u8>> {
        self.world().read_file_beneath(root, names)
    }

    fn write_file_beneath(
        &mut self,
        root: &RootHandle,
        names: &[String],
        contents: &[u8],
    ) -> io::Result<()> {
        self.world().write_file_beneath(root, names, contents)
    }

    fn write_private_file_beneath(
        &mut self,
        root: &RootHandle,
        names: &[String],
        contents: &[u8],
    ) -> io::Result<()> {
        self.world()
            .write_private_file_beneath(root, names, contents)
    }

    fn create_dir_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<()> {
        self.world().create_dir_beneath(root, names)
    }

    fn lock_beneath(&mut self, root: &RootHandle) -> io::Result<crate::host::DirLock> {
        self.world().lock_beneath(root)
    }

    fn list_dir_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<Vec<String>> {
        self.world().list_dir_beneath(root, names)
    }

    fn exists_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<bool> {
        self.world().exists_beneath(root, names)
    }

    fn metadata_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<Meta> {
        self.world().metadata_beneath(root, names)
    }

    fn append_file_beneath(
        &mut self,
        root: &RootHandle,
        names: &[String],
        contents: &[u8],
    ) -> io::Result<()> {
        self.world().append_file_beneath(root, names, contents)
    }

    fn sync_file_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<()> {
        self.world().sync_file_beneath(root, names)
    }

    fn sync_dir_beneath(&mut self, root: &RootHandle) -> io::Result<()> {
        self.world().sync_dir_beneath(root)
    }

    fn remove_file_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<()> {
        self.world().remove_file_beneath(root, names)
    }

    fn remove_dir_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<()> {
        self.world().remove_dir_beneath(root, names)
    }

    fn rename_beneath(
        &mut self,
        root: &RootHandle,
        from: &[String],
        to: &[String],
    ) -> io::Result<()> {
        self.world().rename_beneath(root, from, to)
    }

    fn net_connect(&mut self, host: &str, port: i128) -> io::Result<oska_sys::NetStream> {
        self.world().net_connect(host, port)
    }

    fn net_listen_loopback(&mut self, port: i128) -> io::Result<oska_sys::NetListener> {
        self.world().net_listen_loopback(port)
    }

    fn net_exchange_datagram(
        &mut self,
        host: &str,
        port: i128,
        message: &[u8],
    ) -> io::Result<Vec<u8>> {
        self.world().net_exchange_datagram(host, port, message)
    }

    fn net_name_servers(&mut self) -> io::Result<Vec<String>> {
        self.world().net_name_servers()
    }

    fn syncs(&self) -> Vec<String> {
        match &self.fake {
            Some(fake) => fake.syncs(),
            None => self.given.syncs(),
        }
    }

    fn net_attempts(&self) -> Vec<String> {
        match &self.fake {
            Some(fake) => fake.net_attempts(),
            None => self.given.net_attempts(),
        }
    }

    fn take_output(&mut self) -> Output {
        Output::default()
    }
}

// ---- `TestContext` intrinsics ------------------------------------------

/// The `TestContext` methods: those that compare through `Eq`, which may
/// be the program's own impl, call back into it.
pub const INTRINSICS: Table = &[
    ("TestContext.assert", Plain(assert)),
    ("TestContext.fail", Plain(fail)),
    ("TestContext.net_attempts", Plain(net_attempts)),
    ("TestContext.printed", Plain(printed)),
    (ASSERT_SNAPSHOT, HigherOrder(assert_snapshot)),
    ("TestContext.assert_eq", HigherOrder(assert_eq)),
    ("TestContext.assert_ne", HigherOrder(assert_ne)),
];

/// `t.assert(cond)`: fails the test when `cond` is false.
fn assert(_: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    if args[1].as_bool() {
        return Ok(Value::Unit);
    }
    Err(Panic::new(
        codes::ASSERT_FAILED,
        "assertion failed: the condition is false",
        span,
    ))
}

/// `t.fail(message)`: fails the test with `message`.
fn fail(_: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    Err(Panic::new(codes::TEST_FAILED, args[1].as_str(), span))
}

/// `t.printed()`: every line printed to `t.stdout` so far, one per
/// `println`.
fn printed(host: &mut dyn Host, _: &mut Args, _: Span) -> Result<Value, Panic> {
    let lines = host.printed().iter().map(|l| Value::str(l)).collect();
    Ok(Value::List(std::sync::Arc::new(lines)))
}

/// `t.net_attempts()`: where the program tried to connect or listen, in
/// order.
fn net_attempts(host: &mut dyn Host, _: &mut Args, _: Span) -> Result<Value, Panic> {
    let attempts = host.net_attempts().iter().map(|a| Value::str(a)).collect();
    Ok(Value::List(std::sync::Arc::new(attempts)))
}

/// `t.assert_snapshot(value)`: records `value`, as `dbg` renders it, for
/// the test runner to compare with its snapshot after the test, with the
/// call stack a failure of it reports.
fn assert_snapshot(
    interp: &mut Interpreter<'_, '_>,
    args: &mut Args,
    span: Span,
) -> Result<Value, Panic> {
    let record = SnapshotRecord {
        span,
        value: shown(&args[1]),
        frames: interp.frames_at(span),
    };
    interp.host().record_snapshot(record);
    Ok(Value::Unit)
}

/// `t.assert_eq(actual, expected)`: fails the test when they differ.
fn assert_eq(
    interp: &mut Interpreter<'_, '_>,
    args: &mut Args,
    span: Span,
) -> Result<Value, Panic> {
    #[expect(
        clippy::expect_used,
        reason = "the checker types `assert_eq` with two arguments"
    )]
    let expected = args.pop().expect("`expected`");
    #[expect(
        clippy::expect_used,
        reason = "the checker types `assert_eq` with two arguments"
    )]
    let actual = args.pop().expect("`actual`");
    if equal(interp, &actual, &expected, span)? {
        return Ok(Value::Unit);
    }
    Err(Panic::new(
        codes::ASSERT_EQ_FAILED,
        format!(
            "assertion failed: `actual == expected`: actual {}, expected {}",
            shown(&actual),
            shown(&expected)
        ),
        span,
    ))
}

/// `t.assert_ne(actual, other)`: fails the test when they are equal.
fn assert_ne(
    interp: &mut Interpreter<'_, '_>,
    args: &mut Args,
    span: Span,
) -> Result<Value, Panic> {
    #[expect(
        clippy::expect_used,
        reason = "the checker types `assert_ne` with two arguments"
    )]
    let other = args.pop().expect("`other`");
    #[expect(
        clippy::expect_used,
        reason = "the checker types `assert_ne` with two arguments"
    )]
    let actual = args.pop().expect("`actual`");
    if !equal(interp, &actual, &other, span)? {
        return Ok(Value::Unit);
    }
    Err(Panic::new(
        codes::ASSERT_NE_FAILED,
        format!(
            "assertion failed: `actual != other`: both are {}",
            shown(&actual)
        ),
        span,
    ))
}

/// Whether `a` and `b` are equal through `Eq` for their type.
fn equal(
    interp: &mut Interpreter<'_, '_>,
    a: &Value,
    b: &Value,
    span: Span,
) -> Result<bool, Panic> {
    Ok(interp
        .call_trait(builtins::EQ_EQ, a.clone(), vec![b.clone()], span)?
        .as_bool())
}

/// `value` as a failure message shows it: as `dbg` does, so a secret is
/// `<redacted>`.
fn shown(value: &Value) -> String {
    let mut out = String::new();
    debug(value, &mut out);
    out
}

/// Run the plain test `test` on a fresh [`FakeHost`], as [`test_program`]
/// does, counting its steps by frame (`oskac profile`, [`crate::profile`]).
/// The test runs under `limits`, as `oskac run` would.
pub(crate) fn run_profiled(
    program: &Program,
    test: &Test,
    limits: oska_check::limits::Limits,
) -> (Result<(), Panic>, crate::profile::Data) {
    on_interpreter_stack(|| {
        // The values the test makes are counted, with the meter that
        // `--max-memory` uses, under its limit if there is one.
        let _profiling = crate::memory::Profiling::start(limits.max_memory);
        let mut outer = FakeHost::new();
        let mut host = TestHost::new(Some(FakeHost::new()), &mut outer, test);
        let mut interpreter = Interpreter::new(program, &mut host)
            .with_root(&oska_syntax::Frame::test(&test.name))
            .with_limits(limits)
            .with_profile();
        let outcome = interpreter.run_test(&test.body, test_context(DEFAULT_SEED));
        let counters = interpreter.take_profile().unwrap_or_default();
        (outcome, counters)
    })
}
