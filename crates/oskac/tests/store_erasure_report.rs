// SPDX-License-Identifier: Apache-2.0
//! The authority report lists the erasure capability as its own line (ADR
//! 0057, #1123). The golden file is `tests/golden/check_store_erasure.txt`;
//! regenerate it with `UPDATE_GOLDEN=1 cargo test -p oskac --test
//! store_erasure_report` and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::Path;
use std::process::Command;

/// A function that takes the erasure capability shows it as its own line
/// (ADR 0057, #1123); one that builds and returns it shows only the directory.
#[test]
fn the_authority_report_lists_the_erasure_capability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([
            "check",
            "crates/oskac/tests/fixtures/store_erasure_report.osk",
        ])
        .current_dir(&root)
        .output()
        .expect("oskac should run");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(
        text.contains("Erasure (erasure)"),
        "the capability is a line of its own: {text}"
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/check_store_erasure.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &text).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        text == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{text}",
        golden.display()
    );
}

/// A function that builds an erasure capability over narrower directories than
/// the ones it was given, and takes none, shows no `Erasure` line: it gained
/// nothing. The capability has no `narrow` of its own (ADR 0057 says it will
/// narrow to a set of subjects); the runtime refusals of a capability that
/// does not hold the subject's key are tested in
/// `crates/oska-run/tests/store_subject_keys.rs` and `store_erase.rs`.
#[test]
fn building_an_erasure_capability_over_narrower_directories_shows_no_erasure_line() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([
            "check",
            "crates/oskac/tests/fixtures/store_erasure_report.osk",
        ])
        .current_dir(&root)
        .output()
        .expect("oskac should run");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 output");
    let line = text
        .lines()
        .find(|l| l.starts_with("fn narrowed_erasure:"))
        .expect("the function is reported");
    assert!(
        !line.contains("Erasure"),
        "a function that takes no erasure capability has no such line: {line}"
    );
}
