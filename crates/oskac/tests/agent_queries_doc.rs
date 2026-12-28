// SPDX-License-Identifier: Apache-2.0
//! The JSON shapes of the agent queries in `docs/checker.md` (spec #1389,
//! ticket #1410).
//!
//! Each command's example under `## Agent queries` is parsed and compared
//! with what the command prints for a real program: the same keys, in the
//! same order, at every level where both the example and the output have an
//! element to compare. A key added, dropped or moved in the command, or in
//! the page, fails here.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use common::Json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The first ```json block after the heading that starts with `heading`,
/// inside the `## Agent queries` section.
fn documented_shape(heading: &str) -> Json {
    let page = std::fs::read_to_string(root().join("docs/checker.md")).expect("docs/checker.md");
    let section = page
        .split("\n## Agent queries\n")
        .nth(1)
        .expect("docs/checker.md has an `Agent queries` section");
    let section = section.split("\n## ").next().expect("a section");
    let from = section
        .find(&format!("\n### {heading}"))
        .expect("the heading is under Agent queries");
    let rest = &section[from..];
    let rest = rest.split("\n```json\n").nth(1).expect("a json block");
    let block = rest.split("\n```").next().expect("a closed block");
    Json::parse(block)
}

fn printed(args: &[&str]) -> Json {
    printed_in(&root(), args)
}

fn printed_in(dir: &Path, args: &[&str]) -> Json {
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .env_remove("CI")
        .output()
        .expect("oskac should run");
    assert_eq!(output.status.code(), Some(0), "oskac {args:?}");
    Json::parse(&String::from_utf8(output.stdout).expect("UTF-8"))
}

fn keys(value: &Json) -> Vec<&str> {
    match value {
        Json::Obj(fields) => fields.iter().map(|(k, _)| k.as_str()).collect(),
        _ => Vec::new(),
    }
}

/// Compare the keys of `doc` and `actual`, in order, and recurse into every
/// value and the first element of every array both have.
fn same_keys(doc: &Json, actual: &Json, at: &str, problems: &mut Vec<String>) {
    match (doc, actual) {
        (Json::Obj(d), Json::Obj(a)) => {
            if keys(doc) != keys(actual) {
                problems.push(format!(
                    "{at}: documented keys {:?}, printed keys {:?}",
                    keys(doc),
                    keys(actual)
                ));
                return;
            }
            for ((key, d), (_, a)) in d.iter().zip(a) {
                same_keys(d, a, &format!("{at}.{key}"), problems);
            }
        }
        (Json::Arr(d), Json::Arr(a)) => {
            if let (Some(d), Some(a)) = (d.first(), a.first()) {
                same_keys(d, a, &format!("{at}[]"), problems);
            }
        }
        _ => {}
    }
}

fn pin(heading: &str, args: &[&str]) {
    pin_json(heading, args, &printed(args));
}

fn pin_json(heading: &str, args: &[&str], actual: &Json) {
    let doc = documented_shape(heading);
    let mut problems = Vec::new();
    same_keys(&doc, actual, "$", &mut problems);
    assert!(
        problems.is_empty(),
        "docs/checker.md `{heading}` differs from `oskac {}`:\n{}",
        args.join(" "),
        problems.join("\n")
    );
}

#[test]
fn context_shape_is_documented() {
    pin(
        "`oskac context --function",
        &[
            "context",
            "crates/oskac/tests/fixtures/context.osk",
            "--function",
            "report",
            "--json",
        ],
    );
}

#[test]
fn obligations_shape_is_documented() {
    pin(
        "`oskac obligations",
        &[
            "obligations",
            "crates/oskac/tests/fixtures/obligations.osk",
            "--json",
        ],
    );
}

#[test]
fn explain_type_shape_is_documented() {
    pin(
        "`oskac explain-type",
        &[
            "explain-type",
            "Note",
            "crates/oskac/tests/fixtures/explain_type.osk",
            "--json",
        ],
    );
}

#[test]
fn effects_shape_is_documented() {
    pin(
        "`oskac effects",
        &[
            "effects",
            "crates/oskac/tests/fixtures/context.osk",
            "--json",
        ],
    );
}

#[test]
fn verify_shape_is_documented_and_the_verdict_is_incomplete() {
    let dir = Scratch::new("oska-agent-queries-doc", "verify");
    let source = "fn double(n: Int) -> Int {\n    n + n\n}\n\ntest \"double doubles\" {\n    t.assert_eq(double(21), 42)\n}\n";
    std::fs::write(dir.path().join("prog.osk"), source).expect("write the program");
    let args = ["verify", "prog.osk", "--json"];
    let actual = printed_in(dir.path(), &args);
    // `verify` takes no base for the guard: nothing is `ok` while it is not run.
    assert_eq!(actual.get("verdict"), Some(&Json::Str("incomplete".into())));
    pin_json("`oskac verify", &args, &actual);
}

#[test]
fn the_page_documents_every_query() {
    let page = std::fs::read_to_string(root().join("docs/checker.md")).expect("docs/checker.md");
    for command in [
        "oskac context",
        "oskac obligations",
        "oskac effects",
        "oskac explain-type",
        "oskac verify",
    ] {
        assert!(
            page.contains(&format!("\n### `{command}")),
            "docs/checker.md lacks a `{command}` heading under Agent queries"
        );
    }
}
