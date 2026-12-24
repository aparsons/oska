// SPDX-License-Identifier: Apache-2.0
//! `oskac context --function` and the hole note of a `todo()` (spec
//! #1389, ticket #1404). The fixture `tests/fixtures/context.osk` has a
//! constant, a struct, a function with contracts, a function that holds
//! capabilities and has a hole, and a caller.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test context_golden` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "crates/oskac/tests/fixtures/context.osk";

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
fn context_prints_the_documented_json_of_a_function() {
    let output = oskac(&["context", FIXTURE, "--function", "report", "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "context_function.json");
}

#[test]
fn context_prints_the_same_facts_as_text_without_json() {
    let output = oskac(&["context", FIXTURE, "--function", "report"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "context_function.txt");
}

#[test]
fn two_runs_give_identical_bytes() {
    let args = ["context", FIXTURE, "--function", "report", "--json"];
    assert_eq!(oskac(&args).stdout, oskac(&args).stdout);
}

#[test]
fn an_unknown_function_names_the_closest_one() {
    let output = oskac(&["context", FIXTURE, "--function", "reprot", "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let json = text(&output.stdout);
    assert!(json.contains("\"error\":\"unknown_function\""), "{json}");
    assert!(json.contains("\"suggestion\":\"report\""), "{json}");
}

#[test]
fn context_needs_a_function() {
    let output = oskac(&["context", FIXTURE, "--json"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn context_works_on_a_package_with_an_error_and_writes_nothing() {
    let scratch = Scratch::new("context", "broken_package");
    std::fs::create_dir_all(scratch.path().join("src/util")).expect("should create src/util");
    let write = |path: &str, text: &str| {
        std::fs::write(scratch.path().join(path), text).expect("should write the file");
    };
    write(
        "oska.toml",
        "[package]\nname = \"pk\"\nversion = \"0.1.0\"\n",
    );
    write(
        "src/util/text.osk",
        "pub fn shout(n: Int) -> Int\n    requires n > 0\n{\n    n + 1\n}\n",
    );
    write(
        "src/main.osk",
        "use pkg.util.text\n\nfn main(out: Stdout) {\n    let x = text.shout(2)\n    let broken: Int = \"no\"\n}\n",
    );
    let dir = scratch.path().to_string_lossy().into_owned();
    let output = oskac(&["context", &dir, "--function", "main", "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let json = text(&output.stdout);
    assert!(json.contains("\"function\": \"pkg.main.main\""), "{json}");
    assert!(json.contains("\"errors\": 1"), "{json}");
    assert!(json.contains("{\"name\":\"x\",\"type\":\"Int\""), "{json}");
    assert!(
        json.contains("\"function\":\"pkg.util.text.shout\""),
        "{json}"
    );
    let mut names: Vec<String> = std::fs::read_dir(scratch.path())
        .expect("should list the package")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["oska.toml", "src"], "context wrote a file");
}

#[test]
fn the_hole_note_is_in_a_normal_check_and_leaves_the_exit_code_alone() {
    let json = oskac(&["check", FIXTURE, "--format=json"]);
    assert_eq!(json.status.code(), Some(0));
    assert_golden(&text(&json.stdout), "check_hole.json");
    let human = oskac(&["check", FIXTURE]);
    assert_eq!(human.status.code(), Some(0));
    assert_golden(&text(&human.stderr), "check_hole.txt");
}

#[test]
fn under_release_the_hole_is_e0293_and_has_no_note() {
    let json = oskac(&["check", FIXTURE, "--release", "--format=json"]);
    assert_eq!(json.status.code(), Some(1));
    let out = text(&json.stdout);
    assert!(out.contains("\"code\":\"E0293\""), "{out}");
    assert!(
        !out.contains("E0298") && !out.contains("\"notes\""),
        "{out}"
    );
    let human = oskac(&["check", FIXTURE, "--release"]);
    assert_golden(&text(&human.stderr), "check_hole_release.txt");
}
