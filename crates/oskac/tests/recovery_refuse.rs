// SPDX-License-Identifier: Apache-2.0
//! Spec #1222, ticket #1231 (ADR 0066): `oskac fmt` and `oskac fix` print
//! the syntax errors and leave a broken file byte-identical, and write no
//! file. The real binary runs on fixture files.
//!
//! The files here parse to a tree with an error node; a hand-made one is
//! also refused by `fix` in `fix/rounds.rs`'s tests and by `format_module`
//! in `oska-syntax`'s.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::Path;
use std::process::Output;

use common::portable::{output_of, Scratch};

/// A broken function, then a sound one. A `;` would be a lexer error with
/// a fix of its own, which `oskac fix` applies to a file that does not
/// parse today, so the fixture has none.
const BROKEN: &str = "fn broken( {\n}\n\nfn main(out: Stdout) -> Result<(), IoError> {\n    out.println(\"hi\")\n}\n";

fn oskac(dir: &Path, args: &[&str]) -> Output {
    output_of(
        std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .current_dir(dir),
    )
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

fn setup(name: &str) -> Scratch {
    let dir = Scratch::new("recovery_refuse", name);
    std::fs::write(dir.join("app.osk"), BROKEN).expect("write");
    dir
}

fn assert_untouched(dir: &Path) {
    let bytes = std::fs::read(dir.join("app.osk")).expect("read");
    assert_eq!(bytes, BROKEN.as_bytes());
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("list")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["app.osk"], "no file is written or left behind");
}

#[test]
fn fmt_leaves_a_broken_file_byte_identical_and_exits_with_the_syntax_error() {
    let dir = setup("fmt");
    let out = oskac(&dir, &["fmt", "app.osk"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr).contains("syntax error"),
        "{}",
        text(&out.stderr)
    );
    assert_untouched(&dir);
}

#[test]
fn fix_leaves_a_broken_file_byte_identical() {
    let dir = setup("fix");
    let out = oskac(&dir, &["fix", "app.osk"]);
    assert_ne!(out.status.code(), Some(0));
    assert!(!text(&out.stderr).is_empty() || !text(&out.stdout).is_empty());
    assert_untouched(&dir);
}

/// A broken function, and a sound one with a stray `;`, which has a
/// `machine` fix of its own. Applying it would leave the broken text, so
/// `fix` refuses the file and writes nothing.
const BROKEN_WITH_FIXABLE: &str = "fn broken( {\n}\n\nfn main(out: Stdout) -> Result<(), IoError> {\n    out.println(\"hi\");\n}\n";

#[test]
fn fix_leaves_a_broken_file_with_a_fixable_diagnostic_byte_identical() {
    let dir = Scratch::new("recovery_refuse", "fix_fixable");
    std::fs::write(dir.join("app.osk"), BROKEN_WITH_FIXABLE).expect("write");
    let out = oskac(&dir, &["fix", "app.osk"]);
    assert_ne!(out.status.code(), Some(0));
    assert!(
        text(&out.stderr).contains("refusing to fix"),
        "{}",
        text(&out.stderr)
    );
    let bytes = std::fs::read(dir.join("app.osk")).expect("read");
    assert_eq!(bytes, BROKEN_WITH_FIXABLE.as_bytes());
}

/// The same stray `;` in a file with nothing else wrong: the fix leaves a
/// file that parses clean, so it is applied.
#[test]
fn fix_still_applies_a_syntax_fix_whose_result_parses_clean() {
    let dir = Scratch::new("recovery_refuse", "fix_clean");
    let source = "fn main(out: Stdout) -> Result<(), IoError> {\n    out.println(\"hi\");\n}\n";
    std::fs::write(dir.join("app.osk"), source).expect("write");
    let out = oskac(&dir, &["fix", "app.osk"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let bytes = std::fs::read_to_string(dir.join("app.osk")).expect("read");
    assert_eq!(bytes, source.replace("\");", "\")"));
}
