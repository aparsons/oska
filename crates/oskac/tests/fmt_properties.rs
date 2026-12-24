// SPDX-License-Identifier: Apache-2.0
//! `oskac fmt` properties (spec #662, ticket #676), over every user-facing
//! `.osk` file in the repository and a generated corpus:
//!
//! - idempotence: `fmt(fmt(x)) == fmt(x)`;
//! - same syntax tree: `x` and `fmt(x)` parse to the same tree, spans aside;
//! - same comments: the comments of `x`, in order, are those of `fmt(x)`.
//!
//! And the attack test: `//` and `/*` inside strings and sink literals, and
//! bidirectional control characters in comments and strings, come out byte
//! for byte, and no comment text becomes code or the reverse.
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test code: a failed expect or panic fails the test"
)]

mod common;

use common::portable::literal_path;
use oska_syntax::{format_source, lex_with_comments, module_to_json, parse_module, FormatError};
use std::path::{Path, PathBuf};

/// The repo root.
fn root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
        .canonicalize()
        .expect("repo root")
}

/// Every `.osk` file a user can write: all of them except the prelude and
/// the `std` signature files (prelude mode, not user code), build output
/// and version control.
fn repo_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").path())
            .collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let meta = std::fs::symlink_metadata(&path).expect("metadata");
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if matches!(name, "target" | ".git" | "node_modules") {
                    continue;
                }
                let rel = path.strip_prefix(root).expect("under root");
                if rel == Path::new("crates/oska-check/src") {
                    continue;
                }
                walk(&path, root, out);
            } else if path.extension().is_some_and(|e| e == "osk") {
                out.push(path);
            }
        }
    }
    let root = root();
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out
}

/// `module_to_json` text with every span replaced, so two trees that differ
/// only in where their nodes sit compare equal.
fn tree(src: &str) -> Option<String> {
    let module = parse_module(src).ok()?;
    let json = module_to_json(&module, "x.osk");
    let mut out = String::with_capacity(json.len());
    let mut rest = json.as_str();
    // A span object may wrap across lines when it is long, so find it by
    // its key and skip to its closing brace.
    const KEY: &str = "\"span\":";
    while let Some(at) = rest.find(KEY) {
        out.push_str(&rest[..at]);
        out.push_str("\"span\":{}");
        let after = &rest[at..];
        let close = after.find('}').expect("span closes");
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    // The JSON wraps its lines by width, and a span's digits change that, so
    // compare the text with layout whitespace (outside strings) removed.
    let mut compact = String::with_capacity(out.len());
    let (mut in_string, mut escaped) = (false, false);
    for ch in out.chars() {
        if in_string {
            compact.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
            compact.push(ch);
        } else if !ch.is_whitespace() {
            compact.push(ch);
        }
    }
    Some(compact)
}

fn comments(src: &str) -> Vec<String> {
    let (_, comments) = lex_with_comments(src).expect("lexes");
    comments
        .iter()
        .map(|c| c.text(src).trim_end().to_string())
        .collect()
}

/// Check the three properties on one source. Returns false when the source
/// is not formatted at all (it does not parse, or it has a comment the
/// formatter refuses to place), which is not a property failure.
fn check_properties(label: &str, src: &str) -> bool {
    let once = match format_source(src) {
        Ok(once) => once,
        Err(FormatError::Syntax(_) | FormatError::Comment { .. }) => return false,
        Err(e) => panic!("{label}: formatter bug: {e}"),
    };
    let twice = format_source(&once)
        .unwrap_or_else(|e| panic!("{label}: the formatted text does not format: {e}"));
    assert_eq!(once, twice, "{label}: not idempotent");
    assert_eq!(
        tree(src).expect("input parses"),
        tree(&once).unwrap_or_else(|| panic!("{label}: the output does not parse")),
        "{label}: the syntax tree changed"
    );
    assert_eq!(
        comments(src),
        comments(&once),
        "{label}: the comments changed"
    );
    true
}

#[test]
fn every_repo_osk_file_keeps_the_three_properties() {
    let files = repo_files();
    assert!(files.len() > 100, "found only {} files", files.len());
    let root = root();
    let mut formatted = 0;
    let mut refused = Vec::new();
    for path in &files {
        let src = std::fs::read_to_string(path).expect("UTF-8 source");
        let label = path
            .strip_prefix(&root)
            .expect("under root")
            .display()
            .to_string()
            .replace('\\', "/");
        if check_properties(&label, &src) {
            formatted += 1;
        } else {
            refused.push(label);
        }
    }
    // Seven files are refused (the walk skips symlinks), each a test input that is meant not to be
    // formatted (docs/guide/style.md lists them). A new refusal, whether a
    // parse failure or a comment the formatter will not place, fails here.
    assert_eq!(
        refused,
        [
            "crates/oska-eval/tests/fixtures/validate/failing/broken-start/start/src/page.osk",
            "crates/oskac/tests/fixtures/check_verdict/parse_error.osk",
            "crates/oskac/tests/fixtures/error_nodes/main.osk",
            "crates/oskac/tests/fixtures/recovery_items/pkg/src/main.osk",
            "crates/oskac/tests/fixtures/recovery_items/pkg/src/util.osk",
            "crates/oskac/tests/fixtures/recovery_statements/main.osk",
            "crates/oskac/tests/golden/ast_recover.osk",
        ],
        "the refused files changed; {formatted} of {} were formatted",
        files.len()
    );
}

/// A small deterministic generator, so the corpus is the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }
}

