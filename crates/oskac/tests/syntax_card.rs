// SPDX-License-Identifier: Apache-2.0
//! The syntax card (spec #1449, ticket #1457): the short "Syntax card"
//! section of the `AGENTS.md` template, which `oskac new` writes and the
//! plugin's skill repeats (`agent_setup.rs` and `agent_setup_hook.rs` hold
//! the three equal). Every example in it must pass the release check, its
//! tests must pass, what it says is refused must be refused, and it must
//! stay short.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::agent_setup::{oskac, setup_file};
use common::hook::{scratch, write_all};

/// About 1,000 tokens, at four bytes to a token.
const MAX_BYTES: usize = 4000;

/// The card: its heading and everything up to the next section.
fn card() -> String {
    let template = setup_file("AGENTS.template.md").replace("\r\n", "\n");
    let start = template
        .find("### Syntax card\n")
        .expect("the template has a syntax card");
    let rest = &template[start..];
    let end = rest[3..].find("\n### ").map_or(rest.len(), |at| at + 4);
    rest[..end].to_string()
}

/// The fenced `oska` blocks of the card.
fn examples() -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    for line in card().lines() {
        match (&mut current, line) {
            (None, "```oska") => current = Some(String::new()),
            (None, fence) => assert!(!fence.starts_with("```"), "not `oska`: {fence}"),
            (Some(_), "```") => out.extend(current.take()),
            (Some(text), _) => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    assert!(current.is_none(), "an unclosed fence");
    out
}

/// Runs `oskac <args> app.osk` on `source`: the exit code and the output.
fn run(name: &str, args: &[&str], source: &str) -> (Option<i32>, String) {
    let dir = scratch(name);
    write_all(&dir, &[("app.osk", source)]);
    let file = dir.join("app.osk").to_string_lossy().to_string();
    let mut all = args.to_vec();
    all.push(&file);
    let output = oskac(&all);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), text)
}

#[test]
fn every_example_in_the_card_passes_the_release_check_and_is_formatted() {
    let examples = examples();
    assert!(examples.len() >= 3, "{}", examples.len());
    for (at, source) in examples.iter().enumerate() {
        for args in [&["check", "--release"][..], &["fmt", "--check"][..]] {
            let (code, text) = run(&format!("card-{at}-{}", args[0]), args, source);
            assert_eq!(code, Some(0), "{args:?}:\n{source}\n{text}");
        }
        if source.contains("\ntest \"") {
            let (code, text) = run(&format!("card-{at}-test"), &["test"], source);
            assert_eq!(code, Some(0), "{source}\n{text}");
        }
    }
}

#[test]
fn the_card_is_about_a_thousand_tokens_at_most() {
    let bytes = card().len();
    assert!(bytes <= MAX_BYTES, "the card is {bytes} bytes");
}

#[test]
fn the_card_covers_each_topic() {
    let card = card();
    for word in [
        "fn ",
        "struct ",
        "enum ",
        "match ",
        "Result<",
        "Option<",
        "for ",
        "while ",
        "{user.name}",
        "DirRead",
        "Untrusted<String>",
        "assume_trusted",
    ] {
        assert!(card.contains(word), "the card should show {word}");
    }
}

/// What the card says is an error, is one.
#[test]
fn what_the_card_says_is_refused_is_refused() {
    let card = card();
    for (says, source, code) in [
        ("No `;`", "fn f() {\n    let a = 1;\n}\n", "E0"),
        (
            "`let` cannot be assigned",
            "fn f() -> Int {\n    let a = 1\n    a = 2\n    a\n}\n",
            "E0",
        ),
        (
            "No commas between arms",
            "fn f(b: Bool) -> Int {\n    match b {\n        true => 1,\n        false => 0,\n    }\n}\n",
            "E0",
        ),
        (
            "must cover every case",
            "enum C { A, B }\n\nfn f(c: C) -> Int {\n    match c {\n        C.A => 1\n    }\n}\n",
            "E0253",
        ),
        (
            "no `unwrap`",
            "fn f(x: Option<Int>) -> Int {\n    x.unwrap()\n}\n",
            "E0228",
        ),
        (
            "Ignoring a `Result` is an error",
            "fn g() -> Result<Int, String> {\n    Ok(1)\n}\n\nfn f() {\n    g()\n    let a = 1\n}\n",
            "E0240",
        ),
        (
            "only a name or a field path",
            "fn f(a: Int) -> String {\n    \"{a + 1}\"\n}\n",
            "E0",
        ),
        (
            "`+` is for numbers only",
            "fn f(a: String) -> String {\n    a + a\n}\n",
            "E0",
        ),
        (
            "`E0300`",
            "fn g(s: String) -> String {\n    s\n}\n\nfn f(s: Untrusted<String>) -> String {\n    g(s)\n}\n",
            "E0300",
        ),
    ] {
        assert!(card.contains(says), "the card should say: {says}");
        let (exit, text) = run("card-refused", &["check"], source);
        assert_eq!(exit, Some(1), "{says}: {text}");
        assert!(text.contains(&format!("error[{code}")), "{says}: {text}");
    }
}
