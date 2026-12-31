// SPDX-License-Identifier: Apache-2.0
//! The native backend: a checked program to an executable for a target
//! platform ([`Target`]), with no assembler or linker (ADR 0011).
//! `linux-aarch64`, `linux-x86_64`, `macos-aarch64`, `macos-x86_64` and
//! `windows-x86_64` have backends. A Linux executable is static, with no
//! C library.
//!
//! [`build`] runs the pipeline:
//!
//! 1. `lower.rs`: the checked program, and the toolchain's own `std.rt`
//!    (ADR 0013), checked with [`oska_check::check_toolchain_rt`], to the
//!    backend's code (`ir.rs`), from the generated entry point `_start`
//!    through every function it reaches. `layout.rs` says how values are
//!    represented and `intrinsics/` how body-less functions are
//!    implemented. Anything the backend cannot compile yet is refused
//!    here, with `E0390`.
//!    `optimize.rs` then cleans up the code and inlines small functions.
//!    `constant_time.rs` checks the result: no branch and no memory
//!    address depends on a secret, or the build fails with an internal
//!    error (ADR 0012).
//! 2. The target's code generator (`target.rs`): `aarch64.rs` or
//!    `x86_64.rs`, with register allocation (`regalloc.rs`), instruction
//!    selection and encoding.
//! 3. `elf.rs`, `macho.rs` or `pe.rs`: the file, for Linux, macOS or
//!    Windows.
//!
//! The crate reads only the checked program, never the syntax tree, has
//! no `unsafe`, and its output depends on the program and the target
//! alone, never on the host.

use oska_check::limits::Limits;
use oska_check::program::Program;
use oska_syntax::{Diagnostic, Frame, Frames, SnapshotRecord, Span};

pub use target::{Asset, KeySource, Target};
pub use wasm_program::Wasm32;

mod aarch64;
#[cfg(test)]
mod atomic_tests;
mod constant_time;
#[doc(hidden)]
pub mod elf;
#[cfg(any(test, feature = "inspect"))]
#[doc(hidden)]
pub mod inspect;
mod intrinsics;
#[doc(hidden)]
pub mod ir;
mod layout;
mod lower;
#[doc(hidden)]
pub mod macho;
mod optimize;
#[cfg(test)]
mod parallel_tests;
#[doc(hidden)]
pub mod pe;
mod regalloc;
mod sha256;
mod target;
#[doc(hidden)]
pub mod wasm;
#[doc(hidden)]
pub mod wasm_flow;
mod wasm_program;
#[doc(hidden)]
pub mod wasm_runtime;
mod x86_64;

/// The codes the native backend reports.
pub mod codes {
    /// The program imports a `std` module that has no runtime yet, such
    /// as `std.sql`: the interpreter's code for the same refusal.
    pub const UNIMPLEMENTED_MODULE: &str = "E0371";
    /// The program uses something the native backend cannot compile yet.
    pub const UNSUPPORTED: &str = "E0390";
    /// The executable could not be written, or, for `oskac run` and
    /// `oskac test`, written or started in the temporary directory.
    pub const UNWRITABLE_OUTPUT: &str = "E0391";
    /// A native test process ended in a way no test can make it end (a
    /// signal killed it, or it exited with no report of its own), or the
    /// program `oskac run` ran natively died of a signal only a fault
    /// raises. A fault in the native backend, never in the program.
    pub const PROCESS_FAULT: &str = "E0392";
    /// `--target` names no supported platform.
    pub const UNKNOWN_PLATFORM: &str = "E0393";
    /// `--target` names a supported platform with no native backend yet.
    pub const NO_BACKEND: &str = "E0394";
    /// `oskac release` has no `--version`, or one that is not `X.Y.Z`.
    pub const BAD_VERSION: &str = "E0395";
    /// `oskac release` has no `--key`, or one that is not an SSH signing
    /// key, or `ssh-keygen` could not sign with it.
    pub const NOT_A_SIGNING_KEY: &str = "E0396";
    /// `oskac release` on a program whose name cannot name a release.
    pub const BAD_RELEASE_NAME: &str = "E0397";
    /// The backend's own code would make a branch or a memory address
    /// depend on a secret (`constant_time.rs`): an internal error, a bug
    /// in the backend, never in the program.
    pub const NOT_CONSTANT_TIME: &str = "E0398";
    /// `oskac build --target wasm32` on a program that can reach an
    /// operation on a secret integer, without `--allow-variable-time`
    /// (ADR 0047): the engine decides how long it takes.
    pub const WASM_VARIABLE_TIME: &str = "E0438";
    /// An embedded asset's file could not be read (ADR 0060, ticket
    /// #1179): a build error, before the backend is called, never a
    /// checker diagnostic.
    pub const UNREADABLE_EMBEDDED_ASSET: &str = "E0442";

