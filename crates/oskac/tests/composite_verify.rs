// SPDX-License-Identifier: Apache-2.0
//! `std.composite` (RFC 10073, verify only) as programs run: the known-answer
//! signatures of the RFC's appendix E and the signatures changed in one half,
//! in `fixtures/composite_vectors.osk`, on both backends. The module has no
//! function that signs.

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

use std::path::Path;
use std::process::Command;

const FIXTURE: &str = "tests/fixtures/composite_vectors.osk";

fn run(extra: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("test")
        .args(extra)
        .arg(FIXTURE)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("oskac runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("19 tests: 19 passed, 0 failed"), "{stdout}");
    stdout
}

/// Known-answer composite signatures verify, and one with a bad half is
/// refused, natively.
#[test]
fn the_rfc_signatures_verify_natively() {
    run(&[]);
}

/// The same, in the interpreter.
#[test]
fn the_rfc_signatures_verify_in_the_interpreter() {
    run(&["--interpret"]);
}

/// There is no way to sign a composite: `std.composite` declares no function
/// that signs, and none of its public functions takes a private key.
#[test]
fn nothing_signs_a_composite() {
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../oska-check/src/std/composite.osk"),
    )
    .expect("the module's source");
    let public: Vec<&str> = source
        .lines()
        .filter(|line| line.starts_with("pub fn "))
        .collect();
    assert_eq!(public.len(), 1, "{public:?}");
    assert!(public[0].starts_with("pub fn verify("), "{public:?}");
    let code: Vec<&str> = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    for word in [
        "fn sign(",
        "fn sign_",
        ".sign(",
        "PrivateKey",
        "CryptoKey",
        "Secret",
    ] {
        assert!(
            !code.iter().any(|l| l.contains(word)),
            "std.composite mentions {word}"
        );
    }
}
