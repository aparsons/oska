// SPDX-License-Identifier: Apache-2.0
//! Fixed-size arrays in the tooling (spec #1255, ticket #1300, ADR 0071):
//! the Oska Core IR export refuses a program that uses an array, the
//! language server shows hover and semantic tokens for `Array<T, N>` and
//! a length parameter, and every array error code is in the catalog.
//!
//! The golden file is in `tests/golden/array_tooling/`. To regenerate it
//! after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test array_tooling` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::PathBuf;

use common::golden::assert_golden_file;
use common::lsp::{file_uri, json_text, Editor};
use common::portable::Scratch;
use oska_syntax::JsonValue;

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";

/// A program with an array type, a literal, a generic struct and a generic
/// function over a length parameter.
const ARRAYS: &str = r#"struct Key<const N: Int> {
    bytes: Array<U8, N>,
}

fn size<const N: Int>(a: Array<U8, N>) -> Int {
    a.len()
}

fn main(io: Stdout) {
    let key: Array<U8, 4> = [1, 2, 3, 4]
    let n = size(key)
    let _ = io.println("{n}")
}
"#;

/// An array program with no generics: it is refused at the word `Array`.
const PLAIN: &str = "fn main() {\n    let a: Array<Int, 2> = [1, 2]\n    let _ = a.len()\n}\n";

/// Refused for `Array` alone: no generic struct, no length parameter.
const ARRAY_ONLY: &str = "fn main() {\n    let a: Array<Int, 2> = [1, 2]\n    let _ = a.len()\n}\n";

/// A user struct that is itself called `Array`.
const USER_ARRAY: &str =
    "struct Array {\n    n: Int,\n}\n\nfn main() {\n    let a = Array(n: 1)\n    let _ = a.n\n}\n";

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/array_tooling")
        .join(name)
}

// ---- The core IR export ----

/// The export's answer for `src`: its JSON, or the refusal as the
/// toolchain words it, with the source text its span covers.
fn export_answer(src: &str) -> String {
    let report = oska_check::check_module(src);
    let program = report
        .program
        .unwrap_or_else(|| panic_text(&format!("{src} should check: {:#?}", report.diagnostics)));
    match oska_check::core_ir::export(&program) {
        Ok(json) => format!("exported:\n{json}"),
        Err(refusal) => format!(
            "refused: {refusal}\ntext: {}\n",
            &src[refusal.span.start..refusal.span.end]
        ),
    }
}

#[expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
fn panic_text(message: &str) -> ! {
    panic!("{message}")
}

#[test]
fn the_core_ir_export_refuses_an_array_program_with_a_clear_error() {
    let answer = export_answer(ARRAYS);
    assert!(answer.starts_with("refused: "), "{answer}");
    let plain = export_answer(PLAIN);
    assert!(plain.starts_with("refused: "), "{plain}");
    assert_golden_file(
        &golden("core_ir_refusal.txt"),
        &format!("{answer}\n---\n{plain}"),
    );
}

#[test]
fn the_core_ir_export_refusal_for_array_itself_has_a_golden() {
    let answer = export_answer(ARRAY_ONLY);
    assert!(answer.starts_with("refused: "), "{answer}");
    assert!(
        answer.contains("text: Array\n"),
        "caused by the word: {answer}"
    );
    assert_golden_file(&golden("core_ir_refusal_array.txt"), &answer);
}

/// The export finds an array by the word `Array`, so a user item named
/// `Array` would be a false positive. It cannot reach the export: the
/// name is the prelude's (`E0202`), and variables and fields start with a
/// lowercase letter (`E0214`).
#[test]
fn a_user_type_named_array_never_reaches_the_export() {
    let report = oska_check::check_module(USER_ARRAY);
    assert!(report.program.is_none(), "{:#?}", report.diagnostics);
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0202"),
        "{:#?}",
        report.diagnostics
    );
    let variable =
        oska_check::check_module("fn main() {\n    let Array = 1\n    let _ = Array\n}\n");
    assert!(variable.program.is_none());
    assert!(
        variable.diagnostics.iter().any(|d| d.code == "E0214"),
        "{:#?}",
        variable.diagnostics
    );
}

