// SPDX-License-Identifier: Apache-2.0
//! The formatter and comments: golden pairs for each position a comment can
//! take, the positions it refuses, and three properties over every Oska file
//! in the repository: formatting twice gives the same text, the tree does
//! not change, and the comments come out in order, each once.

#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_syntax::{format_source, lex_with_comments, module_to_tree, parse_module, FormatError};
use std::fs;
use std::path::{Path, PathBuf};

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/format_comments_golden")
}

/// The tree of `src` with each node's span removed.
fn tree(src: &str) -> String {
    let module = parse_module(src).expect("should parse");
    module_to_tree(&module)
        .lines()
        .map(|line| {
            let mut done = false;
            line.split(' ')
                .filter(|word| {
                    let is_span = !done
                        && word.split_once("..").is_some_and(|(a, b)| {
                            !a.is_empty()
                                && !b.is_empty()
                                && a.bytes().all(|c| c.is_ascii_digit())
                                && b.bytes().all(|c| c.is_ascii_digit())
                        });
                    done |= is_span;
                    !is_span
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Each comment of `src`, in order, without trailing whitespace.
fn comments(src: &str) -> Vec<String> {
    let (_, found) = lex_with_comments(src).expect("lexes");
    found
        .iter()
        .map(|c| c.text(src).trim_end().to_string())
        .collect()
}

fn check_properties(label: &str, src: &str, out: &str) {
    assert_eq!(
        format_source(out).expect("formats again"),
        out,
        "twice: {label}"
    );
    assert_eq!(tree(out), tree(src), "tree: {label}");
    assert_eq!(comments(out), comments(src), "comments: {label}");
    assert!(
        out.lines().all(|l| l == l.trim_end()) && !out.contains('\t'),
        "whitespace: {label}"
    );
}

#[test]
fn golden_pairs() {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut inputs: Vec<PathBuf> = fs::read_dir(golden_dir())
        .expect("golden directory")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "in"))
        .collect();
    inputs.sort();
    assert!(inputs.len() >= 6, "a golden pair per comment position");
    for input in inputs {
        let src = fs::read_to_string(&input).expect("input");
        let want_path = input.with_extension("out");
        let got = format_source(&src).unwrap_or_else(|e| panic!("{}: {e}", input.display()));
        if update {
            fs::write(&want_path, &got).expect("write golden");
        }
        let want = fs::read_to_string(&want_path).expect("expected output");
        assert_eq!(got, want, "{}", input.display());
        check_properties(&input.display().to_string(), &src, &got);
    }
}

/// A comment in each position the formatter will not move, and the line it
/// is on.
#[test]
fn unplaceable_positions_are_refused() {
    let cases: &[(&str, &str, usize)] = &[
        (
            "after a binary operator",
            "fn main() {\n    let x = 1 + // why\n        2\n}\n",
            2,
        ),
        (
            "after `=`",
            "fn main() {\n    let x = // why\n        2\n}\n",
            2,
        ),
        (
            "own line after `=`",
            "fn main() {\n    let x =\n        // why\n        2\n}\n",
            3,
        ),
        (
            "above else",
            "fn main() {\n    if a {\n        b()\n    }\n    // why\n    else {\n        c()\n    }\n}\n",
            5,
        ),
        (
            "between else and its block",
            "fn main() {\n    if a {\n        b()\n    } else // why\n    {\n        c()\n    }\n}\n",
            4,
        ),
        (
            "above requires",
            "fn f(a: Int) -> Int\n    // why\n    requires a > 0\n{\n    a\n}\n",
            2,
        ),
        (
            "empty call",
            "fn main() {\n    f(\n        // why\n    )\n}\n",
            3,
        ),
        (
            "empty list",
            "fn main() {\n    let x = [\n        // why\n    ]\n}\n",
            3,
        ),
        (
            "type arguments",
            "fn f(a: List<\n    // why\n    Int>) {}\n",
            2,
        ),
        (
            "generic parameters",
            "fn f<\n    // why\n    T>(a: T) {}\n",
            2,
        ),
        (
            "after the opener of a call",
            "fn main() {\n    f( // why\n        a,\n    )\n}\n",
            2,
        ),
        (
            "between a header and its body",
            "fn main() // why\n{\n}\n",
            1,
        ),
        (
            "between an attribute and its item",
            "#[integration]\n// why\ntest \"t\" {}\n",
            2,
        ),
        (
            "in an empty match",
            "fn main() {\n    match a {\n        // why\n    }\n}\n",
            3,
        ),
        (
            "in a constructor pattern",
            "fn main() {\n    match a {\n        P(x, // why\n          y) => 1\n    }\n}\n",
            3,
        ),
        (
            "between hugged arguments",
            "fn main() {\n    run(a, // why\n        |x| {\n            x\n        })\n}\n",
            2,
        ),
    ];
    for (name, src, line) in cases {
        parse_module(src).unwrap_or_else(|e| panic!("{name}: does not parse: {e}"));
        match format_source(src) {
            Err(FormatError::Comment { line: got, .. }) => {
                assert_eq!(got, *line, "{name}: line");
            }
            other => panic!("{name}: expected a refusal, got {other:?}"),
        }
    }
}

#[test]
fn a_refusal_names_the_line_in_its_message() {
    let err =
        format_source("fn main() {\n    let x = // why\n        2\n}\n").expect_err("refused");
    assert!(err.to_string().starts_with("line 2:"), "{err}");
}

#[test]
fn comment_markers_in_literals_are_not_comments() {
    let src = "fn main() {\n    let a = \"// x\"\n    let b = sql\"/* y */ // z\"\n}\n";
    let out = format_source(src).expect("formats");
    assert_eq!(out, src);
    assert!(comments(&out).is_empty());
}

#[test]
fn a_trailing_comment_does_not_count_toward_the_width() {
    let src = "fn main() {\n    let a = f(one, two, three) // a comment that is much longer than the hundred columns allowed for code, so it must not break the call\n}\n";
    let out = format_source(src).expect("formats");
    assert_eq!(out, src);
}

#[test]
fn a_comment_forces_the_break_after_it() {
    let src = "fn main() {\n    f(a, // first\n      b)\n}\n";
    let out = format_source(src).expect("formats");
    assert_eq!(
        out,
        "fn main() {\n    f(\n        a, // first\n        b,\n    )\n}\n"
    );
}

fn repo_osk_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = Vec::new();
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if name != "target" && name != ".git" && name != "node_modules" {
                    dirs.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "osk") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn repo_files_keep_every_comment_and_format_stably() {
    let mut formatted = 0;
    let mut with_comments = 0;
    for path in repo_osk_files() {
        let rel = path.to_string_lossy().to_string();
        if rel.ends_with("prelude.osk") || rel.contains("/std/") {
            continue;
        }
        let Ok(src) = fs::read_to_string(&path) else {
            continue;
        };
        if parse_module(&src).is_err() {
            continue;
        }
        match format_source(&src) {
            Err(e) => panic!("{rel}: {e}"),
            Ok(out) => {
                check_properties(&rel, &src, &out);
                formatted += 1;
                if !comments(&src).is_empty() {
                    with_comments += 1;
                }
            }
        }
    }
    assert!(formatted > 0, "no repository file formatted");
    assert!(with_comments > 0, "no repository file with a comment");
}
