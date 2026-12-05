// SPDX-License-Identifier: Apache-2.0
//! `Declassify` on the command line (#773, spec #770, ADR 0029): `main`
//! receives the capability and passes it down; `declass.lower(value,
//! Public)` returns the value at the lower classification, which then
//! passes a `Public` sink; code without the capability cannot lower
//! (`E0221`); `oskac audit` lists every `lower` call; and an unused
//! `Declassify` fails the release check (`E0296`). The interpreter and the
//! native backend print the same.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test classification_declassify`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
mod differential;

use common::golden::assert_golden_file;
use common::portable::Scratch;
use std::path::Path;
use std::process::Output;

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";

/// `main` hands `Declassify` to `release`, which lowers an internal email
/// to `Public` for a `Public` sink (`Stdout`).
const RELEASES: &str = "\
fn release(declass: Declassify, email: Classified<String, Confidential>) -> String {
    declass.lower(email, Public)
}

fn main(out: Stdout, declass: Declassify) -> Result<(), IoError> {
    let email: Classified<String, Confidential> = \"ada@example.com\"
    out.println(release(declass, email))
}
";

/// `main` holds `Declassify` and never uses it.
const UNUSED: &str = "\
fn main(out: Stdout, declass: Declassify) -> Result<(), IoError> {
    out.println(\"hi\")
}
";

/// `leak` was never handed the capability.
const WITHOUT: &str = "\
fn leak(email: Classified<String, Confidential>) -> String {
    declass.lower(email, Public)
}

fn main(out: Stdout) -> Result<(), IoError> {
    let email: Classified<String, Confidential> = \"ada@example.com\"
    out.println(leak(email))
}
";

fn package(name: &str, main: &str) -> Scratch {
    let dir = Scratch::new("classification_declassify", name);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
    std::fs::write(dir.join("src/main.osk"), main).expect("program");
    dir
}

/// Run `oskac args` in `dir` and compare the exit code, stdout and stderr
/// with the golden file `name`.
fn assert_golden(name: &str, dir: &Path, args: &[&str]) -> Output {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run");
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("output should be UTF-8");
    let actual = format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        text(&output.stdout),
        text(&output.stderr),
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/classification_declassify")
        .join(format!("{name}.txt"));
    assert_golden_file(&golden, &actual);
    output
}

#[test]
fn lowered_text_passes_a_public_sink() {
    let dir = package("run", RELEASES);
    let output = assert_golden("run", &dir, &["run", "--interpret", "."]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"ada@example.com\n");
}

#[test]
fn code_without_the_capability_cannot_lower() {
    let dir = package("without", WITHOUT);
    let output = assert_golden("without", &dir, &["check", "."]);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn audit_lists_every_lower_call() {
    let dir = package("audit", RELEASES);
    let output = assert_golden("audit", &dir, &["audit", "."]);
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn audit_lists_every_lower_call_as_json() {
    let dir = package("audit_json", RELEASES);
    let output = assert_golden("audit_json", &dir, &["audit", ".", "--format=json"]);
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn an_unused_declassify_fails_the_release_check() {
    let dir = package("unused", UNUSED);
    let output = assert_golden("unused", &dir, &["check", ".", "--release"]);
    assert_eq!(output.status.code(), Some(1));
    let ordinary = assert_golden("unused_ordinary", &dir, &["check", "."]);
    assert_eq!(ordinary.status.code(), Some(0));
}

#[test]
fn a_used_declassify_passes_the_release_check() {
    let dir = package("used", RELEASES);
    let output = assert_golden("used", &dir, &["check", ".", "--release"]);
    assert_eq!(output.status.code(), Some(0));
}

#[cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#[test]
fn the_interpreter_and_the_native_backend_lower_the_same() {
    use differential::{assert_same, Case};
    let outcome = assert_same(&Case::package(
        "classification-declassify",
        &[("oska.toml", MANIFEST), ("src/main.osk", RELEASES)],
    ));
    assert_eq!(outcome.exit_code, Some(0), "{outcome:#?}");
    assert_eq!(outcome.stdout, "ada@example.com\n", "{outcome:#?}");
}
