// SPDX-License-Identifier: Apache-2.0
//! Item-level parser recovery (spec #1222, ticket #1229, ADR 0066): the
//! lexer emits an error token instead of stopping, and the parser skips a
//! broken item to the next top-level item at a line start and records one
//! error node for it. `oskac check` lists the syntax error of every broken
//! item of a file, and of every file of a package.
//!
//! Seams: golden broken files through the parser, and `oskac check`
//! golden files. To regenerate the golden file after an intended change,
//! run `UPDATE_GOLDEN=1 cargo test -p oskac --test recovery_items` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::portable::{literal_path, output_of};
use oska_syntax::ast::{Item, ItemKind};
use oska_syntax::{parse_module_result, ParseResult};

const PACKAGE: &str = "crates/oskac/tests/fixtures/recovery_items/pkg";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

/// The names of the functions in the tree, in order, with `?` for an error node.
fn shape(result: &ParseResult) -> Vec<String> {
    result
        .module
        .items
        .iter()
        .map(|item| match &item.kind {
            ItemKind::Fn(decl) => decl.name.name.clone(),
            ItemKind::Error => "?".to_string(),
            other => format!("{other:?}").chars().take(12).collect(),
        })
        .collect()
}

/// What every parse of any text must hold: each error and each error node
/// lies inside the text, and the error count is bounded.
fn assert_sane(src: &str, result: &ParseResult) {
    assert!(result.errors.len() <= 100, "{} errors", result.errors.len());
    for error in &result.errors {
        assert!(
            error.span.start <= error.span.end && error.span.end <= src.len(),
            "error span {:?} outside {} bytes",
            error.span,
            src.len()
        );
    }
    for span in result.module.error_node_spans() {
        assert!(
            span.start < span.end && span.end <= src.len(),
            "error node span {span:?} outside {} bytes",
            src.len()
        );
    }
    if !result.errors.is_empty() {
        assert!(
            result.module.has_error_node(),
            "an error without an error node"
        );
    }
}

const THREE_BROKEN: &str = "\
fn first() -> Int {
    1
}

fn $stray() -> Int {
    1
}

fn second() -> Int {
    2
}

fn half(x: Int) -> ; {
    x
}

fn third() -> Int {
    3
}

fn open() -> \"never closed
{
    1
}

fn last() -> Int {
    4
}
";

#[test]
fn three_broken_items_report_three_errors_and_the_intact_items_still_parse() {
    let result = parse_module_result(THREE_BROKEN);
    assert_sane(THREE_BROKEN, &result);
    let codes: Vec<&str> = result.errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, vec!["E0001", "E0005", "E0002"]);
    assert_eq!(
        shape(&result),
        vec!["first", "?", "second", "?", "third", "?", "last"]
    );
    assert_eq!(result.module.error_node_spans().len(), 3);
}

#[test]
fn each_error_node_covers_its_broken_item_and_no_intact_one() {
    let result = parse_module_result(THREE_BROKEN);
    let text_of = |item: &Item| THREE_BROKEN[item.span.start..item.span.end].to_string();
    let nodes: Vec<String> = result
        .module
        .items
        .iter()
        .filter(|item| item.kind == ItemKind::Error)
        .map(text_of)
        .collect();
    assert_eq!(
        nodes,
        vec![
            "fn $stray() -> Int {\n    1\n}",
            "fn half(x: Int) -> ; {\n    x\n}",
            "fn open() -> \"never closed\n{\n    1\n}",
        ]
    );
}

#[test]
fn the_items_before_the_first_damage_parse_to_the_same_tree_as_unbroken() {
    let intact = "fn first() -> Int {\n    1\n}\n\nfn second() -> Int {\n    2\n}\n";
    let broken = format!("{intact}\nfn bad( {{\n    $\n}}\n\nfn after() -> Int {{\n    3\n}}\n");
    let whole = parse_module_result(intact);
    assert!(whole.errors.is_empty());
    let result = parse_module_result(&broken);
    assert_sane(&broken, &result);
    assert_eq!(
        result.module.items[..whole.module.items.len()],
        whole.module.items[..]
    );
    assert_eq!(shape(&result), vec!["first", "second", "?", "after"]);
}

#[test]
fn a_broken_item_whose_brackets_are_open_does_not_swallow_the_next_item() {
    let src = "fn bad( {\n    1\n}\n\nfn next() -> Int {\n    2\n}\n\nstruct S {\n    a: Int,\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].code, "E0101");
    assert_eq!(shape(&result)[..2], ["?", "next"]);
    assert_eq!(result.module.items.len(), 3);
}