    /// The backend's own codes, in the order `docs/runtime.md` lists
    /// them. `E0371` is the interpreter's, shared.
    pub const ALL: [&str; 11] = [
        UNSUPPORTED,
        UNWRITABLE_OUTPUT,
        PROCESS_FAULT,
        UNKNOWN_PLATFORM,
        NO_BACKEND,
        BAD_VERSION,
        NOT_A_SIGNING_KEY,
        BAD_RELEASE_NAME,
        NOT_CONSTANT_TIME,
        WASM_VARIABLE_TIME,
        UNREADABLE_EMBEDDED_ASSET,
    ];

    /// The `P`-codes native code panics with: the interpreter's.
    /// `P0039` is never the program's own: `oskac` stops a native program
    /// at its `--timeout` and reports it, and `P0014` is the test
    /// runner's, after a test has run (`oska_run::snapshots`).
    pub const PANICS: [&str; 32] = [
        "P0001",
        "P0002",
        "P0003",
        "P0004",
        "P0005",
        "P0006",
        "P0007",
        "P0008",
        "P0010",
        "P0011",
        "P0012",
        "P0013",
        "P0014",
        "P0020",
        "P0021",
        "P0035",
        "P0036",
        "P0037",
        oska_check::limits::codes::STEP_LIMIT,
        oska_check::limits::codes::TIME_LIMIT,
        oska_check::limits::codes::MEMORY_LIMIT,
        oska_check::limits::codes::OUTPUT_LIMIT,
        "P0042",
        "P0043",
        "P0044",
        "P0045",
        "P0046",
        // Defined ahead of the functions that panic with them (ADR 0027).
        "P0047",
        "P0048",
        "P0049",
        "P0050",
        "P0051",
    ];
}

/// The span of a refusal that is about no construct in particular.
const NOWHERE: Span = Span { start: 0, end: 0 };

/// The `std` modules that have a runtime on some backend. A program that
/// imports any other, such as `std.sql`, is refused, as the interpreter
/// refuses it (`oska-run`'s `IMPLEMENTED_MODULES`); a call into one the
/// native backend has no runtime for yet is refused where it is made.
const MODULES_WITH_A_RUNTIME: &[&str] = &[
    "std.html",
    "std.embedded",
    "std.approval",
    "std.test",
    "std.budget",
    "std.sched",
];

/// How the caller places a panic in its source, as `oskac` reports it. A
/// native panic report names the place its span is, and its frames', as
/// the interpreter's does, so the executable carries what this gives for
/// every panic site and every call.
pub trait Locate {
    /// `diagnostic`, whose span is an offset into the program, with its
    /// file, line and column, and its message worded as code there
    /// words it.
    fn locate(&self, diagnostic: Diagnostic) -> Diagnostic;

    /// `frame`, whose span is an offset into the program, placed as
    /// [`Locate::locate`] places a diagnostic's frames.
    fn locate_frame(&self, frame: Frame) -> Frame;

    /// Whether it places anything: a report is for a person then, and
    /// otherwise for `oskac` to read back and place ([`test_failure`]).
    fn places(&self) -> bool;
}

/// The [`Locate`] that places nothing: a report for `oskac` to read back
/// ([`test_failure`]).
pub struct Unplaced;

impl Locate for Unplaced {
    fn locate(&self, diagnostic: Diagnostic) -> Diagnostic {
        diagnostic
    }

    fn locate_frame(&self, frame: Frame) -> Frame {
        frame
    }

    fn places(&self) -> bool {
        false
    }
}

/// How deeply calls of the program's functions nest before it panics
/// with `P0021`: the interpreter's limit.
pub const MAX_CALL_DEPTH: u32 = lower::MAX_CALL_DEPTH;

