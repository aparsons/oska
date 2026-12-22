// SPDX-License-Identifier: Apache-2.0
//! `oskac context --at` (spec #1389, ticket #1405): what is usable at a
//! position, with the same shape as `--function`. The fixture
//! `tests/fixtures/context_at.osk` has a position inside a nested block,
//! after some `let`s and before another.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test context_at_golden` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "crates/oskac/tests/fixtures/context_at.osk";
/// The line of `let marker = inner`, at its `inner`: `docs`, `inner` and the
/// parameters are in scope, `marker` itself is not yet, and `after` is
/// declared later.
const NESTED: &str = "16:22";

fn oskac(args: &[&str]) -> Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(&root)
        .env_remove("CI")
        .output()
        .expect("oskac should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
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
        "the output differs from {}; rerun with UPDATE_GOLDEN=1 if the change is intended\n{actual}",
        golden.display()
    );
}

#[test]
fn a_position_in_a_nested_block_prints_the_documented_json() {
    let output = oskac(&["context", FIXTURE, "--at", NESTED, "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "context_at.json");
}

#[test]
fn a_position_prints_the_same_facts_as_text_without_json() {
    let output = oskac(&["context", FIXTURE, "--at", NESTED]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "context_at.txt");
}

#[test]
fn only_the_names_in_scope_at_the_position_are_listed() {
    let json = text(&oskac(&["context", FIXTURE, "--at", NESTED, "--json"]).stdout);
    for name in ["before", "docs", "inner"] {
        assert!(json.contains(&format!("{{\"name\":\"{name}\"")), "{name}");
    }
    // Not yet bound, or bound after the block.
    for name in ["marker", "after"] {
        assert!(!json.contains(&format!("{{\"name\":\"{name}\"")), "{name}");
    }
}

#[test]
fn after_the_block_the_inner_names_are_gone() {
    let json = text(&oskac(&["context", FIXTURE, "--at", "20:5", "--json"]).stdout);
    assert!(json.contains("{\"name\":\"before\""), "{json}");
    assert!(json.contains("{\"name\":\"after\""), "{json}");
    assert!(!json.contains("{\"name\":\"docs\""), "{json}");
    assert!(!json.contains("{\"name\":\"inner\""), "{json}");
}

#[test]
fn function_names_are_the_same_as_the_function_form() {
    let at = text(&oskac(&["context", FIXTURE, "--at", NESTED, "--json"]).stdout);
    assert!(at.contains("\"function\": \"report\""), "{at}");
    let by_name = text(&oskac(&["context", FIXTURE, "--function", "report", "--json"]).stdout);
    // Every name of the position is a name of the function form.
    for line in at.lines().filter(|l| l.contains("\"applies\"")) {
        assert!(by_name.contains(line.trim()), "{line}");
    }
}

#[test]
fn two_runs_give_identical_bytes() {
    let args = ["context", FIXTURE, "--at", NESTED, "--json"];
    assert_eq!(oskac(&args).stdout, oskac(&args).stdout);
}

#[test]
fn a_position_outside_a_function_is_an_error_naming_the_functions() {
    let output = oskac(&["context", FIXTURE, "--at", "1:1", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let json = text(&output.stdout);
    assert!(json.contains("\"error\":\"not_in_function\""), "{json}");
    assert!(
        json.contains("\"functions\":[\"double\",\"report\",\"main\"]"),
        "{json}"
    );
}

#[test]
fn a_line_past_the_end_is_a_bad_position() {
    let output = oskac(&["context", FIXTURE, "--at", "99:1", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stdout).contains("\"error\":\"bad_position\""));
}

#[test]
fn function_and_at_together_are_a_usage_error() {
    let output = oskac(&["context", FIXTURE, "--function", "report", "--at", NESTED]);
    assert_eq!(output.status.code(), Some(2));
}
