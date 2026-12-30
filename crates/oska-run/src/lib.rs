// SPDX-License-Identifier: Apache-2.0
//! Interpreter for the Oska programming language.
//!
//! [`run`] checks a source file, refuses it if the checker reports any
//! diagnostic, and otherwise runs the **checked program** the checker
//! produced (ADR 0007): `main` gets exactly the capabilities it declares.
//! Everything the program does to the outside world goes through a
//! [`Host`]: [`RealHost`] for `oskac run`, [`FakeHost`] for tests.
//!
//! - `support.rs` refuses, before it starts, a program that uses
//!   something the interpreter cannot run yet (`E0380`). [`run`] also
//!   refuses a capability (`E0370`) or `std` module (`E0371`) that has no
//!   runtime yet.
//! - `confine.rs` keeps a directory or file capability inside its root.
//! - `prng.rs` is the generator behind `Random`.
//! - `interp.rs` evaluates the checked program.
//! - `ops.rs` implements operators, with checked integer arithmetic.
//! - `intrinsics.rs` implements body-less prelude functions,
//!   `data.rs` those of `List` and `String`, `traits.rs` the
//!   prelude's trait impls, such as `Eq for Int`, and `html.rs` the
//!   `std.html` module.
//! - `tasks.rs` runs `scope` blocks and their spawned tasks.
//! - `testing.rs` runs `test` blocks for [`test`] (`oskac test`), and
//!   implements `TestContext`'s methods; `snapshots.rs` numbers, compares
//!   and writes what snapshot assertions record.
//! - `panics.rs` defines panics and every runtime code.
//! - `value.rs` defines runtime values.
//! - `host.rs` defines the hosts.
//!
//! # Exit codes
//!
//! - `0`: `main` returned `Ok` or `()`. On [`RealHost`], a write to a
//!   stdout whose reader has gone also ends the process with 0, there and
//!   then.
//! - `1`: the checker refused the program, or `main` returned `Err`.
//! - `2`: the program uses something the interpreter cannot run yet, so
//!   it was refused before it started (`E0370`, `E0371`, `E0380`).
//! - `101`: the program panicked.

use std::sync::Arc;

use oska_check::program::Program;
use oska_syntax::Diagnostic;

mod approval;
mod budget;
mod bytes;
mod confine;
mod crash_fs;
mod data;
mod embedded;
mod float;
mod host;
mod html;
mod int_methods;
mod interp;
mod intrinsics;
mod keys;
mod memory;
mod net;
mod ops;
mod panics;
mod prng;
pub mod profile;
mod resolve;
mod secrets;
pub mod snapshots;
mod support;
mod tasks;
pub use tasks::{set_workers, workers, workers_flag};
mod testing;
mod traits;
mod value;

pub use crash_fs::{explore, Crash, CrashHost, CrashRecording, Event as CrashEvent, Tears};
pub use host::{
    DirLock, EmbeddedCompress, EmbeddedEncryption, EmbeddedObscure, FakeHost, FakeWorld, Host,
    KeySource, Output, RealHost, RootHandle, FAKE_SEED,
};
pub use interp::MAX_CALL_DEPTH;
pub use oska_check::limits::Limits;
pub use panics::codes;
pub use resolve::Files as NameFiles;
pub use testing::{
    escape_control, test, test_duration_ms, test_program, test_program_covered, test_refusal,
    test_report, test_result, Filtered, Hits, TestOptions, TestReport, TestResult, TestStatus,
    DEFAULT_SEED,
};

use interp::{Interpreter, Stream};
use oska_check::builtins;
use panics::Panic;
use value::{Capability, Value};

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// What the program wrote to stdout, as the host recorded it: all of
    /// it on [`FakeHost`], nothing on [`RealHost`], which writes straight
    /// to the terminal.
    pub stdout: String,
    /// What the program and the runtime wrote to stderr, as the host
    /// recorded it.
    pub stderr: String,
    /// The process exit code.
    pub exit_code: i32,
    /// The panic that stopped the program, shaped like a diagnostic with
    /// a `P`-code.
    pub panic: Option<Diagnostic>,
    /// The diagnostics that refused the program before it started. When
    /// there are any, nothing ran.
    pub diagnostics: Vec<Diagnostic>,
}