#[test]
fn the_core_ir_export_says_why_for_an_array_type_alone() {
    let answer = export_answer("fn size(a: Array<U8, 4>) -> Int {\n    a.len()\n}\n");
    assert!(
        answer.contains("`Array`") && answer.contains("outside Oska Core"),
        "{answer}"
    );
    assert!(
        answer.contains("fixed-size array"),
        "names arrays: {answer}"
    );
}

// ---- The language server ----

fn package(name: &str, main: &str) -> (Scratch, PathBuf) {
    let dir = Scratch::new("oskac", name);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
    let file = dir.join("src").join("main.osk");
    std::fs::write(&file, main).expect("main.osk");
    (dir, file)
}

fn field<'a>(value: &'a JsonValue, name: &str) -> &'a JsonValue {
    value.get(name).expect("a field")
}

fn number(value: &JsonValue) -> u64 {
    value.as_u64().expect("a number")
}

/// The line and character of the `nth` word `needle` of `text`.
fn find(text: &str, needle: &str, nth: usize) -> (usize, usize) {
    occurrence(text, needle, nth).expect("the word occurs that often")
}

fn occurrence(text: &str, needle: &str, nth: usize) -> Option<(usize, usize)> {
    let mut seen = 0;
    for (line, content) in text.lines().enumerate() {
        for (at, _) in content.match_indices(needle) {
            let before = content[..at].chars().next_back();
            let after = content[at + needle.len()..].chars().next();
            let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if word(before) || word(after) {
                continue;
            }
            if seen == nth {
                return Some((line, content[..at].encode_utf16().count()));
            }
            seen += 1;
        }
    }
    None
}

fn hover_at(editor: &mut Editor, file: &std::path::Path, needle: &str, nth: usize) -> String {
    let (line, character) = find(ARRAYS, needle, nth);
    let reply = editor.at("textDocument/hover", file, line, character);
    field(field(field(&reply, "result"), "contents"), "value")
        .as_str()
        .expect("hover text")
        .to_string()
}

/// The tokens of `ARRAYS` as `(line, character, length, type, modifiers)`.
fn semantic_tokens(editor: &mut Editor, file: &std::path::Path, types: &[String]) -> Vec<Token> {
    let params = format!(
        "{{\"textDocument\":{{\"uri\":{}}}}}",
        json_text(&file_uri(file))
    );
    let reply = editor.skip_diagnostics_then_call("textDocument/semanticTokens/full", &params);
    let data: Vec<u64> = field(field(&reply, "result"), "data")
        .as_array()
        .expect("data")
        .iter()
        .map(number)
        .collect();
    let (mut line, mut start) = (0, 0);
    data.chunks(5)
        .map(|t| {
            line += t[0];
            start = if t[0] == 0 { start + t[1] } else { t[1] };
            (
                line,
                start,
                t[2],
                types[usize::try_from(t[3]).expect("index")].clone(),
                t[4],
            )
        })
        .collect()
}

type Token = (u64, u64, u64, String, u64);

fn open() -> (Scratch, Editor, PathBuf, Vec<String>) {
    // One directory per call: the tests run in parallel and a `Scratch` is
    // named by its prefix, name and process, so a shared name would let one
    // test delete another's package.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (dir, file) = package(&format!("array-tooling-lsp-{n}"), ARRAYS);
    let mut editor = Editor::start(&dir);
    let init = editor.initialize_in(&dir, None);
    let legend = field(
        field(
            field(field(&init, "result"), "capabilities"),
            "semanticTokensProvider",
        ),
        "legend",
    );
    let types = field(legend, "tokenTypes")
        .as_array()
        .expect("types")
        .iter()
        .map(|t| t.as_str().expect("a name").to_string())
        .collect();
    editor.did_open(&file, ARRAYS);
    editor.next_diagnostics();
    (dir, editor, file, types)
}

