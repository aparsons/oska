// SPDX-License-Identifier: Apache-2.0
//! Length parameters on arrays (spec #1255, ticket #1292, ADR 0071):
//! `const N: Int` on a function or type, the length solved at each call, and
//! a length that is not a constant, a parameter, a sum or a product refused.
//!
//! Golden files are in `tests/golden/array_lengths/`. To regenerate them
//! after an intended change, run `UPDATE_GOLDEN=1 cargo test -p oskac --test
//! array_lengths` and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::PathBuf;

use common::golden::assert_golden_file;
use common::portable::{output_with_input, Scratch};
use common::run_limits::{oskac_in, program, transcript};
use oska_check::api::module_items;

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/array_lengths")
        .join(name)
}

/// A scratch program and the transcript of `oskac check main.osk` on it.
fn check_transcript(name: &str, src: &str) -> (String, bool) {
    let dir = program(name, src);
    let ok = oskac_in(&dir, &["check", "main.osk"]).status.success();
    (transcript(&dir, &["check", "main.osk"]), ok)
}

const THREE_LENGTHS: &str = r#"fn first<const N: Int>(a: Array<U8, N>) -> U8 {
    a.at(0)
}

fn main(io: Stdout) {
    let a: Array<U8, 2> = [1, 2]
    let b: Array<U8, 3> = [1, 2, 3]
    let c: Array<U8, 4> = [1, 2, 3, 4]
    let _ = first(a) + first(b) + first(c)
}
"#;

const MISMATCH: &str = r#"fn join<const N: Int>(a: Array<U8, N>, b: Array<U8, N>) -> U8 {
    a.at(0) + b.at(0)
}

fn main(io: Stdout) {
    let a: Array<U8, 2> = [1, 2]
    let b: Array<U8, 3> = [1, 2, 3]
    let _ = join(a, b)
}
"#;

#[test]
fn one_generic_function_serves_three_lengths() {
    let (out, ok) = check_transcript("three", THREE_LENGTHS);
    assert!(ok, "{out}");
}

#[test]
fn a_name_that_is_not_a_length_in_a_length_is_e0446_with_a_golden() {
    let src = "fn f<const N: Int>(a: Array<U8, N + String>) {\n}\n";
    let main = format!("{src}fn main(io: Stdout) {{\n}}\n");
    let (out, ok) = check_transcript("plus_string", &main);
    assert!(!ok, "{out}");
    assert!(out.contains("E0446"), "{out}");
    assert_golden_file(&golden("bad_length_plus_string.txt"), &out);
}

#[test]
fn mismatched_lengths_in_one_call_are_e0238_and_name_both() {
    let (out, ok) = check_transcript("mismatch", MISMATCH);
    assert!(!ok, "{out}");
    assert!(out.contains("E0238"), "{out}");
    assert_golden_file(&golden("mismatch.txt"), &out);
}

/// Each source writes a length that is not a constant, a length parameter,
/// a sum or a product.
const BAD_LENGTHS: [(&str, &str); 3] = [
    ("minus", "fn f<const N: Int>(a: Array<U8, N - 1>) {\n}\n"),
    ("divide", "fn f<const N: Int>(a: Array<U8, N / 2>) {\n}\n"),
    ("modulo", "fn f<const N: Int>(a: Array<U8, N % 2>) {\n}\n"),
];

#[test]
fn a_length_outside_constants_parameters_sum_and_product_is_e0446() {
    for (name, src) in BAD_LENGTHS {
        let main = format!("{src}fn main(io: Stdout) {{\n}}\n");
        let (out, ok) = check_transcript(name, &main);
        assert!(!ok, "{name}: {out}");
        assert!(out.contains("E0446"), "{name}: {out}");
        assert_golden_file(&golden(&format!("bad_length_{name}.txt")), &out);
    }
}

#[test]
fn fmt_spaces_a_length_expression_and_a_length_parameter() {
    let dir = Scratch::new("array_lengths", "fmt");
    let src = "struct Key<const N:Int>{\nbytes: Array<U8,N>,\n}\n\nfn f<const K:Int>(a: Array<U8,2*K+1>) -> Array<U8,K+1> {\n}\n";
    let output = output_with_input(
        std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["fmt", "-"])
            .current_dir(&dir),
        src.as_bytes(),
    );
    let out = format!(
        "--- input\n{src}--- output\n{}--- exit {:?}\n",
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code()
    );
    assert_golden_file(&golden("fmt.txt"), &out);
}

/// The reference entries (`oskac doc` reads them with `oska_check::api`) of
/// a user type and functions that take a length parameter.
#[test]
fn doc_shows_a_length_parameter_and_a_length_expression() {
    let src = "pub struct Key<const N: Int> {\n    pub bytes: Array<U8, N>,\n}\n\n\
               pub fn first<const N: Int>(a: Array<U8, N>) -> U8\n\
               pub fn widen<const K: Int>(a: Array<U8, K>) -> Array<U8, 2 * K + 1>\n";
    let items = module_items("std.fixture", src).expect("the fixture should parse");
    let mut out = String::new();
    for item in &items {
        out.push_str(&format!("{}\n  {}\n", item.name, item.signature));
    }
    assert_golden_file(&golden("doc.txt"), &out);
}