/// Compile `program`, which checked with no diagnostic, to an executable
/// for `target`: the file's bytes. `locate` places a panic site in the
/// source. A program the backend cannot compile yet is refused with the
/// diagnostic that says why.
pub fn build(
    program: &Program,
    target: Target,
    locate: &dyn Locate,
) -> Result<Vec<u8>, Diagnostic> {
    build_limited(program, target, locate, Limits::NONE)
}

/// [`build`], for `oskac run` under the run `limits` (spec #446): the
/// executable stops with a limit's panic (`P0038` for `--max-steps`,
/// `P0041` for `--max-output`, `P0040` for `--max-memory`) when the
/// program reaches it, at the same step or write as the interpreter.
/// The checks are in the generated code and `std.rt`, behind the
/// intrinsics that exist (ADR 0013); with no limit the executable is
/// [`build`]'s, byte for byte.
pub fn build_limited(
    program: &Program,
    target: Target,
    locate: &dyn Locate,
    limits: Limits,
) -> Result<Vec<u8>, Diagnostic> {
    build_hooked(program, target, locate, limits, false)
}

/// [`build_limited`], and `dns_test_hooks` says whether the executable's
/// name resolution honors the environment variables `OSKA_DNS_HOSTS`,
/// `OSKA_DNS_RESOLV_CONF` and `OSKA_DNS_PORT` (ADR 0026). It is a constant
/// written into the executable: only the compiler's caller sets it, and
/// `connect`'s flag never comes from a program or its environment. [`build`] and [`build_limited`]
/// leave the hooks off; `oskac` turns them on in debug builds alone.
pub fn build_hooked(
    program: &Program,
    target: Target,
    locate: &dyn Locate,
    limits: Limits,
    dns_test_hooks: bool,
) -> Result<Vec<u8>, Diagnostic> {
    build_embedded(
        program,
        target,
        locate,
        limits,
        dns_test_hooks,
        &[],
        None,
        None,
    )
}

