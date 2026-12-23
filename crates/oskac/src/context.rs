// SPDX-License-Identifier: Apache-2.0
//! `oskac context`: what is in scope in one function, as JSON or text
//! (spec #1389, ticket #1404). It reads the program and checks it as
//! `oskac check` does, but writes no file (not `oska.lock`), runs nothing
//! and uses no network. It works on a program that has errors.

use crate::cli::Flags;
use crate::package;
use crate::source::read_source;
use oska_check::context::{function_context, position_context, Position};
use oska_check::{CheckOptions, Package};
use std::process::ExitCode;

/// `oskac context [path] --function <name> [--json]`.
pub(crate) fn command(
    path: Option<&str>,
    function: Option<&str>,
    at: Option<&str>,
    flags: Flags,
) -> ExitCode {
    let position = match (function, at) {
        (Some(_), Some(_)) => {
            return usage("give `--function` or `--at`, not both", flags.json);
        }
        (None, None) => {
            return usage(
                "`oskac context` needs `--function <name>` or `--at [file:]<line>:<col>`",
                flags.json,
            );
        }
        (None, Some(at)) => match parse_at(at) {
            Some(position) => Some(position),
            None => {
                return usage(
                    "`--at` takes `[file:]<line>:<column>`, both counted from 1",
                    flags.json,
                );
            }
        },
        (Some(_), None) => None,
    };
    let (package, report) = match checked(path, "context", CheckOptions::default()) {
        Ok(pair) => pair,
        Err(code) => return code,
    };
    let result = match (&position, function) {
        (Some((file, line, column)), _) => position_context(
            &package,
            &report,
            Position {
                file: file.as_deref(),
                line: *line,
                column: *column,
            },
        ),
        (None, Some(function)) => function_context(&package, &report, function),
        (None, None) => return ExitCode::from(2),
    };
    match result {
        Ok(context) => {
            if flags.json {
                out!("{}", context.to_json());
            } else {
                out!("{}", context.to_human());
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if flags.json {
                out!("{}", error.to_json());
            } else {
                eprintln!("error: {}", error.message());
            }
            ExitCode::from(2)
        }
    }
}

/// `[file:]<line>:<column>`: the file, when given, may hold colons itself.
fn parse_at(at: &str) -> Option<(Option<String>, usize, usize)> {
    let (rest, column) = at.rsplit_once(':')?;
    let column: usize = column.parse().ok()?;
    let (file, line) = match rest.rsplit_once(':') {
        Some((file, line)) => (Some(file.to_string()), line),
        None => (None, rest),
    };
    let line: usize = line.parse().ok()?;
    (line > 0 && column > 0).then_some((file, line, column))
}

/// Read the program at `path` and check it with `options`, as
/// `oskac check` does, writing nothing. `Err` holds the exit code after
/// the refusal was printed. `command` names the command in a load error.
pub(crate) fn checked(
    path: Option<&str>,
    command: &str,
    options: CheckOptions,
) -> Result<(Package, oska_check::CheckReport), ExitCode> {
    let pair = match package::target(path) {
        package::Target::File(file) => {
            let Some(src) = read_source(&file) else {
                return Err(ExitCode::FAILURE);
            };
            let package = Package::single_file(&file, &src);
            let report = oska_check::check_package(&package, options);
            (package, report)
        }
        package::Target::Dir(dir) => match package::load(&dir, command) {
            package::Loaded::Package {
                package, refused, ..
            } => {
                let report = package::check(&package, &refused, options);
                (package, report)
            }
            package::Loaded::Refused(diagnostics) => {
                crate::check::print_diagnostics(&diagnostics);
                return Err(ExitCode::FAILURE);
            }
            package::Loaded::Unreadable(message) => {
                eprintln!("error: {message}");
                return Err(ExitCode::FAILURE);
            }
        },
    };
    Ok(pair)
}

pub(crate) fn usage(message: &str, json: bool) -> ExitCode {
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"usage\",\"message\":\"{}\"}}",
            oska_syntax::json_escape(message)
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::from(2)
}
