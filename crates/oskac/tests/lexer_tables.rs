// SPDX-License-Identifier: Apache-2.0
//! `oskac lex --tables` and the freshness check of the editor tables
//! (spec #1223, ticket #1236).
//!
//! The command prints the lexer's keyword, operator and literal tables. The
//! committed copies in `editors/tables/` must equal what the generator
//! script makes from a fresh run.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::Json;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn oskac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .output()
        .expect("oskac should run")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The generator in `--check` mode, with `oskac_path` as the lexer.
fn freshness(oskac_path: &Path) -> Output {
    Command::new("python3")
        .arg(repo_root().join("editors/generate-tables.py"))
        .arg("--check")
        .arg("--oskac")
        .arg(oskac_path)
        .output()
        .expect("python3 should run")
}

/// The generator in `--check` mode, reading the lexer's tables from `file`.
fn freshness_of(file: &Path) -> Output {
    Command::new("python3")
        .arg(repo_root().join("editors/generate-tables.py"))
        .arg("--check")
        .arg("--from")
        .arg(file)
        .output()
        .expect("python3 should run")
}

fn strings(json: &Json) -> Vec<String> {
    let Json::Arr(items) = json else {
        panic!("expected an array, got {json:?}");
    };
    items
        .iter()
        .map(|item| match item {
            Json::Str(text) => text.clone(),
            other => panic!("expected a string, got {other:?}"),
        })
        .collect()
}

#[test]
fn the_command_prints_every_keyword_and_operator_the_lexer_knows() {
    let out = oskac(&["lex", "--tables"]);
    assert!(out.status.success());
    let tables = Json::parse(&String::from_utf8(out.stdout).expect("UTF-8"));
    let keywords = strings(tables.get("keywords").expect("keywords"));
    let constants = strings(tables.get("constants").expect("constants"));
    for keyword in oska_syntax::Keyword::ALL {
        let word = keyword.text().to_string();
        assert!(
            keywords.contains(&word) || constants.contains(&word),
            "{word} is missing"
        );
    }
    let mut punctuation = Vec::new();
    for section in ["operators", "delimiters", "separators"] {
        punctuation.extend(strings(tables.get(section).expect(section)));
    }
    for punct in oska_syntax::Punct::ALL {
        assert!(punctuation.contains(&punct.text().to_string()), "{punct:?}");
    }
    assert_eq!(
        keywords.len() + constants.len(),
        oska_syntax::Keyword::ALL.len()
    );
    assert_eq!(punctuation.len(), oska_syntax::Punct::ALL.len());
}

#[test]
fn every_word_of_the_keyword_table_lexes_as_a_keyword() {
    // The table is the lexer's own, not a copy: lex each word back.
    let out = oskac(&["lex", "--tables"]);
    let tables = Json::parse(&String::from_utf8(out.stdout).expect("UTF-8"));
    for word in strings(tables.get("keywords").expect("keywords")) {
        assert!(oska_syntax::is_keyword(&word), "{word}");
    }
}

#[test]
fn the_command_reads_no_file_and_writes_none() {
    // Run in an empty directory with no read access to anything named: the
    // command takes no operand and leaves the directory empty.
    let dir = std::env::temp_dir().join(format!("oska-lexer-tables-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["lex", "--tables"])
        .current_dir(&dir)
        .output()
        .expect("oskac should run");
    assert!(out.status.success());
    let entries = std::fs::read_dir(&dir).expect("read dir").count();
    std::fs::remove_dir_all(&dir).expect("cleanup");
    assert_eq!(entries, 0, "the command wrote a file");
}

#[test]
fn a_file_operand_with_tables_is_a_usage_error() {
    let out = oskac(&["lex", "--tables", "x.osk"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn the_committed_tables_are_fresh() {
    let out = freshness(Path::new(env!("CARGO_BIN_EXE_oskac")));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_keyword_added_to_the_lexer_makes_the_freshness_check_fail() {
    // The tables as the lexer would print them after a keyword is added: the
    // real ones plus one new keyword. A file stands in for the `oskac` run, so
    // the test needs no executable script (Windows has none).
    let real = oskac(&["lex", "--tables"]);
    let printed = String::from_utf8(real.stdout).expect("UTF-8").replacen(
        "\"keywords\": [",
        "\"keywords\": [\"defer\", ",
        1,
    );
    let dir = std::env::temp_dir().join(format!("oska-fake-lexer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let tables = dir.join("tables.json");
    std::fs::write(&tables, printed).expect("write tables");
    let out = freshness_of(&tables);
    std::fs::remove_dir_all(&dir).expect("cleanup");
    assert!(!out.status.success(), "a stale table passed the check");
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(message.contains("stale"), "{message}");
}
