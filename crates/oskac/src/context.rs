// SPDX-License-Identifier: Apache-2.0
//! `oskac context`: what is in scope in one function, as JSON or text
//! (spec #1389, ticket #1404). It reads the program and checks it as
//! `oskac check` does, but writes no file (not `oska.lock`), runs nothing
//! and uses no network. It works on a program that has errors.

use crate::cli::Flags;
use crate::package;
use crate::source::read_source;
use oska_check::context::function_context;
use oska_check::{CheckOptions, Package};
use std::process::ExitCode;

/// `oskac context [path] --function <name> [--json]`.
pub(crate) fn command(path: Option<&str>, function: Option<&str>, flags: Flags) -> ExitCode {
    let Some(function) = function else {
        return usage("`oskac context` needs `--function <name>`", flags.json);
    };
    let (package, report) = match package::target(path) {
        package::Target::File(file) => {
            let Some(src) = read_source(&file) else {
                return ExitCode::FAILURE;
            };
            let package = Package::single_file(&file, &src);
            let report = oska_check::check_package(&package, CheckOptions::default());
            (package, report)
        }
        package::Target::Dir(dir) => match package::load(&dir, "context") {
            package::Loaded::Package {
                package, refused, ..
            } => {
                let report = package::check(&package, &refused, CheckOptions::default());
                (package, report)
            }
            package::Loaded::Refused(diagnostics) => {
                crate::check::print_diagnostics(&diagnostics);
                return ExitCode::FAILURE;
            }
            package::Loaded::Unreadable(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        },
    };
    match function_context(&package, &report, function) {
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

fn usage(message: &str, json: bool) -> ExitCode {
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