impl RunOutcome {
    fn new(exit_code: i32, host: &mut dyn Host) -> Self {
        let output = host.take_output();
        RunOutcome {
            stdout: output.stdout,
            stderr: output.stderr,
            exit_code,
            panic: None,
            diagnostics: Vec::new(),
        }
    }
}

/// The exit code of a program that panicked: it has a bug.
pub const PANIC_EXIT_CODE: i32 = 101;

/// The exit code of a program the interpreter cannot run yet.
pub const UNSUPPORTED_EXIT_CODE: i32 = 2;

/// The stack of the thread an interpreter runs on. Only what is used is
/// ever touched; the rest is address space. Calls stop with `P0021` at
/// [`interp::MAX_CALL_DEPTH`], or sooner when a program's calls take so
/// much stack each that it would run out first.
pub const STACK_SIZE: usize = 256 * 1024 * 1024;

/// `f`'s result, computed on a thread of its own with a [`STACK_SIZE`]
/// stack, or on this thread when the OS will not start one. A Rust panic
/// in `f` is passed on to the caller.
pub(crate) fn on_interpreter_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    let f = std::sync::Mutex::new(Some(f));
    #[expect(
        clippy::expect_used,
        reason = "`on_interpreter_stack` runs `f` once, and the lock is held only to take it"
    )]
    let take = |f: &std::sync::Mutex<Option<_>>| {
        f.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .expect("`f` runs once")
    };
    std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .name("oska-interpreter".to_string())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, || {
                interp::mark_stack_top(STACK_SIZE);
                take(&f)()
            });
        match spawned {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(_) => take(&f)(),
        }
    })
}

/// Check and run `src` on `host`. `args` are the program's arguments,
/// the program path first.
///
/// The program runs on a thread of its own with a large stack
/// ([`STACK_SIZE`]), and calls nested deeper than it allows panic with
/// `P0021`, so runaway recursion ends the program with a panic rather
/// than crashing the process.
pub fn run(src: &str, host: &mut dyn Host, args: &[String]) -> RunOutcome {
    run_with_limits(src, host, args, Limits::NONE)
}

/// [`run`] under the run `limits` (spec #446): a program that reaches one
/// panics with its code (`P0038` for `--max-steps`, `P0039` for
/// `--timeout`, `P0040` for `--max-memory`, `P0041` for `--max-output`).
pub fn run_with_limits(
    src: &str,
    host: &mut dyn Host,
    args: &[String],
    limits: Limits,
) -> RunOutcome {
    on_interpreter_stack(|| check_and_run(src, host, args, limits))
}

/// Run an already **checked program** on `host`, as [`run`] does after it
/// has checked its source: `oskac run` on a package checks the package
/// (`oska_check::check_package`) and passes its program here. `args` are
/// the program's arguments, the program path first.
pub fn run_program(program: &Program, host: &mut dyn Host, args: &[String]) -> RunOutcome {
    run_program_with_limits(program, host, args, Limits::NONE)
}

/// [`run_program`] under the run `limits`, as [`run_with_limits`].
pub fn run_program_with_limits(
    program: &Program,
    host: &mut dyn Host,
    args: &[String],
    limits: Limits,
) -> RunOutcome {
    on_interpreter_stack(|| run_checked(program, host, args, limits))
}

fn check_and_run(src: &str, host: &mut dyn Host, args: &[String], limits: Limits) -> RunOutcome {
    run_report(oska_check::check_module(src), host, args, limits)
}

/// Run what `report` checked, or refuse it with the report's diagnostics:
/// a report with no program (an error node, ADR 0066, or any error) runs
/// nothing.
pub fn run_report(
    report: oska_check::CheckReport,
    host: &mut dyn Host,
    args: &[String],
    limits: Limits,
) -> RunOutcome {
    let Some(program) = report.runnable() else {
        let mut outcome = RunOutcome::new(1, host);
        outcome.diagnostics = report.diagnostics;
        return outcome;
    };
    run_checked(program, host, args, limits)
}

