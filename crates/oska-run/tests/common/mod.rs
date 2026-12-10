// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `oska-run` integration tests.
//!
//! Every test runs a small Oska program through [`oska_run::run`] on a
//! [`FakeHost`] and asserts on what a user sees: what the program printed,
//! its exit code, its panic, or the diagnostics that refused it.
//!
//! Every helper here that runs a program on a [`FakeHost`] is also a
//! **differential test** of the native backend on aarch64 and x86_64
//! Linux: the program is compiled for the host and run natively on the
//! same world, and must do
//! exactly what it did on the interpreter (`native.rs`). The cases that
//! cannot be reproduced on a real OS are in one skip list, `skips.rs`.

#![allow(
    dead_code,
    reason = "only some tests of this binary use each helper, so the rest read as dead code"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

pub mod inert;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod native;
pub mod process;
pub mod site;
pub mod skips;

use oska_check::program::Program;
use oska_run::{
    codes, run, run_with_limits, test, FakeHost, FakeWorld, Limits, RunOutcome, TestOptions,
    TestReport, UNSUPPORTED_EXIT_CODE,
};

/// `source` with every checkpoint-protected store call of the store tests
/// (`store.open(read, dir, key, C, cp, `, `store.open_migrating(read, dir,
/// key, C, cp, ` and `store.read_protected(read, key, C, cp)`) turned into its
/// call for a store with no checkpoint (`store.open_unprotected`,
/// `store.open_unprotected_migrating` and `store.read`).
///
/// A protected store signs a checkpoint on every commit and verifies one on
/// every open, which the interpreter does in some 0.3 s each. A test that is
/// not about the checkpoint runs on a store with no checkpoint instead:
/// `open_unprotected` never creates a store, so such a test starts from a
/// world whose `data/log` is an empty file. Calls with another capability name
/// or `open_with` (a store with subject keys is always protected) are left.
pub fn without_checkpoint(source: &str) -> String {
    let source = drop_checkpoint(
        source,
        "store.open(read, dir, key, ",
        "store.open_unprotected(read, dir, key, ",
    );
    let source = drop_checkpoint(
        &source,
        "store.open_migrating(read, dir, key, ",
        "store.open_unprotected_migrating(read, dir, key, ",
    );
    drop_checkpoint(
        &source,
        "store.read_protected(read, key, ",
        "store.read(read, key, ",
    )
}

/// Replace each `from` with `to` and delete the next `, cp` after it.
fn drop_checkpoint(source: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    for (i, piece) in source.split(from).enumerate() {
        if i == 0 {
            out.push_str(piece);
            continue;
        }
        out.push_str(to);
        match piece.find(", cp") {
            Some(at) if !piece[..at].contains('\n') => {
                out.push_str(&piece[..at]);
                out.push_str(&piece[at + ", cp".len()..]);
            }
            _ => out.push_str(piece),
        }
    }
    out
}

