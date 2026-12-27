// SPDX-License-Identifier: Apache-2.0
//! `oskac parse`: print a file's syntax tree.

use crate::cli::Flags;
use crate::source::read_source;
use std::process::ExitCode;

/// `oskac parse`: print the module's syntax tree, as JSON with
/// `--format=json`. A parse error is printed as diagnostic JSON on stdout
/// (`--format=json`) or as text on stderr, with a non-zero exit code.
///
/// With `--recover` a file with syntax errors is printed too, with an
/// `error` node in the place of each broken item (ADR 0066); each syntax
/// error is a line on stderr, and the exit code is zero.
pub(crate) fn command(path: &str, Flags { json, recover, .. }: Flags) -> ExitCode {
    let Some(src) = read_source(path) else {
        return ExitCode::FAILURE;
    };
    if recover {
        let result = oska_syntax::parse_module_result(&src);
        for err in &result.errors {
            eprintln!("{path}: {err}");
        }
        return print_tree(&result.module, path, json);
    }
    match oska_syntax::parse_module(&src) {
        Ok(module) => print_tree(&module, path, json),
        Err(err) if json => {
            outln!("{}", err.locate(path, &src).to_json());
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("{path}: {err}");
            ExitCode::FAILURE
        }
    }
}

/// Print `module` as JSON or as a tree, and succeed.
fn print_tree(module: &oska_syntax::ast::Module, path: &str, json: bool) -> ExitCode {
    if json {
        out!("{}", oska_syntax::module_to_json(module, path));
    } else {
        out!("{}", oska_syntax::module_to_tree(module));
    }
    ExitCode::SUCCESS
}
