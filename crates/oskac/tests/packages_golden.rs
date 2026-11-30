// SPDX-License-Identifier: Apache-2.0
//! Seam 2 for packages (spec #115, ticket #117): `oskac check`, `run` and
//! `test` over fixture packages on disk, with golden output.
//!
//! Each case runs the real binary from the repository root (or from the
//! directory it names) and compares the exit code, stdout and stderr with
//! `tests/golden/packages/<case>.txt`. To regenerate the golden files
//! after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test packages_golden` and review
//! the diff.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURES: &str = "crates/oskac/tests/fixtures/packages";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One case: the golden file's name, the directory to run in (relative
/// to the repository root, "" for the root), and the arguments.
struct Case {
    name: String,
    dir: String,
    args: Vec<String>,
}

fn case(name: &str, args: &[&str]) -> Case {
    Case {
        name: name.to_string(),
        dir: String::new(),
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

fn fixture(name: &str) -> String {
    format!("{FIXTURES}/{name}")
}

fn output_of(case: &Case) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(&case.args)
        .current_dir(repo_root().join(&case.dir))
        .output()
        .expect("oskac should run");
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        case.args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        common::golden::mask_durations(&String::from_utf8_lossy(&output.stdout)),
        String::from_utf8_lossy(&output.stderr),
    )
}

fn assert_golden(case: &Case) {
    let actual = output_of(case);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/packages")
        .join(format!("{}.txt", case.name));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden.parent().expect("a parent")).expect("a golden directory");
        std::fs::write(&golden, &actual).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden)
        .unwrap_or_else(|e| panic!("{} should exist: {e}\n{actual}", golden.display()));
    assert!(
        actual == expected,
        "{} differs; rerun with UPDATE_GOLDEN=1 if the change is intended\n--- actual\n{actual}\n--- expected\n{expected}",
        golden.display()
    );
}

#[test]
fn a_valid_package_checks_runs_and_tests() {
    let valid = fixture("valid");
    for command in ["check", "run", "test"] {
        assert_golden(&case(&format!("valid_{command}"), &[command, &valid]));
    }
    assert_golden(&case(
        "valid_check_json",
        &["check", &valid, "--format=json"],
    ));
}

/// The authority report names each function with its module path, so
/// `main.write` and `util.log.write` are told apart, and marks `pub`
/// functions (#119).
#[test]
fn the_authority_report_names_functions_by_module_and_marks_pub() {
    let modules = fixture("modules");
    assert_golden(&case("modules_check", &["check", &modules]));
    assert_golden(&case(
        "modules_check_json",
        &["check", &modules, "--format=json"],
    ));
    assert_golden(&case("modules_run", &["run", &modules]));
}

#[test]
fn no_path_means_the_package_in_the_current_directory() {
    for command in ["check", "run", "test"] {
        let mut c = case(&format!("valid_no_path_{command}"), &[command]);
        c.dir = fixture("valid");
        assert_golden(&c);
    }
    let mut dot = case("valid_dot", &["check", "."]);
    dot.dir = fixture("valid");
    assert_golden(&dot);
}

#[test]
fn a_file_inside_a_package_is_checked_alone_with_a_hint() {
    let file = format!("{}/src/main.osk", fixture("valid"));
    for command in ["check", "run", "test"] {
        assert_golden(&case(&format!("valid_file_{command}"), &[command, &file]));
    }
}

#[test]
fn a_library_is_checked_and_tested_but_not_run() {
    let library = fixture("library");
    for command in ["check", "run", "test"] {
        assert_golden(&case(&format!("library_{command}"), &[command, &library]));
    }
}

#[test]
fn every_manifest_error_names_the_manifest_its_line_and_its_column() {
    for name in [
        "unknown_key",
        "unknown_key_no_fix",
        "unknown_table",
        "dependencies",
        "dotted_key",
        "date",
        "multiline_string",
        "inline_table",
        "missing_name",
        "bad_name",
        "bad_version",
        "syntax",
    ] {
        let dir = fixture(&format!("manifest_{name}"));
        assert_golden(&case(&format!("manifest_{name}"), &["check", &dir]));
    }
    let dir = fixture("manifest_unknown_key");
    assert_golden(&case(
        "manifest_unknown_key_json",
        &["check", &dir, "--format=json"],
    ));
}

