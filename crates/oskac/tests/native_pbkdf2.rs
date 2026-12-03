// SPDX-License-Identifier: Apache-2.0
//! `std.pbkdf2` (#1019) natively. Its test vectors are the test-bearing
//! fixture `fixtures/pbkdf2_vectors.osk`, which the native test corpus
//! runs on both backends; this file runs RFC 7914's 80,000-iteration
//! vector (`native_only/pbkdf2_80000.osk`), which the interpreter is too
//! slow for, and builds a program that uses the module for every target.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::process::Command;

#[test]
fn rfc_7914_with_80000_iterations_passes_natively() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/native_only/pbkdf2_80000.osk");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("test")
        .arg(&path)
        .output()
        .expect("oskac runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("0 failed"), "{stdout}");
    assert!(stdout.matches("... ok").count() >= 1, "{stdout}");
}