/// [`build_hooked`], embedding `assets` in the executable (ADR 0060,
/// ticket #1178), so `std.embedded.read` decodes them: each is placed
/// the way the target's file format places it ([`elf::write`],
/// [`macho::write`] or [`pe::write`]), plain, encrypted with
/// `key_source`'s key (`--embed-encrypt`, ticket #1181), obscured with
/// `obscure_key` (`--embed-obscure`, ticket #1182), or both — the
/// caller (`oskac`) has already sealed `assets.bytes` with whichever of
/// these apply, in that order, so this only records `obscure_key`
/// itself in the manifest (there is no external source for it to name,
/// unlike `key_source`) and writes the bytes it is given. Empty,
/// [`build_hooked`] is byte for byte this.
#[expect(
    clippy::too_many_arguments,
    reason = "every argument names a distinct, independent build input (ADR 0060's \
              `key_source` and `obscure_key` are the last two); a struct would only rename \
              this list"
)]
pub fn build_embedded(
    program: &Program,
    target: Target,
    locate: &dyn Locate,
    limits: Limits,
    dns_test_hooks: bool,
    assets: &[Asset<'_>],
    key_source: Option<KeySource<'_>>,
    obscure_key: Option<&[u8; 16]>,
) -> Result<Vec<u8>, Diagnostic> {
    compile(
        program,
        target,
        locate,
        lower::Entry::Main,
        limits,
        dns_test_hooks,
        0,
        assets,
        key_source,
        obscure_key,
    )
}

/// [`build_hooked`] for a program whose tasks may run on up to `workers`
/// worker threads (`oskac run --workers=<n>`, ADR 0046): on Linux x86-64,
/// with no limit, a count above 1 builds the program for threads and lets
/// its pool start that many; otherwise this is [`build_hooked`]. See
/// [`worker_threads`].
pub fn build_parallel(
    program: &Program,
    target: Target,
    locate: &dyn Locate,
    limits: Limits,
    dns_test_hooks: bool,
    workers: usize,
) -> Result<Vec<u8>, Diagnostic> {
    compile(
        program,
        target,
        locate,
        lower::Entry::Main,
        limits,
        dns_test_hooks,
        workers,
        &[],
        None,
        None,
    )
}

/// The workers [`build_parallel`] gives a program built for `target`
/// under `limits` when `workers` is the most it may start (0 for none).
pub fn worker_threads(target: Target, limits: Limits, workers: usize) -> usize {
    lower::worker_threads(target, limits, workers)
}

/// Compile `program`, which checked with no diagnostic, to a core
/// WebAssembly module (`oskac build --target wasm32`, ADR 0047): the
/// module's bytes, and the WASI 0.1 functions it imports. `wasm32` is
/// not a [`Target`]: it is an output target, outside `--target all`.
///
/// A program goes through the shared IR, the structured-control-flow pass
/// (`wasm_flow.rs`, #977) and the runtime (`wasm_runtime.rs`, #978, #979):
/// linear memory, `std.rt`'s allocator on `memory.grow`, the call depth in
/// a global, panics and exit codes, and WASI 0.1's calls for the standard
/// streams, the clock, random bytes, arguments, the environment, and files
/// and directories on the host's pre-opened directories (#980). A program
/// the backend cannot compile yet is refused with `E0390`.
pub fn build_wasm32(program: &Program) -> Result<Wasm32, Diagnostic> {
    build_wasm32_limited(program, Limits::NONE)
}

/// [`build_wasm32`] under the run `limits`, as [`build_limited`] builds
/// for the native targets: the same checks in the same `std.rt` code, so
/// a program stops at the same step or allocation as the interpreter
/// (`P0038`, `P0040`). `--max-memory` also caps how far the module's
/// memory may grow.
///
/// A program that needs a capability `wasm32` cannot honour is refused
/// with `E0437` first, on every path, before the backend looks at it.
pub fn build_wasm32_limited(program: &Program, limits: Limits) -> Result<Wasm32, Diagnostic> {
    let built = build_wasm32_allowing_variable_time(program, limits)?;
    match variable_time_refusals(&built.variable_time)
        .into_iter()
        .next()
    {
        Some(refusal) => Err(refusal),
        None => Ok(built),
    }
}

/// [`build_wasm32_limited`] for a build that was given
/// `--allow-variable-time` (ADR 0047): a program that computes on a secret
/// integer builds, with the same bytes as it would without the flag, and
/// [`Wasm32::variable_time`] names the functions for the caller to note.
/// A program that needs a refused capability is still refused, and the
/// backend's own constant-time check (`E0398`) still runs on the IR.
pub fn build_wasm32_allowing_variable_time(
    program: &Program,
    limits: Limits,
) -> Result<Wasm32, Diagnostic> {
    build_wasm32_located(program, limits, &Unplaced)
}

/// [`build_wasm32_allowing_variable_time`] with the panic sites and the
/// call stack placed by `locate`, as [`build_hooked`] places them for the
/// native targets: the module reports a panic as the interpreter does,
/// with file, line, column and the names code there uses.
pub fn build_wasm32_located(
    program: &Program,
    limits: Limits,
    locate: &dyn Locate,
) -> Result<Wasm32, Diagnostic> {
    if let Some(refusal) = oska_check::wasm_refusal::refusals(program)
        .into_iter()
        .next()
    {
        return Err(refusal);
    }
    wasm_program::build(program, limits, locate)
}

/// The refusal of each function in `functions` for `--target wasm32`
/// without `--allow-variable-time` (ADR 0047, `E0438`): the engine, not the
/// module, decides how long an operation on a secret integer takes, so
/// the guarantee of ADR 0012 is not promised.
pub fn variable_time_refusals(functions: &[String]) -> Vec<Diagnostic> {
    functions
        .iter()
        .map(|f| {
            Diagnostic::new(
                codes::WASM_VARIABLE_TIME,
                format!(
                    "`--target wasm32` does not promise constant time: {} computes on a secret integer. \
                     The constant-time guarantee of ADR 0012 is not promised on this target, because \
                     the engine that runs the module compiles it, and its optimizer and its code \
                     generator decide how long an operation takes. Fix: Build for a native platform, \
                     or pass `--allow-variable-time` to build anyway, with the guarantee gone.",
                    who(f)
                ),
                NOWHERE,
            )
        })
        .collect()
}

/// The note that `--allow-variable-time` prints for each function in
/// `functions`, on standard error, in this text on every host.
pub fn variable_time_notes(functions: &[String]) -> Vec<String> {
    functions
        .iter()
        .map(|f| {
            format!(
                "note: {} computes on a secret integer; the constant-time guarantee is not promised for `--target wasm32` (--allow-variable-time)",
                who(f)
            )
        })
        .collect()
}

/// A function as a message names it.
fn who(function: &str) -> String {
    if function == "main" {
        "`main`".to_string()
    } else {
        format!("`{function}`, which `main` reaches,")
    }
}

/// Compile the `test` blocks of `program`, which checked with no
/// diagnostic, to one **test executable** for `target`: the file's
/// bytes. Its `main` is never run.
///
/// The executable runs one test per process: the one whose index in
/// [`Program::tests`] is its only argument. Run any other way it writes a
/// usage error to stderr and exits with 2. A plain test runs on the test
/// host in `std.rt` (an empty in-memory filesystem, a clock fixed at the
/// Unix epoch, `Random` from the interpreter's fixed seed), an
/// `#[integration]` one on the real OS; either way its stdout is
/// recorded for `t.printed()`, never written, and each line it writes to
/// stderr (`dbg`) starts with `[name] `, as the interpreter's test host
/// has it. Which host a test runs on is fixed when the executable is
/// built, and a program's executable ([`build`]) has no test host at all.
///
/// A test's snapshot assertions each write a record of what they were
/// given to stdout as they run, which [`snapshot_records`] reads back.
/// Then a test that passes exits with 0 and writes nothing more to stdout. A test
/// that panics, an assertion included, exits with 101 after writing its
/// panic's report to stdout, unlocated: `error[P....]: message (bytes
/// a..b)` and a newline, the span in the program, which
/// [`test_failure`] reads back. The caller places it in the source, as it
/// places the interpreter's.
pub fn build_tests(program: &Program, target: Target) -> Result<Vec<u8>, Diagnostic> {
    build_tests_hooked(program, target, false)
}

/// [`build_tests`], with the DNS test hooks on or off as for
/// [`build_hooked`].
pub fn build_tests_hooked(
    program: &Program,
    target: Target,
    dns_test_hooks: bool,
) -> Result<Vec<u8>, Diagnostic> {
    compile(
        program,
        target,
        &Unplaced,
        lower::Entry::Tests,
        Limits::NONE,
        dns_test_hooks,
        0,
        &[],
        None,
        None,
    )
}

/// [`build_tests_hooked`], with each coverable unit of the program counted
/// (`oskac test --coverage`, ADR 0030). The executable runs as one built
/// by [`build_tests_hooked`] does; when it ends, by a pass or by a panic,
/// it adds the counts to its stdout, after everything else
/// ([`coverage_counts`]). The counts are in the order of
/// [`coverage_offsets`].
pub fn build_tests_covered(
    program: &Program,
    target: Target,
    dns_test_hooks: bool,
) -> Result<Vec<u8>, Diagnostic> {
    compile(
        program,
        target,
        &Unplaced,
        lower::Entry::CoveredTests,
        Limits::NONE,
        dns_test_hooks,
        0,
        &[],
        None,
        None,
    )
}

/// The byte offsets of the coverable units of `program` (the checker's
/// table of coverable lines, ADR 0030), sorted, each once: what
/// [`build_tests_covered`] counts, one counter for each.
pub fn coverage_offsets(program: &Program) -> Vec<usize> {
    let mut offsets: Vec<usize> = program
        .functions
        .values()
        .flat_map(oska_check::coverage::starts)
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// What starts the counts a covered test executable ends its stdout with.
pub const COVERAGE_MARK: &str = "oska-coverage-counts ";

/// The length of the nonce a covered test executable echoes: the 32
/// bytes of `OSKA_COVERAGE_NONCE`, which `oskac` sets for the process.
pub const COVERAGE_NONCE_LEN: usize = 32;

/// The counts at the end of a covered test executable's `stdout`
/// ([`build_tests_covered`]), and the rest of `stdout`. Its last
/// `COVERAGE_MARK.len() + COVERAGE_NONCE_LEN + 8 * units` bytes are the
/// mark, the `nonce` the process was given and one count for each of
/// [`coverage_offsets`], 8 bytes each, least significant first. `None`
/// unless they are exactly that: a program that prints a trailer of its
/// own does not know the nonce, and a process cut short, or one whose
/// units are not these, has none.
pub fn coverage_counts<'a>(
    stdout: &'a [u8],
    nonce: &str,
    units: usize,
) -> Option<(Vec<u64>, &'a [u8])> {
    if nonce.len() != COVERAGE_NONCE_LEN {
        return None;
    }
    let size = COVERAGE_MARK.len() + COVERAGE_NONCE_LEN + 8 * units;
    let (rest, trailer) = stdout.split_at(stdout.len().checked_sub(size)?);
    let (head, counts) = trailer.split_at(COVERAGE_MARK.len() + COVERAGE_NONCE_LEN);
    let (mark, echoed) = head.split_at(COVERAGE_MARK.len());
    if mark != COVERAGE_MARK.as_bytes() || echoed != nonce.as_bytes() {
        return None;
    }
    let counts = counts
        .as_chunks::<8>()
        .0
        .iter()
        .map(|word| u64::from_le_bytes(*word))
        .collect();
    Some((counts, rest))
}

/// What starts each snapshot record a test executable writes to stdout.
pub const SNAPSHOT_MARK: char = '\x0e';

/// The snapshot records at the start of a test executable's `stdout`
/// ([`build_tests`]), each the span of its assertion, the value's `dbg`
/// text and the call stack there, in the order they were written, and
/// the rest of `stdout`: `None` when a record is cut short or malformed.
///
/// A record is [`SNAPSHOT_MARK`], the span, `start..end`, a space, the
/// text's length in bytes, a newline, the text, and then the call stack
/// as a panic's report ends with it ([`test_failure`]): each frame
/// [`encode_frame`]d, innermost first, `\x1f+n` when frames were left
/// out, and a newline.
pub fn snapshot_records(stdout: &[u8]) -> Option<(Vec<SnapshotRecord>, &[u8])> {
    let mut records = Vec::new();
    let mut rest = stdout;
    while let Some(record) = rest.strip_prefix(&[SNAPSHOT_MARK as u8]) {
        let line_end = record.iter().position(|&b| b == b'\n')?;
        let head = std::str::from_utf8(&record[..line_end]).ok()?;
        let (span, length) = head.split_once(' ')?;
        let (start, end) = span.split_once("..")?;
        let span = Span {
            start: start.parse().ok()?,
            end: end.parse().ok()?,
        };
        let length: usize = length.parse().ok()?;
        let text = record.get(line_end + 1..)?;
        let value = std::str::from_utf8(text.get(..length)?).ok()?;
        let after = &text[length..];
        let stack_end = after.iter().position(|&b| b == b'\n')?;
        let stack = std::str::from_utf8(&after[..stack_end]).ok()?;
        let ("", Some(frames)) = split_frames(stack) else {
            return None;
        };
        records.push(SnapshotRecord {
            span,
            value: value.to_string(),
            frames,
        });
        rest = &after[stack_end + 1..];
    }
    Some((records, rest))
}

/// The panic a test executable's test reported on stdout ([`build_tests`]),
/// or a program built for `oskac run --format=json` on stderr: the
/// diagnostic the interpreter gives for it, not yet placed in the source.
/// `None` for anything else.
///
/// A report is `error[P....]: message (bytes a..b)`, then its call stack:
/// each frame [`encode_frame`]d, innermost first, then, when frames were
/// left out, `\x1f+n`, and a newline.
pub fn test_failure(stdout: &[u8]) -> Option<Diagnostic> {
    let report = std::str::from_utf8(stdout).ok()?.strip_suffix('\n')?;
    let (head, frames) = split_frames(report);
    let rest = head.strip_prefix("error[")?.strip_suffix(')')?;
    let (code, rest) = rest.split_once("]: ")?;
    let (message, span) = rest.rsplit_once(" (bytes ")?;
    let span = parse_span(span)?;
    let code = codes::PANICS.iter().find(|c| **c == code)?;
    let diagnostic = Diagnostic::new(code, message, span);
    Some(match frames {
        Some(frames) => diagnostic.with_frames(frames),
        None => diagnostic,
    })
}

/// A frame of a panic's call stack as a report for `oskac` to read back
/// gives it: `\x1f`, the function [`escape_name`]d, `\x1e`, then
/// `start..end`.
pub fn encode_frame(frame: &Frame) -> String {
    format!(
        "\x1f{}\x1e{}..{}",
        escape_name(&frame.function),
        frame.span.start,
        frame.span.end
    )
}

/// The byte that starts an escape in an encoded frame's function name.
const NAME_ESCAPE: char = '\x1d';

/// `name` with no `\x1f` or `\x1e` left, which end a frame's pieces: a
/// test's name may hold them. Each is written as [`NAME_ESCAPE`] and a
/// digit, as is [`NAME_ESCAPE`] itself, and [`unescape_name`] undoes it.
fn escape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            NAME_ESCAPE => out.push_str("\x1d0"),
            '\x1e' => out.push_str("\x1d1"),
            '\x1f' => out.push_str("\x1d2"),
            c => out.push(c),
        }
    }
    out
}

