// SPDX-License-Identifier: Apache-2.0
//! `oskac obligations` on untrusted values, places that need a lowered
//! classification, and the `requires` a call must meet (spec #1389, ticket
//! #1407): a golden of the JSON and the text on
//! `tests/fixtures/obligations_trust.osk`.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test obligations_trust_golden`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "crates/oskac/tests/fixtures/obligations_trust.osk";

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
fn trust_obligations_print_the_documented_json() {
    let output = oskac(&["obligations", FIXTURE, "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "obligations_trust.json");
}

#[test]
fn trust_obligations_print_the_same_facts_as_text() {
    let output = oskac(&["obligations", FIXTURE]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "obligations_trust.txt");
}

#[test]
fn a_declassify_obligation_needs_a_person_and_is_never_a_repair() {
    let json = text(&oskac(&["obligations", FIXTURE, "--json"]).stdout);
    let entries: Vec<&str> = json
        .lines()
        .filter(|l| l.trim_start().starts_with("{\"kind\""))
        .collect();
    let declassify: Vec<&&str> = entries
        .iter()
        .filter(|l| l.contains("\"kind\":\"needs_declassify\""))
        .collect();
    assert_eq!(declassify.len(), 1, "{json}");
    for entry in &entries {
        assert!(!entry.contains("assume_trusted"), "{entry}");
        assert!(!entry.contains("Declassify"), "{entry}");
    }
    assert!(declassify[0].contains("\"needs_human\":true"), "{json}");
    for entry in entries.iter().filter(|l| !l.contains("needs_declassify")) {
        assert!(entry.contains("\"needs_human\":false"), "{entry}");
    }
}

#[test]
fn an_untrusted_value_is_listed_without_a_validator_while_std_validate_is_missing() {
    let json = text(&oskac(&["obligations", FIXTURE, "--json"]).stdout);
    assert!(json.contains("\"kind\":\"untrusted_value\""), "{json}");
    assert!(
        json.contains("no `std.validate` validator exists yet"),
        "{json}"
    );
}

#[test]
fn each_requires_a_call_must_meet_is_listed_apart_from_the_obligations() {
    let json = text(&oskac(&["obligations", FIXTURE, "--json"]).stdout);
    assert!(json.contains("\"count\":2,"), "{json}");
    assert!(
        json.contains("\"callee\":\"step\",\"requires\":\"requires n > 0\""),
        "{json}"
    );
}