#[test]
fn hover_shows_an_array_type_and_a_length_parameter() {
    let (_dir, mut editor, file, _) = open();
    // A local of an array type shows the whole type with its length.
    let text = hover_at(&mut editor, &file, "key", 1);
    assert!(text.contains("key: Array<U8, 4>"), "{text}");
    // A function over a length parameter shows the parameter in its
    // signature.
    let text = hover_at(&mut editor, &file, "size", 0);
    assert!(
        text.contains("fn size<const N: Int>(a: Array<U8, N>) -> Int"),
        "{text}"
    );
    // The length parameter itself says what it is.
    let text = hover_at(&mut editor, &file, "N", 0);
    assert!(text.contains("const N: Int"), "{text}");
    // A parameter of an array type with a length parameter.
    let text = hover_at(&mut editor, &file, "a", 1);
    assert!(text.contains("a: Array<U8, N>"), "{text}");
}

#[test]
fn hover_on_the_word_array_is_empty_like_other_prelude_types() {
    // `Array` has no entry in the package's index, as `List` has none: the
    // server answers no hover, not an error, and not the wrong item.
    let (_dir, mut editor, file, _) = open();
    let (line, character) = find(ARRAYS, "Array", 0);
    let reply = editor.at("textDocument/hover", &file, line, character);
    assert!(
        matches!(field(&reply, "result"), JsonValue::Null),
        "{reply:?}"
    );
    let (line, character) = find(ARRAYS, "Int", 0);
    let reply = editor.at("textDocument/hover", &file, line, character);
    assert!(
        matches!(field(&reply, "result"), JsonValue::Null),
        "{reply:?}"
    );
}

#[test]
fn semantic_tokens_class_the_array_type_and_the_length_parameter() {
    let (_dir, mut editor, file, types) = open();
    let tokens = semantic_tokens(&mut editor, &file, &types);
    let at = |line: usize, character: usize| -> Option<&Token> {
        let (line, character) = (line as u64, character as u64);
        tokens.iter().find(|t| t.0 == line && t.1 == character)
    };
    let class = |line, character| at(line, character).map(|t| t.3.as_str());
    // `struct Key<const N: Int>`: `const` is a keyword, `N` a length
    // parameter (a type parameter class), `Int` a type.
    assert_eq!(class(0, 11), Some("keyword"), "{tokens:?}");
    assert_eq!(class(0, 17), Some("typeParameter"), "{tokens:?}");
    // `bytes: Array<U8, N>`: the field, `Array` a type, `N` the
    // length parameter again.
    assert_eq!(class(1, 4), Some("property"), "{tokens:?}");
    assert_eq!(class(1, 11), Some("type"), "{tokens:?}");
    assert_eq!(class(1, 21), Some("typeParameter"), "{tokens:?}");
    // The length `4` of `Array<U8, 4>` is a number.
    let (line, character) = find(ARRAYS, "4", 0);
    assert_eq!(class(line, character), Some("number"), "{tokens:?}");
}

// ---- The code catalog ----

/// Every array code is a row of `docs/checker.md` with an example that
/// fails with it and a fixed one; `tests/catalog.rs` runs those examples
/// against the toolchain, and `oskac explain` prints them.
#[test]
fn every_array_error_code_is_in_the_catalog() {
    let catalog = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/checker.md"),
    )
    .expect("docs/checker.md");
    // The array codes are every code whose catalog row mentions `Array`
    // or an array length, so a code added later is covered too. The
    // four codes of #1292 to #1296 must be among them.
    let rows: Vec<&str> = catalog
        .lines()
        .filter(|l| {
            l.starts_with("| `E")
                && (l.contains("`Array`") || l.contains("Array<") || l.contains("length parameter"))
        })
        .collect();
    let codes: Vec<String> = rows
        .iter()
        .filter_map(|l| l.strip_prefix("| `")?.split('`').next().map(str::to_string))
        .collect();
    for known in ["E0238", "E0239", "E0443", "E0446"] {
        assert!(
            codes.iter().any(|c| c == known),
            "{known} not found: {codes:?}"
        );
    }
    for code in codes.iter().map(String::as_str) {
        assert!(
            catalog.contains(&format!("| `{code}` |")),
            "{code} has no row"
        );
        assert!(
            catalog.contains(&format!("```oska error={code}")),
            "{code} has no failing example"
        );
        assert!(
            catalog.contains(&format!("```oska fixed={code}")),
            "{code} has no fixed example"
        );
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["explain", code])
            .output()
            .expect("oskac explain");
        assert!(out.status.success(), "oskac explain {code} failed");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(code),
            "oskac explain {code} says nothing"
        );
    }
}