/// `source` for a store with no checkpoint, with the checkpoint capability
/// taken out of the program as well (after [`without_checkpoint`] nothing
/// uses it): `main`'s `let cp = match capability(fs) { ... }`, the `cp`
/// parameter of each helper and the `cp` argument of each helper call.
///
/// Making the capability derives an Ed25519 signing key, which the
/// interpreter does in some 0.6 s on every run of the program. A call that
/// still names `cp` (`open_with` and the like) no longer checks, so a test
/// that needs the capability keeps its program as it is. A helper that names
/// `cp` and that nothing calls is dropped.
pub fn without_signer(source: &str) -> String {
    let mut out = String::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        if line
            .trim_start()
            .starts_with("let cp = match capability(fs) {")
        {
            let indent = line.len() - line.trim_start().len();
            for next in lines.by_ref() {
                if next.len() - next.trim_start().len() == indent && next.trim() == "}" {
                    break;
                }
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    let out = out
        .replace("cp: store.CheckpointCapability, ", "")
        .replace("(cp, ", "(");
    // A helper that still names `cp` and that nothing calls is dropped.
    let chunks: Vec<&str> = out.split("\n\n").collect();
    let kept: Vec<&str> = chunks
        .iter()
        .copied()
        .filter(|chunk| {
            let Some(name) = chunk
                .strip_prefix("fn ")
                .and_then(|rest| rest.split('(').next())
            else {
                return true;
            };
            let uses_cp = chunk.contains(", cp,") || chunk.contains(", cp)");
            !(uses_cp && out.matches(&format!("{name}(")).count() == 1)
        })
        .collect();
    kept.join("\n\n")
}

/// The checked programs this process has run, by source: a test binary runs
/// its tests on threads of their own, and the store tests run the same few
/// large programs in each. A cell is filled by the first test to want its
/// program, and the others wait for it rather than check it again.
type CheckedCell = std::sync::Arc<std::sync::OnceLock<Option<std::sync::Arc<Program>>>>;
static CHECKED: std::sync::Mutex<Option<std::collections::HashMap<String, CheckedCell>>> =
    std::sync::Mutex::new(None);

/// Run `src` on `host` on the interpreter alone, with `args` after the
/// program path. The checked program is kept for the next run of the same
/// source in this process, so a sweep that runs one program on many worlds
/// checks it once. A source that does not check runs through [`run`], for its
/// diagnostics.
pub fn run_interpreted(host: &mut dyn oska_run::Host, src: &str, args: &[&str]) -> RunOutcome {
    run_interpreted_with_limits(host, src, args, Limits::NONE)
}

/// [`run_interpreted`] under the run `limits`, as [`run_with_limits`] runs it:
/// a search for the limit a program fits runs it many times, and checks it
/// once.
pub fn run_interpreted_with_limits(
    host: &mut dyn oska_run::Host,
    src: &str,
    args: &[&str],
    limits: Limits,
) -> RunOutcome {
    let args: Vec<String> = std::iter::once(PROGRAM_PATH)
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect();
    let cell = CHECKED
        .lock()
        .expect("the checked programs")
        .get_or_insert_with(std::collections::HashMap::new)
        .entry(src.to_string())
        .or_default()
        .clone();
    let program = cell
        .get_or_init(|| {
            oska_check::check_module(src)
                .program
                .map(std::sync::Arc::new)
        })
        .clone();
    match program {
        Some(program) => oska_run::run_program_with_limits(&program, host, &args, limits),
        None => run_with_limits(src, host, &args, limits),
    }
}

/// Run `work` on each of `items`, on as many threads as the machine has cores
/// (at most one for each item), and wait for all of them: a crash sweep
/// recovers each distinct state of the files on its own world, so the states
/// are independent. A panic in `work` fails the test.
pub fn for_each_parallel<T: Send>(items: Vec<T>, work: impl Fn(T) + Sync) {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(items.len())
        .max(1);
    let queue = std::sync::Mutex::new(items.into_iter());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let next = queue.lock().expect("the queue").next();
                match next {
                    Some(item) => work(item),
                    None => break,
                }
            });
        }
    });
}

/// The program path every helper passes as `args[0]`.
pub const PROGRAM_PATH: &str = "prog.osk";

/// Run `src` on a fresh [`FakeHost`] under `--max-memory=<limit>`, on the
/// interpreter only: the meter is the interpreter's, so there is no native
/// run to compare with.
pub fn run_under_limit(src: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_with_limits(
        src,
        &mut FakeHost::new(),
        &[PROGRAM_PATH.to_string()],
        limits,
    )
}

/// Run `src` on a fresh [`FakeHost`], with `args` after the program path.
pub fn run_fake(src: &str, args: &[&str]) -> RunOutcome {
    run_on(FakeHost::new(), src, args)
}

/// Run `src` on `host`, with `args` after the program path.
pub fn run_on(mut host: FakeHost, src: &str, args: &[&str]) -> RunOutcome {
    run_differential(&mut host, src, args)
}

/// Run `src` on `host`, with `args` after the program path, and natively
/// on the same world, where native executables run: the interpreter's
/// outcome, once the native run agreed with it.
pub fn run_differential(host: &mut FakeHost, src: &str, args: &[&str]) -> RunOutcome {
    let args: Vec<String> = std::iter::once(PROGRAM_PATH)
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect();
    let before = host.world();
    let outcome = run(src, host, &args);
    compare_run(src, &before, &args, &outcome, &host.world());
    outcome
}