/// Why [`run_program`] would refuse to run `program` at all (`E0370`,
/// `E0371`, `E0380`), if it would.
pub fn refusal(program: &Program) -> Option<Diagnostic> {
    unimplemented_module(program)
        .or_else(|| ungranted(program))
        .or_else(|| support::unsupported(program))
}

fn run_checked(
    program: &Program,
    host: &mut dyn Host,
    args: &[String],
    limits: Limits,
) -> RunOutcome {
    if let Some(refusal) = refusal(program) {
        let mut outcome = RunOutcome::new(UNSUPPORTED_EXIT_CODE, host);
        outcome.diagnostics.push(refusal);
        return outcome;
    }
    outcome_of(run_main(program, host, args, limits, None), host)
}

/// How a run that ended with `result` ended.
fn outcome_of(result: Result<(), Stop>, host: &mut dyn Host) -> RunOutcome {
    match result {
        Ok(()) => RunOutcome::new(0, host),
        Err(Stop::Failed) => RunOutcome::new(1, host),
        Err(Stop::Panicked(panic)) => {
            let mut outcome = RunOutcome::new(PANIC_EXIT_CODE, host);
            outcome.panic = Some(panic.into_diagnostic());
            outcome
        }
    }
}

/// [`run_main`] counting its steps and values into `data`.
fn run_main_profiled(
    program: &Program,
    host: &mut dyn Host,
    args: &[String],
    limits: Limits,
    data: &mut Option<profile::Data>,
) -> Result<(), Stop> {
    run_main(program, host, args, limits, Some(data))
}

/// The `std` modules the runtime implements.
///
/// `std.budget` is one: its `Budget` runs. `std.sched` holds only the
/// `Sched` capability, which has no runtime, so a program that is given one
/// is refused for the capability (`E0370`), not for the import.
const IMPLEMENTED_MODULES: &[&str] = &[
    embedded::MODULE,
    html::MODULE,
    "std.approval",
    "std.test",
    "std.budget",
    "std.sched",
];

/// Whether the runtime runs the `std` module at `path`, such as
/// `std.html`: a program that imports one that it does not is refused
/// (`E0371`). The API reference marks the others as checking only.
/// A module written in Oska, such as `std.json`, runs as the program's
/// own code does.
pub fn runs_module(path: &str) -> bool {
    IMPLEMENTED_MODULES.contains(&path) || oska_check::std_module_written_in_oska(path)
}

/// Whether the built-in capability named `name` has a runtime: a program
/// given one that has none is refused (`E0370`).
pub fn runs_capability(name: &str) -> bool {
    Capability::implemented(name)
}

/// The refusal for the first import of a `std` module that has no runtime
/// yet, whether or not the program calls it.
pub(crate) fn unimplemented_module(program: &Program) -> Option<Diagnostic> {
    let (module, span) = program.imports.iter().find(|(module, _)| {
        builtins::std_module_of(module).is_some_and(|m| !IMPLEMENTED_MODULES.contains(&m))
    })?;
    Some(Diagnostic::new(
        codes::UNIMPLEMENTED_MODULE,
        format!("`oskac run` cannot run a program that uses `{module}` yet: it has no runtime"),
        *span,
    ))
}

