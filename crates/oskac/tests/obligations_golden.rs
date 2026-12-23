// SPDX-License-Identifier: Apache-2.0
//! `oskac obligations` (spec #1389, ticket #1406): a golden of its JSON on
//! `tests/fixtures/obligations.osk`, and a table of programs that checks
//! the list is empty exactly when `oskac check --release` passes.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test obligations_golden` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FIXTURE: &str = "crates/oskac/tests/fixtures/obligations.osk";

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
fn obligations_print_the_documented_json() {
    let output = oskac(&["obligations", FIXTURE, "--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "obligations.json");
}

#[test]
fn obligations_print_the_same_facts_as_text_without_json() {
    let output = oskac(&["obligations", FIXTURE]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_golden(&text(&output.stdout), "obligations.txt");
}

#[test]
fn two_runs_give_identical_bytes() {
    let args = ["obligations", FIXTURE, "--json"];
    assert_eq!(oskac(&args).stdout, oskac(&args).stdout);
}

#[test]
fn every_entry_has_a_kind_a_span_and_a_next_step() {
    let json = text(&oskac(&["obligations", FIXTURE, "--json"]).stdout);
    let entries: Vec<&str> = json
        .lines()
        .filter(|l| l.trim_start().starts_with("{\"kind\""))
        .collect();
    assert_eq!(entries.len(), 4, "{json}");
    for entry in entries {
        assert!(entry.contains("\"span\":{\"start\":"), "{entry}");
        assert!(entry.contains("\"next_step\":\""), "{entry}");
        assert!(!entry.contains("assume_trusted"), "{entry}");
        assert!(!entry.contains("Declassify"), "{entry}");
    }
}

/// Programs, and whether `check --release` passes on each.
const TABLE: [(&str, &str, bool); 15] = [
    ("clean", "fn main(out: Stdout) -> Result<(), IoError> {\n    out.println(\"hi\")\n}\n", true),
    ("empty main", "fn main() {\n}\n", true),
    ("todo", "fn f() -> Int {\n    todo()\n}\nfn main() {\n    let a = f()\n}\n", false),
    (
        "unused capability",
        "fn main(out: Stdout, read: FsRead) -> Result<(), IoError> {\n    out.println(\"hi\")\n}\n",
        false,
    ),
    (
        "missing match arm",
        "fn f(o: Option<Int>) -> Int {\n    match o {\n        Some(n) => n\n    }\n}\nfn main() {\n    let a = f(None)\n}\n",
        false,
    ),
    (
        "all arms",
        "fn f(o: Option<Int>) -> Int {\n    match o {\n        Some(n) => n\n        None => 0\n    }\n}\nfn main() {\n    let a = f(None)\n}\n",
        true,
    ),
    ("dbg", "fn main() {\n    let a = dbg(1)\n}\n", false),
    (
        "unused capability field",
        "cap struct Holder {\n    read: FsRead\n}\nfn main(out: Stdout) -> Result<(), IoError> {\n    out.println(\"hi\")\n}\n",
        false,
    ),
    (
        "untrusted value",
        "fn keep(s: String) -> Int {\n    s.len()\n}\nfn main(read: FsRead) -> Result<(), IoError> {\n    let raw = read.restrict_to_file(\"a\").read_to_string()?\n    let n = keep(raw)\n}\n",
        false,
    ),
    (
        "classified value",
        "fn show(s: String) -> Int {\n    s.len()\n}\nfn main() {\n    let c: Classified<String, Internal> = \"x\"\n    let n = show(c)\n}\n",
        false,
    ),
    (
        "sink ceiling",
        "fn main(out: Stdout) -> Result<(), IoError> {\n    let c: Classified<String, Internal> = \"x\"\n    out.println(c)\n}\n",
        false,
    ),
    (
        "requires met at run time",
        "fn step(n: Int) -> Int\n    requires n > 0\n{\n    n\n}\nfn main() {\n    let a = step(1)\n}\n",
        true,
    ),
    (
        "requires and todo",
        "fn step(n: Int) -> Int\n    requires n > 0\n{\n    todo()\n}\nfn main() {\n    let a = step(1)\n}\n",
        false,
    ),
    ("type error", "fn main() {\n    let a: Int = \"no\"\n}\n", false),
    (
        "several",
        "fn f(read: FsRead) -> Int {\n    todo()\n}\nfn main(out: Stdout, read: FsRead) {\n    let a = f(read)\n}\n",
        false,
    ),
];

#[test]
fn the_list_is_empty_exactly_when_check_release_passes() {
    let scratch = Scratch::new("obligations", "table");
    for (index, (label, source, passes)) in TABLE.iter().enumerate() {
        let file = scratch.path().join(format!("p{index}.osk"));
        std::fs::write(&file, source).expect("should write the program");
        let file = file.to_string_lossy().into_owned();
        let check = oskac(&["check", &file, "--release"]);
        assert_eq!(
            check.status.success(),
            *passes,
            "{label}: check --release\n{}",
            text(&check.stderr)
        );
        let json = text(&oskac(&["obligations", &file, "--json"]).stdout);
        assert_eq!(
            json.contains("\"count\":0,"),
            *passes,
            "{label}: obligations\n{json}"
        );
        assert_eq!(
            json.contains("\"obligations\":[]"),
            *passes,
            "{label}: obligations\n{json}"
        );
    }
}
