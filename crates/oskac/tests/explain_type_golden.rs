// SPDX-License-Identifier: Apache-2.0
//! `oskac explain-type <Type>` (spec #1389, ticket #1408). The fixture
//! `tests/fixtures/explain_type.osk` has a struct, an enum, a trait that
//! the struct implements, and a capability holder. The goldens cover a
//! prelude type, a `std` type and a user type, and a typo gives the closest
//! names.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test explain_type_golden` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "crates/oskac/tests/fixtures/explain_type.osk";

fn oskac_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .env_remove("CI")
        .output()
        .expect("oskac should run")
}

fn oskac(args: &[&str]) -> Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    oskac_in(&root, args)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
}

fn assert_golden(actual: &str, name: &str) {
    let golden: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    common::golden::assert_golden_file(&golden, actual);
}

fn golden_of(type_name: &str, golden: &str) {
    let output = oskac(&["explain-type", type_name, FIXTURE, "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), golden);
}

#[test]
fn a_prelude_type_prints_the_documented_json() {
    golden_of("Option", "explain_type_prelude.json");
}

#[test]
fn a_std_type_prints_the_documented_json() {
    golden_of("std.sql.Db", "explain_type_std.json");
}

#[test]
fn a_user_type_prints_the_documented_json() {
    golden_of("Note", "explain_type_user.json");
}

#[test]
fn a_user_trait_names_the_types_that_implement_it() {
    golden_of("Describe", "explain_type_trait.json");
}

#[test]
fn a_user_capability_holder_names_what_it_holds() {
    golden_of("Logger", "explain_type_capability.json");
}

#[test]
fn a_toolchain_capability_and_a_ceiling_are_named() {
    let output = oskac(&["explain-type", "HostConnect", FIXTURE, "--json"]);
    let json = text(&output.stdout);
    assert!(json.contains("\"toolchain\":true"), "{json}");
    assert!(json.contains("\"ceiling\":true"), "{json}");
}

#[test]
fn trust_and_classification_flow_per_field_and_variant() {
    let json = text(&oskac(&["explain-type", "Shape", FIXTURE, "--json"]).stdout);
    assert!(json.contains("\"flow\":\"no text\""), "{json}");
    let json = text(&oskac(&["explain-type", "Note", FIXTURE, "--json"]).stdout);
    assert!(
        json.contains("{\"name\":\"body\",\"type\":\"Untrusted<String>\",\"flow\":\"untrusted\"}"),
        "{json}"
    );
    assert!(!json.contains("itself trusted"), "{json}");
    let json = text(&oskac(&["explain-type", "Option", FIXTURE, "--json"]).stdout);
    assert!(json.contains("\"depends_on\":[\"T\"]"), "{json}");
}

#[test]
fn the_text_form_prints_the_same_facts() {
    let output = oskac(&["explain-type", "Note", FIXTURE]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "explain_type_user.txt");
}

#[test]
fn a_typo_returns_the_closest_names() {
    let output = oskac(&["explain-type", "Optoin", FIXTURE, "--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert_golden(&text(&output.stdout), "explain_type_typo.json");
}

#[test]
fn a_typo_of_a_user_type_finds_it() {
    let output = oskac(&["explain-type", "Notes", FIXTURE, "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let json = text(&output.stdout);
    assert!(json.contains("\"suggestions\":[\"Note\""), "{json}");
}

#[test]
fn a_name_far_from_every_type_gives_no_suggestion() {
    let output = oskac(&["explain-type", "Zzzzzzzzzz", FIXTURE, "--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stdout).contains("\"suggestions\":[]"));
}

#[test]
fn two_runs_give_identical_bytes() {
    let args = ["explain-type", "Note", FIXTURE, "--json"];
    assert_eq!(oskac(&args).stdout, oskac(&args).stdout);
}

#[test]
fn a_toolchain_type_needs_no_program() {
    let scratch = Scratch::new("explain-type", "empty");
    let output = oskac_in(scratch.path(), &["explain-type", "Result", "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("\"origin\": \"prelude\""));
}

#[test]
fn the_command_changes_no_file() {
    let scratch = Scratch::new("explain-type", "readonly");
    let src = scratch.path().join("main.osk");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/explain_type.osk"),
        &src,
    )
    .expect("should copy the fixture");
    let listing = || {
        let mut names: Vec<_> = std::fs::read_dir(scratch.path())
            .expect("should list the directory")
            .map(|e| e.expect("entry").file_name())
            .collect();
        names.sort();
        names
    };
    let before = (listing(), std::fs::read(&src).expect("read"));
    let output = oskac_in(
        scratch.path(),
        &["explain-type", "Note", "main.osk", "--json"],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(before, (listing(), std::fs::read(&src).expect("read")));
}
