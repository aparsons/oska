// SPDX-License-Identifier: Apache-2.0
//! Fixed-size arrays, the tracer bullet (spec #1255, ticket #1291, ADR
//! 0071): `Array<T, N>` with an integer length, an array literal, `len`,
//! `at` and `set`, run in the interpreter.
//!
//! Golden files are in `tests/golden/arrays/`. To regenerate them after an
//! intended change, run `UPDATE_GOLDEN=1 cargo test -p oskac --test arrays`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::PathBuf;

use common::golden::assert_golden_file;
use common::portable::{output_with_input, Scratch};
use common::run_limits::{oskac_in, program, transcript};

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/arrays")
        .join(name)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

/// A scratch program and the transcript of `oskac check main.osk` on it.
fn check_transcript(name: &str, src: &str) -> (String, bool) {
    let dir = program(name, src);
    let ok = oskac_in(&dir, &["check", "main.osk"]).status.success();
    (transcript(&dir, &["check", "main.osk"]), ok)
}

const WRONG_LENGTH: &str = r#"fn main(io: Stdout) {
    let key: Array<U8, 4> = [1, 2, 3, 4]
    let short: Array<U8, 3> = key
    let n = short.len()
    let _ = io.println("{n}")
}
"#;

const WRONG_LENGTH_LITERAL: &str = r#"fn main(io: Stdout) {
    let key: Array<U8, 4> = [1, 2, 3]
    let n = key.len()
    let _ = io.println("{n}")
}
"#;

const CONSTANT_INDEX: &str = r#"fn main(io: Stdout) {
    let a: Array<Int, 3> = [10, 20, 30]
    let x = a.at(3)
    let _ = io.println("{x}")
}
"#;

const RUNTIME_INDEX: &str = r#"fn main(io: Stdout) {
    let a: Array<Int, 3> = [10, 20, 30]
    var i = 0
    while i < 4 {
        let x = a.at(i)
        let _ = io.println("{x}")
        i = i + 1
    }
}
"#;

const VALUE_SEMANTICS: &str = r#"fn main(io: Stdout) {
    var a: Array<Int, 3> = [1, 2, 3]
    let copy = a
    a.set(0, 99)
    let first = a.at(0)
    let old = copy.at(0)
    let n = copy.len()
    let _ = io.println("{first} {old} {n}")
}
"#;

#[test]
fn an_array_of_one_length_given_for_another_is_e0238() {
    let (out, ok) = check_transcript("wrong_length", WRONG_LENGTH);
    assert!(!ok, "{out}");
    assert!(out.contains("E0238"), "{out}");
    assert_golden_file(&golden("wrong_length.txt"), &out);
}

#[test]
fn an_array_literal_of_the_wrong_length_is_e0238() {
    let (out, ok) = check_transcript("wrong_length_literal", WRONG_LENGTH_LITERAL);
    assert!(!ok, "{out}");
    assert!(out.contains("E0238"), "{out}");
    assert_golden_file(&golden("wrong_length_literal.txt"), &out);
}

#[test]
fn a_constant_index_out_of_range_is_e0239() {
    let (out, ok) = check_transcript("constant_index", CONSTANT_INDEX);
    assert!(!ok, "{out}");
    assert!(out.contains("E0239"), "{out}");
    assert_golden_file(&golden("constant_index.txt"), &out);
}

#[test]
fn a_run_time_index_out_of_range_stops_with_p0002() {
    let dir = program("runtime_index", RUNTIME_INDEX);
    let output = oskac_in(&dir, &["run", "--interpret", "main.osk"]);
    assert_eq!(text(&output.stdout), "10\n20\n30\n");
    assert!(
        text(&output.stderr).contains("P0002"),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(101));
}

#[test]
fn a_copy_of_an_array_is_unchanged_by_a_write_to_the_original() {
    let dir = program("value_semantics", VALUE_SEMANTICS);
    let output = oskac_in(&dir, &["run", "--interpret", "main.osk"]);
    assert_eq!(text(&output.stdout), "99 1 3\n", "{}", text(&output.stderr));
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn fmt_spaces_the_arguments_of_an_array_type() {
    let dir = Scratch::new("arrays", "fmt");
    let src = "fn f(a: Array<U8,32>, b: Array<Array<Int,2>,4>) {\n}\n";
    let output = output_with_input(
        std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["fmt", "-"])
            .current_dir(&dir),
        src.as_bytes(),
    );
    let out = format!(
        "--- input\n{src}--- output\n{}--- exit {:?}\n",
        text(&output.stdout),
        output.status.code()
    );
    assert_golden_file(&golden("fmt.txt"), &out);
}

#[test]
fn doc_shows_the_array_type_and_its_methods() {
    let dir = Scratch::new("arrays", "doc");
    let output = oskac_in(&dir, &["doc", "Array"]);
    let out = text(&output.stdout);
    assert!(output.status.success(), "{out}");
    assert_golden_file(&golden("doc.txt"), &out);
}

/// Each source puts a length where it is not the length of an `Array`, or
/// writes an `Array` length that is not an integer fitting `Int`.
const BAD_ARRAY_TYPES: [(&str, &str); 6] = [
    ("list_length", "fn f(a: List<3>) {\n}\n"),
    ("length_as_element", "fn f(a: Array<3, Int>) {\n}\n"),
    ("element_as_length", "fn f(a: Array<Int, String>) {\n}\n"),
    ("no_length", "fn f(a: Array<Int>) {\n}\n"),
    (
        "huge_length",
        "fn f(a: Array<Int, 99999999999999999999>) {\n}\n",
    ),
    ("three_args", "fn f(a: Array<Int, 3, 4>) {\n}\n"),
];

#[test]
fn a_misplaced_or_malformed_array_length_is_e0443() {
    for (name, src) in BAD_ARRAY_TYPES {
        let main = format!("{src}fn main(io: Stdout) {{\n}}\n");
        let (out, ok) = check_transcript(name, &main);
        assert!(!ok, "{name}: {out}");
        assert!(out.contains("E0443"), "{name}: {out}");
        assert_golden_file(&golden(&format!("bad_type_{name}.txt")), &out);
    }
}