/// Run the checked `program` on `host`, as `oskac run` runs a package,
/// with `args` (the program path first), and natively on the same world:
/// [`run_differential`] for a program with no single source. `shown`
/// names it when the backends differ.
pub fn run_program_differential(
    program: &oska_check::program::Program,
    shown: &str,
    host: &mut FakeHost,
    args: &[String],
) -> RunOutcome {
    let before = host.world();
    let outcome = oska_run::run_program(program, host, args);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    native::compare_program(program, shown, &before, args, &outcome, &host.world());
    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    let _ = (shown, before);
    outcome
}

/// Run the `test` blocks of the checked `program` with `options`, as
/// `oskac test` runs a package's, and natively: [`test_with`] for a
/// program with no single source.
pub fn test_program_differential(
    program: &oska_check::program::Program,
    shown: &str,
    mut host: FakeHost,
    options: TestOptions,
) -> TestReport {
    let before = host.world();
    let report = oska_run::test_program(program, &mut host, options);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    native::compare_program_tests(program, shown, &before, options, &report);
    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    let _ = (shown, before);
    report
}

/// Compare the interpreter's run of `src`, from the world `before` to
/// `after`, with a native run (`native.rs`); nothing where native
/// executables do not run.
pub fn compare_run(
    src: &str,
    before: &FakeWorld,
    args: &[String],
    outcome: &RunOutcome,
    after: &FakeWorld,
) {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    native::compare_run(src, before, args, outcome, after);
    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    let _ = (src, before, args, outcome, after);
}

/// Whether `code` is one the runtime refuses a checked program with,
/// rather than one of the checker's.
fn is_runtime_refusal(code: &str) -> bool {
    codes::ALL.contains(&code) && code.starts_with('E')
}

/// Assert that `src` runs to completion with exit code 0, and that it
/// printed exactly `expected_stdout`.
pub fn assert_runs(src: &str, args: &[&str], expected_stdout: &str) {
    let outcome = run_fake(src, args);
    assert!(
        outcome.diagnostics.is_empty() && outcome.panic.is_none() && outcome.exit_code == 0,
        "{src:?} should run cleanly: {outcome:#?}"
    );
    assert_text_eq(
        &outcome.stdout,
        expected_stdout,
        &format!("stdout of {src:?}"),
    );
}

/// Where `actual` first differs from `expected`, if it does: the 1-based
/// number of the first line that differs and that line on each side (`None`
/// past the end of a side), then the length of each side in bytes.
pub fn first_difference(actual: &str, expected: &str) -> Option<String> {
    if actual == expected {
        return None;
    }
    let mut left = actual.split('\n');
    let mut right = expected.split('\n');
    let mut line = 1;
    loop {
        let (a, b) = (left.next(), right.next());
        if a != b {
            return Some(format!(
                "first difference at line {line}:\n  left:  {a:?}\n  right: {b:?}\n  lengths: left {} bytes, right {} bytes",
                actual.len(),
                expected.len()
            ));
        }
        line += 1;
    }
}

/// Assert that two texts are equal. A failure names the first differing line
/// and both lengths, not both whole texts, so a long output reads at once.
pub fn assert_text_eq(actual: &str, expected: &str, what: &str) {
    if let Some(difference) = first_difference(actual, expected) {
        panic!("{what} differs: {difference}");
    }
}

/// Assert that `src` is refused before it starts, with a diagnostic
/// `code`, and that it printed nothing. A checker code exits with 1; a
/// runtime refusal (`E0370`, `E0380`, ...) of a program that checks
/// exits with 2.
pub fn assert_refused(src: &str, code: &str) {
    let outcome = run_fake(src, &[]);
    assert!(
        outcome.diagnostics.iter().any(|d| d.code == code),
        "{src:?} should be refused with {code}: {outcome:#?}"
    );
    let exit_code = if is_runtime_refusal(code) {
        UNSUPPORTED_EXIT_CODE
    } else {
        1
    };
    assert_eq!(
        outcome.exit_code, exit_code,
        "the exit code refusing {code}"
    );
    assert_eq!(outcome.stdout, "", "a refused program prints nothing");
    assert!(outcome.panic.is_none(), "a refused program never panics");
}

