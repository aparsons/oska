// SPDX-License-Identifier: Apache-2.0
//! The intrinsics' failure paths (#1171): a standard stream that fails
//! comes back to the program as an `IoError` (or, for `dbg`, loses the
//! line), a missing secret quotes its name no further than `--max-output`
//! has left, and an `Args.get` index out of range is `None`.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::io;
use std::path::Path;

use common::PROGRAM_PATH;
use oska_run::{run, run_with_limits, FakeHost, Host, Limits, Output, RootHandle, RunOutcome};

/// A [`FakeHost`] whose standard streams fail as `fail` says; all else is
/// the fake host's.
struct Failing {
    inner: FakeHost,
    stdout: bool,
    stderr: bool,
    stdin: bool,
}

impl Failing {
    fn new(stdout: bool, stderr: bool, stdin: bool) -> Self {
        Failing {
            inner: FakeHost::new(),
            stdout,
            stderr,
            stdin,
        }
    }
}

impl Host for Failing {
    fn write_stdout(&mut self, text: &str) -> io::Result<()> {
        if self.stdout {
            return Err(io::Error::other("stdout is gone"));
        }
        self.inner.write_stdout(text)
    }
    fn write_stderr(&mut self, text: &str) -> io::Result<()> {
        if self.stderr {
            return Err(io::Error::other("stderr is gone"));
        }
        self.inner.write_stderr(text)
    }
    fn read_line(&mut self) -> io::Result<Option<String>> {
        if self.stdin {
            return Err(io::Error::other("stdin is gone"));
        }
        self.inner.read_line()
    }
    fn env_var(&mut self, name: &str) -> Option<String> {
        self.inner.env_var(name)
    }
    fn now_millis(&mut self) -> i128 {
        self.inner.now_millis()
    }
    fn next_random(&mut self) -> u64 {
        self.inner.next_random()
    }
    fn secure_bytes(&mut self, len: usize) -> io::Result<Vec<u8>> {
        self.inner.secure_bytes(len)
    }
    fn open_root(&mut self, path: &Path) -> io::Result<RootHandle> {
        self.inner.open_root(path)
    }
    fn open_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<RootHandle> {
        self.inner.open_beneath(root, names)
    }
    fn open_file_root(&mut self, path: &Path) -> io::Result<RootHandle> {
        self.inner.open_file_root(path)
    }
    fn open_file_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<RootHandle> {
        self.inner.open_file_beneath(root, names)
    }
    fn read_file_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<Vec<u8>> {
        self.inner.read_file_beneath(root, names)
    }
    fn write_file_beneath(
        &mut self,
        root: &RootHandle,
        names: &[String],
        contents: &[u8],
    ) -> io::Result<()> {
        self.inner.write_file_beneath(root, names, contents)
    }
    fn create_dir_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<()> {
        self.inner.create_dir_beneath(root, names)
    }
    fn list_dir_beneath(&mut self, root: &RootHandle, names: &[String]) -> io::Result<Vec<String>> {
        self.inner.list_dir_beneath(root, names)
    }
    fn printed(&self) -> Vec<String> {
        self.inner.printed()
    }
    fn take_output(&mut self) -> Output {
        self.inner.take_output()
    }
}

fn run_on(host: &mut Failing, src: &str) -> RunOutcome {
    run(src, host, &[PROGRAM_PATH.to_string()])
}

#[test]
fn a_failing_stdout_is_an_io_error_the_program_can_handle() {
    let src = "fn main(io: Stdout, err: Stderr) {\n\
               \x20   match io.println(\"hello\") {\n\
               \x20       Ok(_) => { let _ = err.println(\"written\") }\n\
               \x20       Err(e) => { let _ = err.println(\"failed: {e}\") }\n\
               \x20   }\n\
               }\n";
    let outcome = run_on(&mut Failing::new(true, false, false), src);
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stderr, "failed: stdout is gone\n");
}

#[test]
fn a_failing_stderr_is_an_io_error_for_println_but_not_for_dbg() {
    let src = "fn main(io: Stdout, err: Stderr) {\n\
               \x20   let shown = dbg(41) + 1\n\
               \x20   let _ = io.println(\"dbg gave {shown}\")\n\
               \x20   match err.println(\"x\") {\n\
               \x20       Ok(_) => { let _ = io.println(\"written\") }\n\
               \x20       Err(e) => { let _ = io.println(\"failed: {e}\") }\n\
               \x20   }\n\
               }\n";
    let outcome = run_on(&mut Failing::new(false, true, false), src);
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stdout, "dbg gave 42\nfailed: stderr is gone\n");
}

#[test]
fn a_failing_stdin_is_an_io_error_not_the_end_of_input() {
    let src = "fn main(io: Stdout, input: Stdin) {\n\
               \x20   match input.read_line() {\n\
               \x20       Ok(Some(_)) => { let _ = io.println(\"line\") }\n\
               \x20       Ok(None) => { let _ = io.println(\"eof\") }\n\
               \x20       Err(e) => { let _ = io.println(\"failed: {e}\") }\n\
               \x20   }\n\
               }\n";
    let outcome = run_on(&mut Failing::new(false, false, true), src);
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    assert_eq!(outcome.stdout, "failed: stdin is gone\n");
}

/// The message of the panic of `src` run under `--max-output=left`.
fn missing_secret_message(src: &str, left: u64) -> String {
    let limits = Limits {
        max_output: Some(left),
        ..Limits::NONE
    };
    let outcome = run_with_limits(
        src,
        &mut FakeHost::new(),
        &[PROGRAM_PATH.to_string()],
        limits,
    );
    let panic = outcome.panic.expect("a missing secret panics");
    assert_eq!(panic.code, "P0020", "{panic:#?}");
    panic.message
}

#[test]
fn a_missing_secrets_name_is_quoted_no_further_than_max_output_has_left() {
    let src = "fn main(env: Env) {\n    let _ = env.secret(\"ABCDEFGHIJKLMNOPQRST\")\n}\n";
    let cut = missing_secret_message(src, 5);
    assert!(cut.contains("`ABCDE...`"), "{cut}");
    assert!(!cut.contains("ABCDEF"), "{cut}");
    let whole = missing_secret_message(src, 1000);
    assert!(whole.contains("`ABCDEFGHIJKLMNOPQRST`"), "{whole}");
}

#[test]
fn an_args_index_out_of_range_is_none_whichever_way() {
    let src = "fn main(io: Stdout, args: Args) {\n\
               \x20   let _ = io.println(args.get(-1).unwrap_or(\"none\"))\n\
               \x20   let _ = io.println(args.get(1).unwrap_or(\"none\"))\n\
               \x20   let _ = io.println(args.get(9223372036854775807).unwrap_or(\"none\"))\n\
               }\n";
    let outcome = run_on(&mut Failing::new(false, false, false), src);
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    assert_eq!(outcome.stdout, "none\nnone\nnone\n");
}