#[test]
fn a_file_of_only_stray_tokens_terminates_with_bounded_errors() {
    for src in [
        "$ $ $ $ $",
        "$\n$\n$\n",
        ") ) } } ] ]",
        "\"",
        "\"unterminated",
        "fn fn fn fn",
        "{ { { {",
        "} } } }",
        "# # # #",
        "pub pub pub",
        "\\ \\ \\ \\",
    ] {
        let result = parse_module_result(src);
        assert_sane(src, &result);
        assert!(!result.errors.is_empty(), "no error for {src:?}");
    }
    let flood = "$ ".repeat(50_000);
    let result = parse_module_result(&flood);
    assert_sane(&flood, &result);
    assert_eq!(result.errors.len(), 100);
}

#[test]
fn an_unterminated_string_ends_at_its_line_and_the_next_items_parse() {
    let src = "fn a() -> Text {\n    \"open\n}\n\nfn b() -> Int {\n    1\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.errors[0].code, "E0002");
    // A break inside a body is a broken statement (#1232): the item stays.
    assert_eq!(shape(&result), vec!["a", "b"]);
    assert_eq!(result.module.error_node_spans().len(), 1);
}

#[test]
fn a_bad_escape_does_not_open_a_second_string() {
    let src = "fn a() -> Text {\n    \"bad \\q escape\"\n}\n\nfn b() -> Int {\n    1\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    let codes: Vec<&str> = result.errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, vec!["E0003"]);
    // A break inside a body is a broken statement (#1232): the item stays.
    assert_eq!(shape(&result), vec!["a", "b"]);
    assert_eq!(result.module.error_node_spans().len(), 1);
}

#[test]
fn unsafe_is_an_error_for_its_item_only() {
    let src = "fn a() -> Int {\n    unsafe\n}\n\nfn b() -> Int {\n    1\n}\n";
    let result = parse_module_result(src);
    assert_sane(src, &result);
    let codes: Vec<&str> = result.errors.iter().map(|e| e.code).collect();
    assert_eq!(codes, vec!["E0133"]);
    // A break inside a body is a broken statement (#1232): the item stays.
    assert_eq!(shape(&result), vec!["a", "b"]);
    assert_eq!(result.module.error_node_spans().len(), 1);
}

/// Every `examples/*.osk`, broken in turn by cutting at each line and by
/// a stray token at the start of each line: the parser terminates, the
/// spans lie inside the text, and the items that end before the damage
/// parse to the same tree as in the unbroken file.
#[test]
fn broken_copies_of_the_examples_keep_the_items_before_the_damage() {
    let dir = repo_root().join("examples");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("the examples directory")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "osk"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for path in files {
        let original = std::fs::read_to_string(&path).expect("an example");
        let whole = parse_module_result(&original);
        if !whole.errors.is_empty() {
            continue;
        }
        let mut line_starts = vec![0];
        line_starts.extend(original.match_indices('\n').map(|(at, _)| at + 1));
        for &at in &line_starts {
            let copies = [original[..at].to_string(), {
                let mut copy = original.clone();
                copy.insert_str(at, "$ ");
                copy
            }];
            for copy in copies {
                let result = parse_module_result(&copy);
                assert_sane(&copy, &result);
                let intact = whole
                    .module
                    .items
                    .iter()
                    .take_while(|item| item.span.end < at)
                    .count();
                assert_eq!(
                    result.module.items[..intact.min(result.module.items.len())],
                    whole.module.items[..intact.min(result.module.items.len())],
                    "{} broken at byte {at}",
                    path.display()
                );
                assert!(result.module.items.len() >= intact, "{}", path.display());
            }
        }
    }
}

fn transcript(args: &[&str]) -> String {
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(args)
            .current_dir(repo_root()),
    );
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    )
}

#[test]
fn check_lists_every_syntax_error_of_a_package_with_errors_in_two_files() {
    let actual = transcript(&["check", PACKAGE]);
    common::golden::assert_golden_file(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/recovery_items_check.txt"),
        &actual,
    );
}

#[test]
fn check_lists_every_syntax_error_of_one_file() {
    let file = format!("{PACKAGE}/src/main.osk");
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["check", &file, "--format=json"])
            .current_dir(repo_root()),
    );
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(text.matches("\"code\":\"E0005\"").count(), 1, "{text}");
    assert_eq!(text.matches("\"code\":\"E0101\"").count(), 1, "{text}");
}
