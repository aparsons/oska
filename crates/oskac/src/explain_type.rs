// SPDX-License-Identifier: Apache-2.0
//! `oskac explain-type <Type> [path] [--json]`: what a type is, as JSON or
//! text (spec #1389, ticket #1408). Separate from `oskac explain <code>`.
//! It checks the program as `oskac check` does, but writes no file (not
//! `oska.lock`), runs nothing and uses no network. It works on prelude and
//! `std` types with no program at all, and on a program that has errors.

use crate::package;
use crate::source::read_source;
use oska_check::explain_type::{explain_toolchain_type, explain_type};
use oska_check::{CheckOptions, Package};
use std::process::ExitCode;

/// `oskac explain-type <Type> [path] [--json]`.
pub(crate) fn command(name: &str, path: Option<&str>, json: bool) -> ExitCode {
    let result = match package::target(path) {
        package::Target::File(file) => {
            let Some(src) = read_source(&file) else {
                return ExitCode::FAILURE;
            };
            let package = Package::single_file(&file, &src);
            let report = oska_check::check_package(&package, CheckOptions::default());
            explain_type(&package, &report, name)
        }
        package::Target::Dir(dir) => match package::load(&dir, "explain-type") {
            package::Loaded::Package {
                package, refused, ..
            } => {
                let report = package::check(&package, &refused, CheckOptions::default());
                explain_type(&package, &report, name)
            }
            // No program here, or none that can be read: the toolchain's
            // types are still there to explain, unless the author named
            // the path.
            package::Loaded::Refused(_) | package::Loaded::Unreadable(_) if path.is_none() => {
                explain_toolchain_type(name)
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
    match result {
        Ok(info) => {
            if json {
                out!("{}", info.to_json());
            } else {
                out!("{}", info.to_human());
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json {
                out!("{}", error.to_json());
            } else {
                eprintln!("error: {}", error.message());
            }
            ExitCode::from(2)
        }
    }
}
