// SPDX-License-Identifier: Apache-2.0
//! The authority report lists the history capability as its own line (ADR
//! 0056, #1119). The golden file is `tests/golden/check_store_history.txt`;
//! regenerate it with `UPDATE_GOLDEN=1 cargo test -p oskac --test
//! store_history_report` and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::Path;
use std::process::Command;

/// A function that takes the history capability shows it as its own line
/// (ADR 0056, #1119); one that builds and returns it shows only the directory.
#[test]
fn the_authority_report_lists_the_history_capability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([
            "check",
            "crates/oskac/tests/fixtures/store_history_report.osk",
        ])
        .current_dir(&root)
        .output()
        .expect("oskac should run");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(
        text.contains("History (past)"),
        "the capability is a line of its own: {text}"
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/check_store_history.txt");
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
