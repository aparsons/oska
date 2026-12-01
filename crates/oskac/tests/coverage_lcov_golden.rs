// SPDX-License-Identifier: Apache-2.0
//! `oskac test --interpret --coverage-lcov=<path>` (spec #780, ticket
//! #784): the LCOV tracefile has the file, function, line and total records
//! of the geninfo man page (lcov v2.0, "TRACEFILE FORMAT"). The golden file
//! is `tests/golden/coverage_lcov/<case>.info`. To regenerate it, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test coverage_lcov_golden` and
//! review the diff. A name with a newline cannot inject a record: the unit
//! test `a_name_with_a_newline_cannot_inject_a_record` in `coverage.rs`.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::portable::{literal_path, output_of, Scratch};

type Outcome = Result<(), String>;

const FILE: &str = "crates/oskac/tests/fixtures/coverage.osk";
const PACKAGE: &str = "crates/oskac/tests/fixtures/packages/multi";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

/// The tracefile `oskac test <target> --interpret --coverage-lcov=<out>`
/// writes, run from the repository root.
fn tracefile(target: &str, name: &str) -> Result<String, String> {
    let dir = Scratch::new("coverage-lcov-golden", name);
    let out = dir.path().join("out.info");
    let mut flag = std::ffi::OsString::from("--coverage-lcov=");
    flag.push(&out);
    output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["test", target, "--interpret"])
            .arg(flag)
            .current_dir(repo_root()),
    );
    std::fs::read_to_string(&out).map_err(|e| e.to_string())
}

fn assert_golden(name: &str, target: &str) -> Outcome {
    let text = tracefile(target, name)?;
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/coverage_lcov")
        .join(format!("{name}.info"));
    common::golden::assert_golden_file(&golden, &text);
    Ok(())
}

#[test]
fn a_file_gives_its_functions_lines_and_totals() -> Outcome {
    assert_golden("file", FILE)
}

#[test]
fn a_package_gives_a_section_for_each_file() -> Outcome {
    assert_golden("package", PACKAGE)
}

#[test]
fn an_unwritable_path_is_a_usage_error() -> Outcome {
    let dir = Scratch::new("coverage-lcov-golden", "unwritable");
    let mut flag = std::ffi::OsString::from("--coverage-lcov=");
    flag.push(dir.path().join("missing").join("out.info"));
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["test", FILE, "--interpret"])
            .arg(flag)
            .current_dir(repo_root()),
    );
    if output.status.code() == Some(2) {
        Ok(())
    } else {
        Err(format!("exit {:?}", output.status.code()))
    }
}