/// Random spaces, in front of a line.
fn pad(rng: &mut Rng) -> String {
    " ".repeat(rng.below(9) as usize)
}

fn expr(rng: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return rng
            .pick(&["1", "x", "42", "\"hi // there\"", "true", "name", "0.5"])
            .to_string();
    }
    match rng.below(6) {
        0 => format!("{} + {}", expr(rng, depth - 1), expr(rng, depth - 1)),
        1 => format!("({})", expr(rng, depth - 1)),
        2 => {
            let n = rng.below(14) + 1;
            let args: Vec<String> = (0..n).map(|_| expr(rng, depth - 1)).collect();
            format!("call({})", args.join(",  "))
        }
        3 => {
            let n = rng.below(18);
            let items: Vec<String> = (0..n).map(|_| expr(rng, depth - 1)).collect();
            format!("[{}]", items.join(","))
        }
        4 => format!("name.method({})", expr(rng, depth - 1)),
        _ => format!("{} * {}", expr(rng, depth - 1), expr(rng, depth - 1)),
    }
}

fn comment_line(rng: &mut Rng) -> String {
    let text = rng.pick(&[
        "// note",
        "//no space",
        "// has /* inside",
        "/// doc-like",
        "//   spaced   ",
        "// \"quoted\" text",
    ]);
    format!("{}{}\n", pad(rng), text)
}

fn statement(rng: &mut Rng, out: &mut String) {
    for _ in 0..rng.below(3) {
        if rng.below(3) == 0 {
            out.push('\n');
        }
    }
    if rng.below(4) == 0 {
        out.push_str(&comment_line(rng));
    }
    out.push_str(&pad(rng));
    let tail = if rng.below(5) == 0 {
        "  // trailing"
    } else {
        ""
    };
    match rng.below(4) {
        0 => out.push_str(&format!("let v = {}{tail}\n", expr(rng, 3))),
        1 => out.push_str(&format!("var w = {}{tail}\n", expr(rng, 2))),
        2 => out.push_str(&format!(
            "if {} {{\n{}return {}\n{}}}\n",
            "flag",
            pad(rng),
            expr(rng, 2),
            pad(rng)
        )),
        _ => out.push_str(&format!("{}{tail}\n", expr(rng, 3))),
    }
}

/// A module of random shape: functions, a struct, an enum, comments, blank
/// lines and wild indentation.
fn generated_module(seed: u64) -> String {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5);
    let mut out = String::new();
    for i in 0..(rng.below(3) + 1) {
        if rng.below(2) == 0 {
            out.push_str(&comment_line(&mut rng));
        }
        match rng.below(3) {
            0 => out.push_str(&format!(
                "struct Item{i} {{\n{}a: Int,\n{}b: Text\n}}\n\n",
                pad(&mut rng),
                pad(&mut rng)
            )),
            1 => out.push_str(&format!(
                "enum Kind{i} {{\n{}One,\n\n\n{}Two(Int)\n}}\n",
                pad(&mut rng),
                pad(&mut rng)
            )),
            _ => {
                out.push_str(&format!("pub fn run{i}(a: Int,  b: Int) -> Int {{\n"));
                for _ in 0..(rng.below(6) + 1) {
                    statement(&mut rng, &mut out);
                }
                out.push_str("}\n\n");
            }
        }
    }
    out
}

