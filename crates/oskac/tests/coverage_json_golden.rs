// SPDX-License-Identifier: Apache-2.0
//! `oskac test --interpret --coverage --format=json` (spec #780, ticket
//! #783): the JSON report carries the coverage of the text summary. A
//! `--filter` run counts only the tests that ran and says how many it left
//! out, `#[integration]` tests count only with `--integration`, and a
//! program the checker refuses gives its error and no coverage.
//!
//! Each case runs the real binary from the repository root and compares
//! the exit code, stdout and stderr with `tests/golden/coverage_json/<case>.txt`.
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test coverage_json_golden` and
//! review the diff.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::portable::{literal_path, output_of, Scratch};

type Outcome = Result<(), String>;

/// A covered function, an uncovered one, and a test that panics halfway
/// through a function.
const FILE: &str = "crates/oskac/tests/fixtures/coverage.osk";
/// Two plain tests and one `#[integration]` test, each calling its own
/// function.
const MODES: &str = "crates/oskac/tests/fixtures/coverage_modes.osk";
/// A package whose tests are in three modules.
const PACKAGE: &str = "crates/oskac/tests/fixtures/packages/multi";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

/// What `oskac <args>`, run from the repository root, printed and ended
/// with, as a transcript headed by the command line.
fn transcript(args: &[&str]) -> String {
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .current_dir(repo_root()),
    );
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        common::golden::mask_durations(&String::from_utf8_lossy(&output.stdout)),
        String::from_utf8_lossy(&output.stderr),
    )
}

fn assert_golden(name: &str, args: &[&str]) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/coverage_json")
        .join(format!("{name}.txt"));
    common::golden::assert_golden_file(&golden, &transcript(args));
}

#[test]
fn the_json_report_carries_the_coverage() {
    assert_golden(
        "file",
        &["test", FILE, "--interpret", "--coverage", "--format=json"],
    );
}

#[test]
fn a_package_names_the_file_of_each_function() {
    assert_golden(
        "package",
        &[
            "test",
            PACKAGE,
            "--interpret",
            "--coverage",
            "--format=json",
        ],
    );
}

#[test]
fn a_filter_counts_only_the_tests_that_ran_and_says_how_many_it_left_out() {
    assert_golden(
        "filter",
        &[
            "test",
            MODES,
            "--interpret",
            "--coverage",
            "--format=json",
            "--filter",
            "plain",
        ],
    );
}

#[test]
fn an_integration_test_counts_only_with_the_flag() {
    assert_golden(
        "no_integration",
        &["test", MODES, "--interpret", "--coverage", "--format=json"],
    );
    assert_golden(
        "integration",
        &[
            "test",
            MODES,
            "--interpret",
            "--coverage",
            "--format=json",
            "--integration",
        ],
    );
}

#[test]
fn without_the_flag_the_json_report_has_no_coverage() -> Outcome {
    let text = transcript(&["test", FILE, "--interpret", "--format=json"]);
    if text.contains("\"coverage\":") {
        Err(text)
    } else {
        Ok(())
    }
}

/// A program the checker refuses, in a scratch directory.
fn refused_program(name: &str) -> Result<Scratch, String> {
    let dir = Scratch::new("coverage-json-golden", name);
    let src = "fn f() -> Int {\n    \"x\"\n}\n\ntest \"t\" {\n    t.assert_eq(f(), 1)\n}\n";
    std::fs::write(dir.path().join("bad.osk"), src).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[test]
fn a_program_the_checker_refuses_gives_its_error_and_no_coverage() -> Outcome {
    let dir = refused_program("file")?;
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["test", "--interpret", "--coverage", "--format=json"])
            .arg(dir.path().join("bad.osk")),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    if output.status.code() == Some(1) && text.contains("E0220") && !text.contains("\"coverage\"") {
        Ok(())
    } else {
        Err(format!("exit {:?}: {text}", output.status.code()))
    }
}