/// Assert that `src` stops with a panic `code` whose span covers exactly
/// `spanned_text`, and that it exits with code 101.
pub fn assert_panics(src: &str, code: &str, spanned_text: &str) {
    let outcome = run_fake(src, &[]);
    let Some(panic) = &outcome.panic else {
        panic!("{src:?} should panic with {code}: {outcome:#?}");
    };
    assert_eq!(panic.code, code, "the panic code of {src:?}: {panic:#?}");
    assert_eq!(
        &src[panic.span.start..panic.span.end],
        spanned_text,
        "the text the panic {code} spans"
    );
    assert_eq!(outcome.exit_code, 101, "a panic exits with code 101");
}

/// Assert that `src` runs to the end with exit code `code`, without a
/// panic, and that it wrote exactly `expected_stderr` to stderr.
pub fn assert_exits(src: &str, code: i32, expected_stderr: &str) {
    let outcome = run_fake(src, &[]);
    assert!(
        outcome.diagnostics.is_empty() && outcome.panic.is_none(),
        "{src:?} should run without a panic: {outcome:#?}"
    );
    assert_eq!(outcome.exit_code, code, "the exit code of {src:?}");
    assert_eq!(outcome.stderr, expected_stderr, "stderr of {src:?}");
}

/// Run the `test` blocks of `src`, the plain ones on fresh [`FakeHost`]s.
pub fn test_fake(src: &str) -> TestReport {
    test_with(FakeHost::new(), src, TestOptions::default())
}

/// Run the `test` blocks of `src` with `options`; `host` backs the
/// `#[integration]` tests when they run. Natively too, where native
/// executables run, the integration tests on the same world.
pub fn test_with(mut host: FakeHost, src: &str, options: TestOptions) -> TestReport {
    let before = host.world();
    let report = test(src, &mut host, options);
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    native::compare_tests(src, &before, options, &report);
    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    let _ = before;
    report
}

// ---- Filesystem capability programs --------------------------------------------------

/// Oska helpers a filesystem test program may call, to print what an
/// operation returned: its text (or `done`, or the names joined with
/// `,`), or `REFUSED: ` and its error's message.
pub const SHOWN: &str = r#"
fn shown(result: Result<Untrusted<String>, IoError>) -> Untrusted<String> {
    match result {
        Ok(text) => text
        Err(e) => refused(e)
    }
}

fn done(result: Result<(), IoError>) -> Untrusted<String> {
    match result {
        Ok(_) => "done"
        Err(e) => refused(e)
    }
}

fn listed(result: Result<List<Untrusted<String>>, IoError>) -> Untrusted<String> {
    match result {
        Ok(names) => ",".join(names)
        Err(e) => refused(e)
    }
}

fn refused(e: IoError) -> Untrusted<String> {
    let message = e.message
    "REFUSED: {message}"
}
"#;

/// The source of a program whose `main` runs `body`, each line one
/// `io.println`, followed by [`SHOWN`]. `main` is given `io: Stdout`,
/// `fs: Fs`, `read: FsRead`, `write: FsWrite`, and `args: Args`.
pub fn fs_program(body: &str) -> String {
    format!(
        "fn main(io: Stdout, fs: Fs, read: FsRead, write: FsWrite, args: Args) \
         -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n{SHOWN}"
    )
}

/// What the [`fs_program`] running `body` prints on `host`, with `args`
/// after the program path. The host is left as the program left it.
pub fn printed_with(host: &mut FakeHost, args: &[&str], body: &str) -> String {
    let src = fs_program(body);
    let outcome = run_differential(host, &src, args);
    assert!(
        outcome.diagnostics.is_empty() && outcome.panic.is_none() && outcome.exit_code == 0,
        "{src} should run: {outcome:#?}"
    );
    outcome.stdout
}

/// What the [`fs_program`] running `body` prints on `host`, with no
/// arguments.
pub fn printed(mut host: FakeHost, body: &str) -> String {
    printed_with(&mut host, &[], body)
}

// ---- Real directories ------------------------------------------------------------------

