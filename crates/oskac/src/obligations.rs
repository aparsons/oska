// SPDX-License-Identifier: Apache-2.0
//! `oskac obligations`: what is still open before `oskac check --release`
//! passes, as JSON or text (spec #1389, ticket #1406). It checks the
//! program as `--release` does, writes no file, runs nothing and uses no
//! network. The exit code is 0 whether or not obligations are open: the
//! list is the answer; `oskac check --release` is the gate.

use crate::cli::Flags;
use oska_check::obligations::{obligations, requirements, to_human, to_json};
use oska_check::CheckOptions;
use std::process::ExitCode;

/// `oskac obligations [path] [--json]`.
pub(crate) fn command(path: Option<&str>, flags: Flags) -> ExitCode {
    let options = CheckOptions {
        release: true,
        ..CheckOptions::default()
    };
    let (package, report) = match crate::context::checked(path, "obligations", options) {
        Ok(pair) => pair,
        Err(code) => return code,
    };
    let list = obligations(&package, &report);
    let requires = requirements(&package, &report);
    if flags.json {
        out!("{}", to_json(&list, &requires));
    } else {
        out!("{}", to_human(&list, &requires));
    }
    ExitCode::SUCCESS
}