#[test]
fn a_generated_corpus_keeps_the_three_properties() {
    let mut formatted = 0;
    for seed in 0..300 {
        let src = generated_module(seed);
        if check_properties(&format!("generated seed {seed}"), &src) {
            formatted += 1;
        } else {
            // A generated module that does not parse would make the corpus
            // vacuous; only a refused comment position may drop one.
            if let Err(e) = parse_module(&src) {
                panic!("generated seed {seed} does not parse: {e}\n{src}");
            }
        }
    }
    assert!(
        formatted >= 200,
        "only {formatted} of 300 generated modules were formatted"
    );
}

/// The bytes the attack test must keep: bidirectional controls (U+202A..U+202E,
/// U+2066..U+2069, U+200E, U+200F) and a confusable, a Cyrillic "а".
const BIDI: &str = "\u{202E}\u{2066}\u{2069}\u{202A}\u{202C}\u{200E}\u{200F}";

#[test]
fn literals_and_comments_survive_byte_for_byte() {
    let lines = [
        // `//` and `/*` inside strings.
        "let a = \"http://example.com/*not a comment*/\"".to_string(),
        "let b = \"/* open // line\"".to_string(),
        "let c = \"a\\\"//still text\\\"\"".to_string(),
        // Sink literals.
        "let d = sql\"SELECT 1 -- x // y /* z\"".to_string(),
        "let e = html\"<a href='//evil'>/* x */</a>\"".to_string(),
        // Bidirectional controls and confusables in strings and comments.
        format!("let f = \"admin{BIDI} /* // \u{0430}dmin\""),
        format!("let g = sql\"SELECT '{BIDI}' // \u{0430}\""),
        format!("let h = 1 // trailing {BIDI} \u{0430}dmin /* ok"),
        format!("// own line {BIDI} */ let injected = 1\nlet i = 2"),
        format!("/// doc {BIDI} // /* \u{0430}"),
    ];
    // Doc comments sit above an item, the others inside a body.
    let mut src = String::from("// header /* // \u{202E}\n");
    src.push_str("fn main() {\n");
    for line in &lines[..9] {
        for part in line.lines() {
            src.push_str("      ");
            src.push_str(part);
            src.push('\n');
        }
    }
    src.push_str("}\n\n");
    src.push_str(&lines[9]);
    src.push_str("\npub fn documented() {\n}\n");

    let out = format_source(&src).expect("formats");
    assert_eq!(
        out,
        format_source(&out).expect("formats again"),
        "idempotent"
    );
    assert_eq!(tree(&src), tree(&out), "same tree");
    assert_eq!(comments(&src), comments(&out), "same comments");

    // Every literal and every comment, byte for byte, in order.
    for needle in [
        "\"http://example.com/*not a comment*/\"",
        "\"/* open // line\"",
        "\"a\\\"//still text\\\"\"",
        "sql\"SELECT 1 -- x // y /* z\"",
        "html\"<a href='//evil'>/* x */</a>\"",
        &format!("\"admin{BIDI} /* // \u{0430}dmin\""),
        &format!("sql\"SELECT '{BIDI}' // \u{0430}\""),
        &format!("// trailing {BIDI} \u{0430}dmin /* ok"),
        &format!("// own line {BIDI} */ let injected = 1"),
        &format!("/// doc {BIDI} // /* \u{0430}"),
        "// header /* // \u{202E}",
    ] {
        assert!(out.contains(needle), "lost `{needle}` in:\n{out}");
    }
    // The comment that ends in code-looking text stayed a comment, so the
    // statement after it is still there and `injected` is not a binding.
    let module = parse_module(&out).expect("parses");
    let json = module_to_json(&module, "x.osk");
    assert!(!json.contains("injected"), "comment text became code");
    // Control characters appear exactly as often as in the input.
    for ch in BIDI.chars().chain(['\u{0430}']) {
        assert_eq!(
            src.matches(ch).count(),
            out.matches(ch).count(),
            "count of U+{:04X} changed",
            ch as u32
        );
    }
}

#[test]
fn the_attack_check_would_catch_a_changed_literal_or_comment() {
    // The comparison the attack test makes is not vacuous: a one-byte change
    // to a literal changes the tree, and a changed comment changes the list.
    let src = "fn main() {\n    let a = \"x // y\" // c\n}\n";
    let literal = src.replace("x // y", "x /y");
    assert_ne!(tree(src), tree(&literal));
    let comment = src.replace("// c", "// d");
    assert_ne!(comments(src), comments(&comment));
    assert_eq!(format_source(src).expect("formats"), src);
}