/// `path` as the inside of an Oska string literal holds it: with each `\`
/// of a Windows path escaped.
pub fn literal(path: impl AsRef<std::ffi::OsStr>) -> String {
    std::path::Path::new(path.as_ref())
        .display()
        .to_string()
        .replace('\\', "\\\\")
}

/// A symlink at `at` to `target`. On Windows, a directory symlink when
/// `target` is a directory, and a file symlink to anything else, a
/// missing target included.
pub fn symlink(target: &std::path::Path, at: &std::path::Path) {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, at);
    #[cfg(windows)]
    let made = match target.is_dir() {
        true => std::os::windows::fs::symlink_dir(target, at),
        false => std::os::windows::fs::symlink_file(target, at),
    };
    made.expect("create a symlink");
}

/// A unique temporary directory, canonical, removed with everything in it
/// when dropped, even on a panic. The path is the field `0`.
pub struct Scratch(pub std::path::PathBuf);

impl Scratch {
    pub fn new(test: &str) -> Scratch {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "oska-scratch-{test}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create the scratch directory");
        Scratch(std::fs::canonicalize(&dir).expect("canonicalize the scratch directory"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh directory under the system temp dir, holding `root/` and
/// `report/`, removed on drop. [`TempTree::saw`] runs a program on
/// [`oska_run::RealHost`] with capabilities on `root`, and reads what it
/// saw back from `report`, since a real host prints to the terminal.
pub struct TempTree {
    base: std::path::PathBuf,
}

impl TempTree {
    pub fn new(test: &str) -> TempTree {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = format!(
            "oska-{test}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let base = std::env::temp_dir().join(unique);
        for dir in ["root", "report"] {
            std::fs::create_dir_all(base.join(dir)).expect("create a directory");
        }
        let base = std::fs::canonicalize(&base).expect("canonicalize the tree");
        TempTree { base }
    }

    /// The absolute path of `at` beneath the tree.
    pub fn path(&self, at: &str) -> std::path::PathBuf {
        self.base.join(at)
    }

    /// Write `text` to the file `at`, creating its directory.
    pub fn write(&self, at: &str, text: &str) {
        let path = self.path(at);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create a directory");
        }
        std::fs::write(path, text).expect("write a file");
    }

    /// The text of the file at `at`.
    pub fn file(&self, at: &str) -> String {
        std::fs::read_to_string(self.path(at)).expect("read a file")
    }

    /// What `body` saw on a real host, each `say(...)` one line. `main` is
    /// given `read: DirRead` and `write: DirWrite` on `root`, and `fs: Fs`
    /// for more, with `{root}` in `body` the root's absolute path. The
    /// helpers in [`SHOWN`] are in scope.
    pub fn saw(&self, body: &str) -> String {
        self.saw_with(body, "")
    }

    /// [`TempTree::saw`] with `helpers`, more Oska functions, in scope.
    pub fn saw_with(&self, body: &str, helpers: &str) -> String {
        let literal = |at: &str| literal(self.path(at));
        let root = literal("root");
        let src = format!(
            "fn main(fs: Fs) -> Result<(), IoError> {{\n\
             \x20   let read = fs.read_only().restrict_to(\"{root}\")\n\
             \x20   let write = fs.write_only().restrict_to(\"{root}\")\n\
             \x20   var seen: Untrusted<String> = \"\"\n\
             {body}\n\
             \x20   fs.write_only().restrict_to(\"{report}\").write(Path.new(\"seen.txt\"), seen)\n\
             }}\n\
             \n\
             fn said(seen: Untrusted<String>, line: Untrusted<String>) -> Untrusted<String> {{\n\
             \x20   \"{{seen}}\\n{{line}}\"\n\
             }}\n{SHOWN}{helpers}",
            report = literal("report"),
            body = body
                .replace("say(", "seen = said(seen, ")
                .replace("{root}", &root),
        );
        let args = [PROGRAM_PATH.to_string()];
        let outcome = run(&src, &mut oska_run::RealHost::new(), &args);
        assert!(
            outcome.diagnostics.is_empty() && outcome.panic.is_none() && outcome.exit_code == 0,
            "{src} should run: {outcome:#?}"
        );
        self.file("report/seen.txt")
            .trim_start_matches('\n')
            .to_string()
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}