/// A package whose `oska` names a newer toolchain than this `oskac` is
/// refused with `E0407` by every command that reads the manifest, and its
/// modules are not checked (spec #191, ticket #204). The message names this
/// build's version, so it is not a golden file: a release would change it.
#[test]
fn a_package_needing_a_newer_oskac_is_refused_by_every_command() {
    let running = env!("CARGO_PKG_VERSION");
    let refused = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .current_dir(repo_root())
            .output()
            .expect("oskac should run");
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let dir = fixture("manifest_needs_newer_oskac");
    let library = fixture("manifest_needs_newer_oskac_library");
    // The library is refused by `run` and `build` for being one, but the
    // toolchain comes first.
    for (command, dir) in [
        ("check", &dir),
        ("run", &dir),
        ("test", &dir),
        ("build", &dir),
        ("run", &library),
        ("build", &library),
    ] {
        let (stdout, stderr) = refused(&[command, dir]);
        assert_eq!(stdout, "", "{command} {dir}");
        assert_eq!(
            stderr,
            format!(
                "{dir}/oska.toml:4:8: error[E0407]: this package needs `oskac` 999.0.0 or newer, \
                 and this is `oskac` {running}; install a newer `oskac` with \
                 `curl -fsSL https://oskalang.dev/install.sh | sh` \
                 (on Windows, see https://oskalang.dev) (bytes 49..58)\n"
            ),
            "{command} {dir}"
        );
    }
    let (json, _) = refused(&["check", &dir, "--format=json"]);
    assert!(json.contains("\"code\":\"E0407\""), "{json}");
    assert!(
        json.contains("needs `oskac` 999.0.0 or newer") && json.contains(running),
        "{json}"
    );
    assert!(
        json.contains("\"functions\": []"),
        "no module is checked: {json}"
    );
}

/// `oska` is a minimum: an older minimum than this `oskac` is accepted.
#[test]
fn a_package_whose_minimum_oskac_is_older_checks_and_runs() {
    let dir = fixture("manifest_oska_minimum");
    for command in ["check", "run", "test"] {
        assert_golden(&case(
            &format!("manifest_oska_minimum_{command}"),
            &[command, &dir],
        ));
    }
}

#[test]
fn a_bad_name_a_misplaced_main_and_a_symlink_are_refused() {
    for name in ["bad_name", "main_elsewhere", "symlink"] {
        let dir = fixture(name);
        assert_golden(&case(name, &["check", &dir]));
    }
    let symlink = fixture("symlink");
    assert_golden(&case("symlink_run", &["run", &symlink]));
}

#[test]
fn a_directory_without_a_manifest_is_an_error_with_a_hint() {
    let dir = fixture("no_manifest");
    for command in ["check", "run", "test"] {
        assert_golden(&case(&format!("no_manifest_{command}"), &[command, &dir]));
    }
    assert_golden(&case("no_manifest_json", &["check", &dir, "--format=json"]));
}

#[test]
fn a_multi_module_package_checks_runs_and_tests() {
    let multi = fixture("multi");
    for command in ["check", "run", "test"] {
        assert_golden(&case(&format!("multi_{command}"), &[command, &multi]));
    }
    assert_golden(&case("multi_test_json", &["test", &multi, "--format=json"]));
}

#[test]
fn a_panic_in_a_helper_module_names_that_module_and_its_own_location() {
    let panicking = fixture("multi_panic");
    assert_golden(&case("multi_panic_run", &["run", &panicking]));
    assert_golden(&case(
        "multi_panic_run_json",
        &["run", &panicking, "--format=json"],
    ));
}

#[test]
fn a_failing_test_in_a_helper_module_names_that_module_and_its_own_location() {
    let failing = fixture("multi_failing_test");
    assert_golden(&case("multi_failing_test", &["test", &failing]));
    assert_golden(&case(
        "multi_failing_test_json",
        &["test", &failing, "--format=json"],
    ));
}

/// Every package under `examples/` checks, runs (when it has a `main`)
/// and passes its tests, as the single-file examples do.
#[test]
fn every_example_package_checks_runs_and_tests() {
    let examples = repo_root().join("examples");
    let mut packages: Vec<String> = std::fs::read_dir(&examples)
        .expect("examples/ should exist")
        .map(|e| e.expect("examples/ entry"))
        .filter(|e| e.path().join("oska.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    packages.sort();
    assert!(!packages.is_empty(), "expected an example package");
    for name in packages {
        let dir = format!("examples/{name}");
        for command in ["check", "run", "test"] {
            assert_golden(&case(
                &format!("example_{name}_{command}"),
                &[command, &dir],
            ));
        }
    }
}
