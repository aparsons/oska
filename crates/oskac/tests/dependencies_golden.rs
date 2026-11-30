// SPDX-License-Identifier: Apache-2.0
//! The first end-to-end demo of a dependency (spec #926, ticket #930): a
//! package that depends on one cached package uses `use text.x`, and
//! `oskac check`, `run` and `test` check and run the whole graph as one
//! program. Only the dependency's `pub` items are visible, and every
//! report entry names its package and file.
//!
//! Each case runs the real binary from the repository root with the
//! package cache at `fixtures/dependencies/cache` (`OSKA_PACKAGE_CACHE`),
//! and compares the exit code, stdout and stderr with
//! `tests/golden/dependencies/<case>.txt`. A `run` or `test` case runs
//! twice, by default (natively where the host has a backend) and with
//! `--interpret`, and both must meet the same golden file. To regenerate
//! the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test dependencies_golden` and
//! review the diff.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::fixture_cache::FixtureCache;
use common::portable::{literal_path, output_of};

/// A package that depends on `github.com/acme/text` at 1.2.0.
const APP: &str = "crates/oskac/tests/fixtures/dependencies/app";
/// The same dependency, with a use of its private and `pub(pkg)` items.
const PRIVATE: &str = "crates/oskac/tests/fixtures/dependencies/app_private";

/// `wire` approved as `[]`, though `netio` below it needs `Net`, and the
/// same package with the approval changed to `["Net"]`.
const WIDENED: &str = "crates/oskac/tests/fixtures/dependencies/app_widened";
const APPROVED: &str = "crates/oskac/tests/fixtures/dependencies/app_approved";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

fn package_cache() -> PathBuf {
    repo_root().join("crates/oskac/tests/fixtures/dependencies/cache")
}

fn oskac_with_cache(args: &[&str], cache: &Path) -> std::process::Output {
    output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .env("OSKA_PACKAGE_CACHE", cache)
            .current_dir(repo_root()),
    )
}

fn transcript(args: &[&str], shown: &[&str]) -> String {
    let output = oskac_with_cache(args, &package_cache());
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        shown.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        common::golden::mask_durations(&String::from_utf8_lossy(&output.stdout)),
        String::from_utf8_lossy(&output.stderr),
    )
}

fn assert_golden(name: &str, actual: &str) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/dependencies")
        .join(format!("{name}.txt"));
    common::golden::assert_golden_file(&golden, actual);
}

/// `oskac <args>` meets the golden file `name`, by default and with
/// `--interpret`.
fn assert_both_backends(name: &str, args: &[&str]) {
    assert_golden(name, &transcript(args, args));
    let mut interpreted = args.to_vec();
    interpreted.push("--interpret");
    assert_golden(name, &transcript(&interpreted, args));
}

#[test]
fn check_reports_the_whole_graph_and_names_each_dependency_function_by_package() {
    assert_golden("check", &transcript(&["check", APP], &["check", APP]));
    assert_golden(
        "check_json",
        &transcript(
            &["check", APP, "--format=json"],
            &["check", APP, "--format=json"],
        ),
    );
}

#[test]
fn run_calls_the_dependency_the_same_on_both_backends() {
    assert_both_backends("run", &["run", APP]);
}

#[test]
fn test_runs_the_packages_tests_and_not_the_dependencys() {
    assert_both_backends("test", &["test", APP]);
}

#[test]
fn a_path_to_a_private_item_of_a_dependency_is_refused_by_every_command() {
    assert_golden(
        "private_check",
        &transcript(&["check", PRIVATE], &["check", PRIVATE]),
    );
    assert_both_backends("private_run", &["run", PRIVATE]);
    assert_both_backends("private_test", &["test", PRIVATE]);
}

#[test]
fn a_dependency_that_is_not_in_the_cache_is_refused_with_where_it_should_be() {
    let empty = FixtureCache::new("deps-empty");
    for command in ["check", "run", "test"] {
        let output = oskac_with_cache(&[command, APP], empty.root());
        assert_eq!(output.status.code(), Some(1), "{command}");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(text.contains("E0420"), "{command}: {text}");
        assert!(text.contains("github.com/acme/text"), "{command}: {text}");
    }
}

#[test]
fn a_widening_below_an_approved_dependency_is_refused_by_every_command() {
    assert_golden(
        "widened_check",
        &transcript(&["check", WIDENED], &["check", WIDENED]),
    );
    assert_both_backends("widened_run", &["run", WIDENED]);
    assert_both_backends("widened_test", &["test", WIDENED]);
    let build = transcript(&["build", WIDENED], &["build", WIDENED]);
    assert!(build.contains("E0430"), "{build}");
}

#[test]
fn the_same_package_runs_once_the_approval_covers_the_widening() {
    assert_golden(
        "approved_check",
        &transcript(&["check", APPROVED], &["check", APPROVED]),
    );
    assert_both_backends("approved_run", &["run", APPROVED]);
}
