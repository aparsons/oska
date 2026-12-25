// SPDX-License-Identifier: Apache-2.0
//! `oskac check` on a file with a syntax error (spec #1222, ticket #1232,
//! ADR 0066): the type errors of the intact statements are listed with the
//! syntax errors, and nothing is listed inside a broken statement.
//!
//! To regenerate the golden file after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test recovery_statements_check` and
//! review the diff.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::portable::{literal_path, output_of};

const FILE: &str = "crates/oskac/tests/fixtures/recovery_statements/main.osk";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

#[test]
fn check_lists_the_type_errors_of_the_intact_statements_and_none_inside_a_broken_one() {
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["check", FILE])
            .current_dir(repo_root()),
    );
    let actual = format!(
        "$ oskac check {FILE}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    common::golden::assert_golden_file(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/recovery_statements_check.txt"),
        &actual,
    );
}
