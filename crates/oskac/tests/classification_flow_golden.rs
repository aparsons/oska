// SPDX-License-Identifier: Apache-2.0
//! `oskac check` on classification (#771, ADR 0029).
//! `tests/fixtures/classification_flow.osk` passes a slice of
//! `Confidential` text where plain `String` (`Public`) is required, and
//! gets `E0321`, naming the value and both classifications.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test classification_flow_golden`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// `oskac check` on the fixture `name`, with `format` if given: what it
/// wrote (stderr, then stdout), and whether it succeeded.
fn check(name: &str, format: Option<&str>) -> (String, bool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(["check", &format!("crates/oskac/tests/fixtures/{name}")])
        .current_dir(&root);
    if let Some(format) = format {
        command.arg(format);
    }
    let output = command.output().expect("oskac should run");
    let stderr = String::from_utf8(output.stderr).expect("output should be UTF-8");
    let stdout = String::from_utf8(output.stdout).expect("output should be UTF-8");
    (format!("{stderr}{stdout}"), output.status.success())
}

fn assert_golden(actual: &str, name: &str) {
    let golden: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, actual).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        actual == expected,
        "the report differs from {}; rerun with UPDATE_GOLDEN=1 if the change is intended\n{actual}",
        golden.display()
    );
}

#[test]
fn confidential_text_in_a_public_slot_is_e0321() {
    let (output, ok) = check("classification_flow.osk", None);
    assert!(!ok, "the fixture should fail to check: {output}");
    assert!(output.contains("E0321"), "{output}");
    assert!(
        output.contains("`Confidential`") && output.contains("`Public`"),
        "{output}"
    );
    assert_golden(&output, "check_classification_flow.txt");
}

#[test]
fn confidential_text_in_a_public_slot_is_e0321_as_json() {
    let (output, ok) = check("classification_flow.osk", Some("--format=json"));
    assert!(!ok, "the fixture should fail to check: {output}");
    assert_golden(&output, "check_classification_flow.json");
}

#[test]
fn internal_text_printed_is_e0323() {
    let (output, ok) = check("classification_sink.osk", None);
    assert!(!ok, "the fixture should fail to check: {output}");
    assert!(output.contains("E0323"), "{output}");
    for fragment in ["`Internal`", "`Stdout.println`", "`Public`", "user {email}"] {
        assert!(output.contains(fragment), "{fragment} in {output}");
    }
    assert_golden(&output, "check_classification_sink.txt");
}

#[test]
fn internal_text_sent_to_a_default_host_is_e0328() {
    let (output, ok) = check("classification_net.osk", None);
    assert!(!ok, "the fixture should fail to check: {output}");
    assert!(output.contains("E0328"), "{output}");
    for fragment in ["`Internal`", "`Public`", "`email`"] {
        assert!(output.contains(fragment), "{fragment} in {output}");
    }
    assert_golden(&output, "check_classification_net.txt");
}

#[test]
fn confidential_text_in_a_model_prompt_is_e0323() {
    let (output, ok) = check("classification_llm.osk", None);
    assert!(!ok, "the fixture should fail to check: {output}");
    assert!(output.contains("E0323"), "{output}");
    for fragment in ["`note`", "`Confidential`", "`Model.ask`", "`Public`"] {
        assert!(output.contains(fragment), "{fragment} in {output}");
    }
}
