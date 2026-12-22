// SPDX-License-Identifier: Apache-2.0
//! `oskac effects`: the authority of the program, or of one function
//! (spec #1389, ticket #1409). It prints what `oska_check` builds for the
//! authority section of `oskac check --format=json`, so the two are the
//! same bytes. It writes no file (not `oska.lock`), runs nothing and uses
//! no network, and it works on a program that has errors.

use crate::cli::Flags;
use crate::package;
use crate::source::read_source;
use oska_check::{CheckOptions, CheckReport, Package};
use std::process::ExitCode;

/// Read `path` (a file, or a package directory, or `.` for none) and check
/// it as `oskac check` does, writing nothing. The exit code is what to
/// return when the program cannot be read at all.
pub(crate) fn checked(
    path: Option<&str>,
    command: &str,
    options: CheckOptions,
) -> Result<(Package, CheckReport), ExitCode> {
    match package::target(path) {
        package::Target::File(file) => {
            let src = read_source(&file).ok_or(ExitCode::FAILURE)?;
            let package = Package::single_file(&file, &src);
            let report = oska_check::check_package(&package, options);
            Ok((package, report))
        }
        package::Target::Dir(dir) => match package::load(&dir, command) {
            package::Loaded::Package {
                package, refused, ..
            } => {
                let report = package::check(&package, &refused, options);
                Ok((package, report))
            }
            package::Loaded::Refused(diagnostics) => {
                crate::check::print_diagnostics(&diagnostics);
                Err(ExitCode::FAILURE)
            }
            package::Loaded::Unreadable(message) => {
                eprintln!("error: {message}");
                Err(ExitCode::FAILURE)
            }
        },
    }
}

/// `oskac effects [path] [--function <name>] [--json]`.
pub(crate) fn command(path: Option<&str>, function: Option<&str>, flags: Flags) -> ExitCode {
    let (_, report) = match checked(path, "effects", CheckOptions::default()) {
        Ok(checked) => checked,
        Err(code) => return code,
    };
    match report.effects_json(function) {
        Ok(json) => {
            out!("{json}");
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
