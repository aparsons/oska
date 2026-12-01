// SPDX-License-Identifier: Apache-2.0
//! `oskac check --format=json` lists each contract with its status
//! (ADR 0045): a trait contract once on the trait, a package with none
//! as an empty list and zero counts. The reports are checked in.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test contract_status_golden`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn assert_golden(fixture: &str, golden_name: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([
            "check",
            &format!("crates/oskac/tests/fixtures/{fixture}"),
            "--format=json",
        ])
        .current_dir(&root)
        .output()
        .expect("oskac should run");
    let actual = String::from_utf8(output.stdout).expect("output should be UTF-8");
    assert!(
        output.status.success(),
        "the fixture should check: {actual}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let golden: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(golden_name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &actual).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        actual == expected,
        "the report differs from {}; rerun with UPDATE_GOLDEN=1 if the change is intended\n{actual}",
        golden.display()
    );
}

#[test]
fn each_contract_is_listed_with_its_status_and_a_trait_contract_once() {
    assert_golden("contract_status.osk", "check_contract_status.json");
}

#[test]
fn a_program_with_no_contracts_lists_none_and_counts_zero() {
    assert_golden(
        "contract_status_none.osk",
        "check_contract_status_none.json",
    );
}
