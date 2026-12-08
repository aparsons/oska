// SPDX-License-Identifier: Apache-2.0
//! The authority report of a tool that replaces a store's checkpoint key
//! (#1083): the replacement holds two checkpoint capabilities, the old key
//! and the new, and the lost-key path holds a `KeyRecovery` in place of the
//! old one, each its own line. A function that gains a `KeyRecovery` fails
//! the authority baseline gate (exit 3).
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test store_key_replace` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::portable::{json_escape, Scratch};

const FIXTURES: &str = "crates/oskac/tests/fixtures/authority_diff";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn oskac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(root())
        .output()
        .expect("oskac should run")
}

fn assert_golden(actual: &str, golden: &Path) {
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(golden, actual).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(golden).expect("golden file should exist");
    assert!(
        actual == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{actual}",
        golden.display()
    );
}

#[test]
fn the_authority_report_lists_what_a_key_replacement_holds() {
    let output = oskac(&["check", "crates/oskac/tests/fixtures/store_key_replace.osk"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(text.contains("KeyRecovery (lost)"), "{text}");
    assert!(text.contains("CheckpointCapability (old)"), "{text}");
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/check_store_key_replace.txt");
    assert_golden(&text, &golden);
}

/// What `oskac check` of the case's `after.osk` shows against `baseline`,
/// with the baseline's path and `oskac`'s version as placeholders.
fn compare(case: &str, baseline: &Path, json: bool) -> String {
    let program = format!("{FIXTURES}/{case}/after.osk");
    let flag = format!("--baseline={}", baseline.display());
    let mut args = vec!["check", program.as_str(), flag.as_str()];
    if json {
        args.push("--format=json");
    }
    let output = oskac(&args);
    let shown = format!(
        "exit: {}\n--- stdout\n{}--- stderr\n{}",
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let escaped = json_escape(&baseline.display().to_string());
    shown
        .replace(&escaped, "<baseline>")
        .replace(&baseline.display().to_string(), "<baseline>")
        .replace(env!("CARGO_PKG_VERSION"), "<version>")
}

#[test]
fn a_function_that_gains_a_key_recovery_capability_fails_the_gate() {
    let case = "gains_key_recovery";
    let dir = Scratch::new("oska-store-key-replace", case);
    let baseline = dir.join("baseline.json");
    let flag = format!("--update-baseline={}", baseline.display());
    let before = format!("{FIXTURES}/{case}/before.osk");
    let written = oskac(&["check", &before, &flag]);
    assert!(written.status.success(), "{written:?}");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/authority_diff");
    let text = compare(case, &baseline, false);
    let json = compare(case, &baseline, true);
    assert_golden(&text, &golden.join(format!("{case}.txt")));
    assert_golden(&json, &golden.join(format!("{case}.json")));
    assert_eq!(text.lines().next(), Some("exit: 3"));
    assert_eq!(json.lines().next(), Some("exit: 3"));
}
