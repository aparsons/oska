// SPDX-License-Identifier: Apache-2.0
//! `oskac`: the Oska compiler command-line interface.

use std::process::ExitCode;

/// `print!` to stdout through [`write_stdout`].
macro_rules! out {
    ($($arg:tt)*) => {
        $crate::write_stdout(&format!($($arg)*))
    };
}

/// `println!` to stdout through [`write_stdout`].
macro_rules! outln {
    ($($arg:tt)*) => {
        $crate::write_stdout(&format!("{}\n", format_args!($($arg)*)))
    };
}

/// Whether this `oskac` is a debug build, the only kind whose programs
/// honor the DNS test variables `OSKA_DNS_HOSTS`, `OSKA_DNS_RESOLV_CONF` and
/// `OSKA_DNS_PORT` (ADR 0026). The interpreter's host is told it, and the
/// native compiler bakes it into each executable; `oskac release` always
/// builds without it.
pub(crate) const DNS_TEST_HOOKS: bool = cfg!(debug_assertions);

mod audit;
mod authority;
mod base;
mod build;
mod cache;
mod check;
mod cli;
mod context;
mod coverage;
mod crash;
mod crypto;
mod dependencies;
mod dispatch;
mod doc;
mod effects;
mod embed;
mod explain;
mod explain_type;
mod fence;
mod fix;
mod flag_rules;
mod fmt;
mod guard;
mod heap;
mod hook;
mod json;
mod lex;
mod limits;
mod lock;
mod lsp;
mod native;
mod native_test;
mod new;
mod obligations;
mod package;
mod package_cache;
mod parse;
mod places;
mod policy;
mod policy_date;
mod policy_scope;
mod profile;
mod profile_compare;
mod release;
mod run;
mod self_check;
mod self_cmd;
mod self_update;
mod semver;
mod sha256;
mod source;
mod stdin;
mod target;
mod test;
mod update_checker;
mod verdict;
mod verify;
mod workspace;

fn main() -> ExitCode {
    crash::install();
    dispatch::dispatch(cli::CommandLine::parse(std::env::args().skip(1).collect()))
}

/// Write `text` to stdout. A reader that has gone, as in `oskac check
/// --format=json | head -1`, ends `oskac` quietly with 0, as it ends a
/// program `oskac run` runs; any other failure panics, as `print!` does.
pub(crate) fn write_stdout(text: &str) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => std::process::exit(0),
        #[expect(
            clippy::panic,
            reason = "a stdout that cannot be written, as when it is full, is meant to reach the crash handler (`crash.rs`), which reports it and exits 101; `tests/crash_handler.rs` pins that"
        )]
        Err(err) => panic!("failed printing to stdout: {err}"),
    }
}
