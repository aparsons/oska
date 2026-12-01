// SPDX-License-Identifier: Apache-2.0
//! `oskac test --interpret --coverage` (spec #780, ticket #782): the text
//! report ends with each function's share of lines run and the lines that
//! never ran. A function no test calls shows 0 lines run, a test that
//! panics keeps the lines it ran before it stopped, and without the flag
//! the output is what it was.
//!
//! Each case runs the real binary from the repository root and compares
//! the exit code, stdout and stderr with `tests/golden/coverage/<case>.txt`.
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test coverage_golden` and review
//! the diff.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::portable::{literal_path, output_of, Scratch};

type Outcome = Result<(), String>;

/// A covered function, an uncovered one, and a test that panics halfway
/// through a function.
const FILE: &str = "crates/oskac/tests/fixtures/coverage.osk";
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
        .join("tests/golden/coverage")
        .join(format!("{name}.txt"));
    common::golden::assert_golden_file(&golden, &transcript(args));
}

#[test]
fn the_report_ends_with_the_share_of_lines_run_and_the_lines_that_never_ran() {
    assert_golden("file", &["test", FILE, "--interpret", "--coverage"]);
}

#[test]
fn a_package_names_the_file_of_each_function() {
    assert_golden("package", &["test", PACKAGE, "--interpret", "--coverage"]);
}

#[test]
fn without_the_flag_the_output_is_unchanged() {
    assert_golden("plain", &["test", FILE, "--interpret"]);
}

#[test]
fn the_summary_is_the_plain_report_with_lines_added_at_its_end() -> Outcome {
    let stdout_of = |text: &str| -> Result<String, String> {
        let (_, rest) = text
            .split_once("--- stdout\n")
            .ok_or("a transcript has a stdout part")?;
        let (stdout, _) = rest
            .split_once("--- stderr")
            .ok_or("a transcript has a stderr part")?;
        Ok(stdout.to_string())
    };
    let plain = stdout_of(&transcript(&["test", FILE, "--interpret"]))?;
    let covered = stdout_of(&transcript(&["test", FILE, "--interpret", "--coverage"]))?;
    if covered.starts_with(&plain) {
        Ok(())
    } else {
        Err(format!("{covered}\nshould start with\n{plain}"))
    }
}

/// x86_64 Linux counts lines natively (`coverage_native.rs`, #785); the
/// other hosts refuse the flag alone until their tickets land (#786 to
/// #788).
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn the_native_backend_does_not_count_lines_yet_so_the_flag_alone_is_refused() {
    assert_golden("native_refused", &["test", FILE, "--coverage"]);
}

#[test]
fn the_json_report_has_no_coverage_yet_so_the_combination_is_refused() {
    assert_golden(
        "json_refused",
        &["test", FILE, "--interpret", "--coverage", "--format=json"],
    );
    assert_golden(
        "package_json_refused",
        &[
            "test",
            PACKAGE,
            "--interpret",
            "--coverage",
            "--format=json",
        ],
    );
}

/// A program the checker refuses, in a scratch directory.
fn refused_program(name: &str) -> Result<Scratch, String> {
    let dir = Scratch::new("coverage-golden", name);
    let src = "fn f() -> Int {\n    \"x\"\n}\n\ntest \"t\" {\n    t.assert_eq(f(), 1)\n}\n";
    std::fs::write(dir.path().join("bad.osk"), src).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[test]
fn a_program_the_checker_refuses_is_an_error_and_has_no_coverage() -> Outcome {
    let dir = refused_program("file")?;
    let file = dir.path().join("bad.osk");
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["test", "--interpret", "--coverage"])
            .arg(&file),
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.code() == Some(1) && text.contains("E0220") && !text.contains("coverage:") {
        Ok(())
    } else {
        Err(format!("exit {:?}: {text}", output.status.code()))
    }
}

#[test]
fn a_package_the_checker_refuses_is_an_error_and_has_no_coverage() -> Outcome {
    let dir = refused_program("package")?;
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    std::fs::copy(dir.path().join("bad.osk"), src.join("main.osk")).map_err(|e| e.to_string())?;
    std::fs::write(
        dir.path().join("oska.toml"),
        "[package]\nname = \"bad\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|e| e.to_string())?;
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["test", "--interpret", "--coverage"])
            .arg(dir.path()),
    );
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.code() == Some(1) && text.contains("E0220") && !text.contains("coverage:") {
        Ok(())
    } else {
        Err(format!("exit {:?}: {text}", output.status.code()))
    }
}
