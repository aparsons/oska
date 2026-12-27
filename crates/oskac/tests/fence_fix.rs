// SPDX-License-Identifier: Apache-2.0
//! A module wrapped in one Markdown fence (spec #446, ticket #449).
//!
//! A model often wraps its code in a fence. The checker still refuses it
//! with `E0001` on the first backtick, so the verdict is about exactly the
//! bytes that would run, but when the module starts with an opening fence
//! line and ends with its closing fence line, that `E0001` has a
//! `machine` fix that removes both lines. A backtick anywhere else gets
//! the plain `E0001`, with no fix.
//!
//! Each case writes `app.osk` into a scratch directory and runs the real
//! `oskac check` and `oskac fix` there, as an embedder or an agent does.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::Path;
use std::process::{Command, Output};

use common::portable::Scratch;
use common::Json;

/// The unfenced module the fence cases wrap: it checks with no diagnostic.
const UNFENCED: &str = "fn main() {\n    let x = 1\n}\n";

fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

/// What `oskac check app.osk --format=json` says of `source`: the exit
/// code and stdout.
fn check_json(dir: &Path, source: &str) -> (Option<i32>, String) {
    std::fs::write(dir.join("app.osk"), source).expect("should write app.osk");
    let output = oskac(dir, &["check", "app.osk", "--format=json"]);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8");
    (output.status.code(), stdout)
}

/// The one diagnostic `oskac check` reports on `source`, as JSON.
fn only_diagnostic(dir: &Path, source: &str) -> Json {
    let (_, stdout) = check_json(dir, source);
    match Json::parse(&stdout).get("diagnostics") {
        Some(Json::Arr(list)) if list.len() == 1 => list[0].clone(),
        other => panic!("one diagnostic expected: {other:?}"),
    }
}

/// Assert that `fenced` reports `E0001` with a `machine` fix, that
/// `oskac fix` turns it into exactly `unfenced`, and that the result
/// checks as `unfenced` does.
fn assert_fence_removed(name: &str, fenced: &str, unfenced: &str) {
    let dir = Scratch::new("fence_fix", name);
    let diagnostic = only_diagnostic(&dir, fenced);
    assert_eq!(diagnostic.get("code"), Some(&Json::Str("E0001".into())));
    let applicability = diagnostic
        .get("fix")
        .and_then(|fix| fix.get("applicability"))
        .cloned();
    assert_eq!(
        applicability,
        Some(Json::Str("machine".into())),
        "{name}: {diagnostic:?}"
    );
    std::fs::write(dir.join("app.osk"), fenced).expect("should write app.osk");
    let fix = oskac(&dir, &["fix", "app.osk"]);
    assert!(fix.status.success(), "{name}: oskac fix: {fix:?}");
    let after = std::fs::read_to_string(dir.join("app.osk")).expect("should read app.osk");
    assert_eq!(after, unfenced, "{name}");
    assert_eq!(
        check_json(&dir, &after),
        check_json(&dir, unfenced),
        "{name}"
    );
}

#[test]
fn a_fence_with_an_info_string_is_removed_by_its_machine_fix() {
    let fenced = format!("```oska\n{UNFENCED}```\n");
    assert_fence_removed("info", &fenced, UNFENCED);
}

#[test]
fn a_fence_with_no_info_string_is_removed_by_its_machine_fix() {
    let fenced = format!("````\n{UNFENCED}````\n");
    assert_fence_removed("bare", &fenced, UNFENCED);
}

#[test]
fn a_fence_with_windows_line_endings_is_removed_by_its_machine_fix() {
    let unfenced = UNFENCED.replace('\n', "\r\n");
    let with_info = format!("```oska\r\n{unfenced}```\r\n");
    assert_fence_removed("crlf_info", &with_info, &unfenced);
    let bare = format!("```\r\n{unfenced}```\r\n");
    assert_fence_removed("crlf_bare", &bare, &unfenced);
}

/// Every diagnostic code `oskac check` reports on `source`, in order, and
/// the fix of the first `E0001`. Item-level recovery (#1229) lists every
/// syntax error: the closing fence of a source with text after it is a
/// second `E0001`, and text before the fence is a parse error that comes
/// first. No `E0001` after the first has a fix.
fn codes_and_fix(name: &str, source: &str) -> (Vec<String>, Option<Json>) {
    let dir = Scratch::new("fence_fix", name);
    let (_, stdout) = check_json(&dir, source);
    let Some(Json::Arr(list)) = Json::parse(&stdout).get("diagnostics").cloned() else {
        panic!("{name}: diagnostics expected");
    };
    let e0001 = Json::Str("E0001".into());
    let codes = list
        .iter()
        .map(|d| match d.get("code") {
            Some(Json::Str(code)) => code.clone(),
            other => panic!("{name}: a code expected: {other:?}"),
        })
        .collect();
    let fences: Vec<&Json> = list
        .iter()
        .filter(|d| d.get("code") == Some(&e0001))
        .collect();
    assert!(!fences.is_empty(), "{name}: an E0001 expected: {list:?}");
    for later in &fences[1..] {
        assert_eq!(later.get("fix"), None, "{name}");
    }
    (codes, fences[0].get("fix").cloned())
}

/// Assert that `source` reports exactly the codes `expected`, in order, and
/// that its first `E0001` has no fix.
fn assert_no_fix(name: &str, source: &str, expected: &[&str]) {
    let (codes, fix) = codes_and_fix(name, source);
    assert_eq!(codes, expected, "{name}");
    assert_eq!(fix, None, "{name}");
}

#[test]
fn a_backtick_that_is_not_a_whole_module_fence_gets_no_fix() {
    const E: &str = "E0001";
    let cases = [
        (
            "stray",
            "fn main() {\n    let x = `1`\n}\n".to_string(),
            vec![E, E],
        ),
        ("unclosed", format!("```oska\n{UNFENCED}"), vec![E]),
        (
            "short_close",
            format!("````oska\n{UNFENCED}```\n"),
            vec![E, E],
        ),
        (
            "text_after",
            format!("```oska\n{UNFENCED}```\nRun it with oskac.\n"),
            vec![E, E],
        ),
        (
            "text_before",
            format!("Here it is:\n```oska\n{UNFENCED}```\n"),
            vec!["E0107", E, E],
        ),
        (
            "closed_inside",
            format!("```oska\n{UNFENCED}```\n{UNFENCED}```\n"),
            // The second copy of the program is intact, and its names
            // clash with the first (E0202): a type error outside every
            // error node is listed too (#1230).
            vec![E, E, "E0202", E],
        ),
        (
            "backtick_in_info",
            format!("```os`ka\n{UNFENCED}```\n"),
            vec![E, E, E],
        ),
        ("two_backticks", format!("``\n{UNFENCED}``\n"), vec![E, E]),
        ("one_line", "```oska```\n".to_string(), vec![E, E]),
    ];
    for (name, source, codes) in cases {
        assert_no_fix(name, &source, &codes);
    }
}

#[test]
fn a_fence_that_does_not_start_the_module_gets_no_fix() {
    const E: &str = "E0001";
    let cases = [
        (
            "bom",
            format!("\u{feff}```oska\n{UNFENCED}```\n"),
            vec![E, E, E],
        ),
        (
            "blank_line",
            format!("\n```oska\n{UNFENCED}```\n"),
            vec![E, E],
        ),
    ];
    for (name, source, codes) in cases {
        assert_no_fix(name, &source, &codes);
    }
}
