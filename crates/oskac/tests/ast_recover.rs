// SPDX-License-Identifier: Apache-2.0
//! `oskac parse --recover` (spec #1222, ticket #1234, ADR 0066): the export
//! of a file with a syntax error holds an `error` node, with its span, in the
//! place of the unreadable item; without the flag the export refuses the
//! file. The `ast_version` is unchanged.
//!
//! To regenerate the golden file after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test ast_recover` and review the
//! diff.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::golden::assert_golden_file;
use common::Json;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BROKEN: &str = "ast_recover.osk";

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn oskac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(golden_dir())
        .output()
        .expect("oskac should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
}

#[test]
fn without_the_flag_the_export_refuses_a_broken_file() {
    let out = oskac(&["parse", BROKEN, "--format=json"]);
    assert!(!out.status.success());
    let stdout = text(&out.stdout);
    assert!(stdout.contains("\"code\""), "{stdout}");
    assert!(!stdout.contains("ast_version"), "{stdout}");
}

#[test]
fn with_the_flag_a_broken_file_exports_matching_the_golden_file() {
    let out = oskac(&["parse", BROKEN, "--format=json", "--recover"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_golden_file(&golden_dir().join("ast_recover.json"), &text(&out.stdout));
}

#[test]
fn each_error_node_has_its_span_and_the_version_is_unchanged() {
    let src = std::fs::read_to_string(golden_dir().join(BROKEN)).expect("fixture");
    let out = oskac(&["parse", BROKEN, "--format=json", "--recover"]);
    let json = Json::parse(&text(&out.stdout));
    assert_eq!(json.get("ast_version"), Some(&Json::Num(1)));
    let Some(Json::Arr(items)) = json.get("items") else {
        panic!("items should be an array");
    };
    let kinds: Vec<&Json> = items.iter().filter_map(|i| i.get("kind")).collect();
    assert_eq!(
        kinds,
        [
            &Json::Str("FnItem".into()),
            &Json::Str("error".into()),
            &Json::Str("FnItem".into())
        ]
    );
    let span = items[1].get("span").expect("an error node has a span");
    let (Some(Json::Num(start)), Some(Json::Num(end))) = (span.get("start"), span.get("end"))
    else {
        panic!("span has a start and an end");
    };
    let covered = &src[*start as usize..*end as usize];
    assert!(covered.starts_with("fn broken"), "{covered:?}");
    assert!(!covered.contains("fn last"), "{covered:?}");
}

#[test]
fn the_flag_prints_each_syntax_error_on_stderr() {
    let out = oskac(&["parse", BROKEN, "--recover"]);
    assert!(out.status.success());
    assert!(text(&out.stderr).contains(BROKEN), "{}", text(&out.stderr));
}

#[test]
fn only_parse_takes_the_flag() {
    let out = oskac(&["check", BROKEN, "--recover"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn a_file_that_parses_exports_as_without_the_flag() {
    let hello = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello.osk");
    let hello = hello.to_str().expect("a UTF-8 path");
    let with = oskac(&["parse", hello, "--format=json", "--recover"]);
    let without = oskac(&["parse", hello, "--format=json"]);
    assert!(with.status.success());
    assert_eq!(with.stdout, without.stdout);
    assert!(with.stderr.is_empty());
}