/// The refusal for a parameter of `main` that the runtime cannot grant:
/// `E0370` for a directory or file capability, which only attenuation makes, or a
/// capability with no runtime yet, and `E0380` for anything else.
fn ungranted(program: &Program) -> Option<Diagnostic> {
    let main = program.functions.get("main")?;
    let param = main
        .params
        .iter()
        .map(|p| p.ty.to_string())
        .find(|ty| ty != builtins::ARGS && Capability::granted(ty).is_none())?;
    let (code, message) = if Capability::implemented(&param) {
        let (kind, how) = match param.as_str() {
            "HostConnect" => ("host", "`restrict_to` on `Net` or `NetConnect`"),
            "LoopbackListen" => ("loopback listener", "`restrict_to_loopback` on `NetListen`"),
            "Sched" => ("scheduler", "a test's `t.sched`"),
            "AcmeDomain" => ("domain", "`restrict_to` on `Acme`"),
            _ if param.starts_with("File") => (
                "file",
                "`restrict_to_file` on `FsRead`, `FsWrite` or a directory capability",
            ),
            _ => ("directory", "`restrict_to` on `Fs`, `FsRead` or `FsWrite`"),
        };
        (
            codes::UNIMPLEMENTED_CAPABILITY,
            format!(
                "`oskac run` cannot grant `{}`: only attenuation makes a {kind} capability, \
                 with {how}",
                param
            ),
        )
    } else if builtins::is_capability(&param) {
        (
            codes::UNIMPLEMENTED_CAPABILITY,
            format!(
                "`oskac run` cannot grant `{}` yet: the capability has no runtime",
                param
            ),
        )
    } else {
        (
            codes::UNSUPPORTED,
            format!("the interpreter cannot run a program given `{}` yet", param),
        )
    };
    Some(Diagnostic::new(code, message, main.body.span))
}

/// Why a program stopped before `main` returned success.
enum Stop {
    /// `main` returned `Err`, whose text is already on stderr: an
    /// expected failure.
    Failed,
    /// A bug.
    Panicked(Panic),
}

impl From<Panic> for Stop {
    fn from(panic: Panic) -> Self {
        Stop::Panicked(panic)
    }
}

/// Run `main`, granting each parameter the capability its type names, and
/// `args` to an `Args` parameter. When it returns `Err(e)`, `e`'s
/// `Display` text goes to stderr.
fn run_main(
    program: &Program,
    host: &mut dyn Host,
    args: &[String],
    limits: Limits,
    profile: Option<&mut Option<profile::Data>>,
) -> Result<(), Stop> {
    let Some(main) = program.functions.get("main") else {
        return Ok(());
    };
    let values = main
        .params
        .iter()
        .filter_map(|param| {
            let ty = param.ty.to_string();
            if ty == builtins::ARGS {
                Some(Value::Args(
                    args.iter().map(|a| Arc::from(a.as_str())).collect(),
                ))
            } else {
                Capability::granted(&ty).map(Value::Capability)
            }
        })
        .collect();
    // Under `--max-memory`, this thread's values are counted until the
    // run ends (`memory.rs`).
    // Profiling counts them too, under the limit if there is one.
    let _metering = limits
        .max_memory
        .filter(|_| profile.is_none())
        .map(memory::Metering::start);
    let _profiling = profile
        .as_ref()
        .map(|_| memory::Profiling::start(limits.max_memory));
    let mut interpreter = Interpreter::new(program, host).with_limits(limits);
    if profile.is_some() {
        interpreter = interpreter.with_profile();
    }
    let result = run_main_in(&mut interpreter, main, values);
    if let Some(out) = profile {
        *out = interpreter.take_profile();
    }
    result
}

/// `main`'s run in `interpreter`: see [`run_main`].
fn run_main_in(
    interpreter: &mut Interpreter,
    main: &oska_check::program::Function,
    values: Vec<Value>,
) -> Result<(), Stop> {
    // Nothing in the program calls `main`: its body stands for the call.
    let value = interpreter
        .call(main, values, main.body.span)
        .map_err(|panic| interpreter.stamped(panic))?;
    if !(value.type_tag() == builtins::RESULT && value.is_variant(builtins::ERR)) {
        return Ok(());
    }
    // The checker requires `main`'s error type to implement `Display`.
    let error = value.fields()[0].clone();
    let span = main.body.span;
    let text = interpreter
        .call_trait(builtins::DISPLAY_TO_STRING, error, Vec::new(), span)
        .map_err(|panic| interpreter.stamped(panic))?;
    // The program has failed either way: a stderr that cannot be written
    // loses the message, not the exit code. The message is the program's
    // own text, so it counts toward `--max-output`.
    let line = format!("{}\n", text.as_str());
    let _ = interpreter
        .write_output(Stream::Stderr, &line, span)
        .map_err(|panic| interpreter.stamped(panic))?;
    Err(Stop::Failed)
}
