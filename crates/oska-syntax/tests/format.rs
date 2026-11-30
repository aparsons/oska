// SPDX-License-Identifier: Apache-2.0
//! The canonical formatter: golden input and output pairs for each
//! construct, and the three properties over every Oska file in the
//! repository.

use oska_syntax::{format_source, lex_with_comments, module_to_tree, parse_module, FormatError};
use std::fs;
use std::path::{Path, PathBuf};

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/format_golden")
}

/// The tree of `src` with each node's span removed.
fn tree(src: &str) -> String {
    let module = parse_module(src).expect("should parse");
    module_to_tree(&module)
        .lines()
        .map(|line| {
            let mut out = String::new();
            let mut done = false;
            let mut words = line.split(' ').peekable();
            while let Some(word) = words.next() {
                let is_span = !done
                    && word.split_once("..").is_some_and(|(a, b)| {
                        !a.is_empty()
                            && !b.is_empty()
                            && a.bytes().all(|c| c.is_ascii_digit())
                            && b.bytes().all(|c| c.is_ascii_digit())
                    });
                if is_span {
                    done = true;
                    continue;
                }
                out.push_str(word);
                if words.peek().is_some() {
                    out.push(' ');
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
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
    assert!(inputs.len() >= 10, "expected a golden pair per construct");
    for input in inputs {
        let src = fs::read_to_string(&input).expect("input");
        let want_path = input.with_extension("out");
        let got = format_source(&src).unwrap_or_else(|e| panic!("{}: {e}", input.display()));
        if update {
            fs::write(&want_path, &got).expect("write golden");
        }
        let want = fs::read_to_string(&want_path).expect("expected output");
        assert_eq!(got, want, "{}", input.display());
        assert_eq!(
            format_source(&got).expect("again"),
            got,
            "twice: {}",
            input.display()
        );
        assert_eq!(tree(&got), tree(&src), "tree: {}", input.display());
        assert!(
            got.lines()
                .all(|l| l.chars().count() <= 100 || l.contains('"')),
            "{}",
            input.display()
        );
        assert!(
            !got.contains('\t') && got.lines().all(|l| l == l.trim_end()),
            "{}",
            input.display()
        );
    }
}

fn strip_comments(src: &str) -> String {
    let Ok((_, comments)) = lex_with_comments(src) else {
        return src.to_string();
    };
    let mut out = String::new();
    let mut at = 0;
    for comment in comments {
        out.push_str(&src[at..comment.span.start]);
        at = comment.span.end;
    }
    out.push_str(&src[at..]);
    out
}

fn repo_osk_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = Vec::new();
    let mut dirs = vec![root.clone()];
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
fn repo_files_format_stably_and_keep_their_tree() {
    let mut formatted = 0;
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
        // The formatter refuses comments for now, so test the code under them.
        let src = strip_comments(&src);
        match format_source(&src) {
            Err(e) => panic!("{rel}: {e}"),
            Ok(out) => {
                assert_eq!(format_source(&out).expect("again"), out, "twice: {rel}");
                assert_eq!(tree(&out), tree(&src), "tree: {rel}");
                formatted += 1;
            }
        }
    }
    assert!(formatted > 0, "no repository file formatted");
}

#[test]
fn literals_are_byte_for_byte() {
    let src = concat!(
        "fn main(){\n",
        "let a=\"http://x.test/a\\{b\\}\\n  // not a comment /* nor this */\"\n",
        "let b=sql\"SELECT '//' FROM  t   WHERE x = ?\"\n",
        "let c=\"\u{202e}bidi\u{202c} \u{0430}pple {name}\"\n",
        "let d=1_000+2\n",
        "}\n"
    );
    let out = format_source(src).expect("formats");
    for literal in [
        "\"http://x.test/a\\{b\\}\\n  // not a comment /* nor this */\"",
        "sql\"SELECT '//' FROM  t   WHERE x = ?\"",
        "\"\u{202e}bidi\u{202c} \u{0430}pple {name}\"",
    ] {
        assert!(out.contains(literal), "{literal} in {out}");
    }
}

#[test]
fn a_comment_is_refused() {
    let err = format_source("fn main() {\n    // hi\n}\n").expect_err("refused");
    assert!(matches!(err, FormatError::Comment { .. }));
    assert!(format_source("fn main() { let s = \"// not one\" }\n").is_ok());
}

#[test]
fn a_syntax_error_is_refused() {
    assert!(matches!(
        format_source("fn main( {\n"),
        Err(FormatError::Syntax(_))
    ));
}

#[test]
fn an_empty_module_stays_empty() {
    assert_eq!(format_source("\n\n").expect("formats"), "");
}
