// SPDX-License-Identifier: Apache-2.0
//! `oskac build --target wasm32` (ADR 0047, ticket #976): the module it
//! writes, the imports it lists, and that `--target all` leaves it out.
//!
//! The cases with golden output compare the exit code, stdout, stderr and
//! the files the build left with `tests/golden/build_target/<case>.txt`;
//! regenerate them after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test wasm32_build` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use common::golden::assert_golden_file;
use common::portable::Scratch;

const HELLO: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// A scratch directory holding `hello.osk`.
fn workspace(case: &str) -> Scratch {
    let dir = Scratch::new("wasm32-build", case);
    std::fs::write(dir.join("hello.osk"), HELLO).expect("should write hello.osk");
    dir
}

/// Every file under `dir`, by relative path.
fn files_in(dir: &Path, prefix: &str, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("should list the directory") {
        let entry = entry.expect("a directory entry");
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            files_in(&entry.path(), &format!("{name}/"), out);
        } else {
            out.insert(name);
        }
    }
}

fn files(dir: &Path) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    files_in(dir, "", &mut set);
    set
}

/// Run `oskac args` in `dir`.
fn oskac(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

/// Run `oskac args` in a fresh directory holding `hello.osk`, and compare
/// with the golden file `case`. The directory, for a closer look.
fn assert_golden(case: &str, args: &[&str]) -> Scratch {
    let dir = workspace(case);
    let before = files(&dir);
    let output = oskac(&dir, args);
    let after = files(&dir);
    let written: Vec<&String> = after.difference(&before).collect();
    let actual = format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}--- written\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        written.iter().map(|w| format!("{w}\n")).collect::<String>(),
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/build_target")
        .join(format!("{case}.txt"));
    assert_golden_file(&golden, &actual);
    dir
}

#[test]
fn wasm32_builds_a_module_and_lists_its_imports() {
    let dir = assert_golden("wasm32", &["build", "hello.osk", "--target", "wasm32"]);
    let module = std::fs::read(dir.join("hello.wasm")).expect("hello.wasm should exist");
    assert_eq!(&module[..8], b"\0asm\x01\0\0\0");
}

#[test]
fn wasm32_json_lists_the_imports() {
    assert_golden(
        "wasm32_json",
        &[
            "build",
            "hello.osk",
            "--target",
            "wasm32",
            "--format=json",
            "-o",
            "out.wasm",
        ],
    );
}

#[test]
fn target_all_does_not_include_wasm32() {
    let dir = workspace("all_no_wasm");
    let out = oskac(&dir, &["build", "hello.osk", "--target", "all"]);
    assert!(out.status.success());
    let files = files(&dir);
    assert!(files.iter().all(|f| !f.ends_with(".wasm")), "{files:?}");
}
