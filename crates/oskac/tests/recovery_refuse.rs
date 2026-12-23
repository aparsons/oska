// SPDX-License-Identifier: Apache-2.0
//! Spec #1222, ticket #1231 (ADR 0066): `oskac fmt` and `oskac fix` print
//! the syntax errors and leave a broken file byte-identical, and write no
//! file. The real binary runs on fixture files.
//!
//! The parser makes no error node yet, so the files here fail to parse; a
//! tree with an error node is refused by `fix` in `fix/rounds.rs`'s tests
//! and by `format_module` in `oska-syntax`'s.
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