/// The name [`escape_name`] wrote as `escaped`; `None` for an escape it
/// does not write.
fn unescape_name(escaped: &str) -> Option<String> {
    let mut out = String::with_capacity(escaped.len());
    let mut chars = escaped.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            NAME_ESCAPE => match chars.next()? {
                '0' => NAME_ESCAPE,
                '1' => '\x1e',
                '2' => '\x1f',
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

/// `report` split into the report before its call stack, and its frames,
/// if it has any. The frames are the longest run of `\x1f`-led pieces at
/// its end that read as frames, so a message holding a `\x1f` stays
/// whole.
fn split_frames(report: &str) -> (&str, Option<Frames>) {
    let mut end = report.len();
    let mut frames = Vec::new();
    let mut omitted = 0;
    while let Some(at) = report[..end].rfind('\x1f') {
        let piece = &report[at + 1..end];
        if let Some(count) = piece.strip_prefix('+').filter(|_| frames.is_empty()) {
            if omitted != 0 {
                break;
            }
            let Ok(count) = count.parse() else {
                break;
            };
            omitted = count;
        } else {
            let Some((function, span)) = piece.split_once('\x1e') else {
                break;
            };
            let (Some(function), Some(span)) = (unescape_name(function), parse_span(span)) else {
                break;
            };
            frames.push(Frame::new(function, span));
        }
        end = at;
    }
    if frames.is_empty() {
        return (report, None);
    }
    frames.reverse();
    (&report[..end], Some(Frames { frames, omitted }))
}

/// `start..end`.
fn parse_span(text: &str) -> Option<Span> {
    let (start, end) = text.split_once("..")?;
    Some(Span {
        start: start.parse().ok()?,
        end: end.parse().ok()?,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "every argument names a distinct, independent build input (ADR 0060's \
              `key_source` and `obscure_key` are the last of them); a struct would only \
              rename this list"
)]
fn compile(
    program: &Program,
    target: Target,
    locate: &dyn Locate,
    entry: lower::Entry,
    limits: Limits,
    dns_test_hooks: bool,
    workers: usize,
    assets: &[Asset<'_>],
    key_source: Option<KeySource<'_>>,
    obscure_key: Option<&[u8; 16]>,
) -> Result<Vec<u8>, Diagnostic> {
    if let Some(refusal) = unimplemented_module(program) {
        return Err(refusal);
    }
    let runtime = oska_check::check_toolchain_rt();
    let Some(rt) = runtime.program else {
        return Err(Diagnostic::new(
            codes::UNSUPPORTED,
            "`oskac build` cannot compile anything: the runtime, `std.rt`, does not check",
            NOWHERE,
        ));
    };
    let module = lower::program_workers(
        program,
        &rt,
        locate,
        entry,
        target,
        limits,
        dns_test_hooks,
        workers,
    )?;
    let text = target.emit(&module).map_err(|why| {
        Diagnostic::new(
            codes::UNSUPPORTED,
            format!("`oskac build` cannot compile this program yet: {why}"),
            NOWHERE,
        )
    })?;
    Ok(target.file(
        text.as_ref(),
        &module.rodata,
        module.data_size,
        module.stack,
        assets,
        key_source,
        obscure_key,
    ))
}

/// The refusal for the first import of a `std` module with no runtime.
pub(crate) fn unimplemented_module(program: &Program) -> Option<Diagnostic> {
    let (module, span) = program.imports.iter().find(|(module, _)| {
        oska_check::builtins::std_module_of(module)
            .is_some_and(|m| !MODULES_WITH_A_RUNTIME.contains(&m))
    })?;
    Some(Diagnostic::new(
        codes::UNIMPLEMENTED_MODULE,
        format!(
            "`oskac build` cannot compile a program that uses `{module}` yet: it has no runtime"
        ),
        *span,
    ))
}
