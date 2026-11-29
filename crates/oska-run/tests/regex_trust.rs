// SPDX-License-Identifier: Apache-2.0
//! `std.regex` and untrusted text (#951, spec #945, ADR 0044, ADR 0006): a
//! pattern and a replacement template are structural positions, so
//! untrusted text is refused there (`E0300`); input may be untrusted, and
//! then every match, capture and replacement of it is untrusted;
//! `escape` is the one way in for untrusted literals. Each program that
//! runs also runs natively on Linux and must print the same
//! (`common/mod.rs`).

mod common;

use common::{assert_refused, assert_runs};

/// A program with one function `f` that takes untrusted `text` and runs
/// `body`, and a `main` that calls it with a literal.
fn with_untrusted(body: &str) -> String {
    format!(
        "use std.regex\n\n\
         fn f(io: Stdout, text: Untrusted<String>) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n    f(io, \"a.c\")?\n    Ok(())\n}}\n"
    )
}

/// The lines that compile `pattern` into `re`, ending the function on an
/// error.
fn compiled(pattern: &str) -> String {
    format!(
        "    let re = match regex.compile(\"{pattern}\") {{\n        Ok(re) => re\n        Err(e) => {{\n            io.println(e.code)?\n            return Ok(())\n        }}\n    }}\n"
    )
}

#[test]
fn untrusted_text_as_a_pattern_is_refused() {
    assert_refused(
        &with_untrusted(
            "    match regex.compile(text) {\n        Ok(re) => { io.println(\"ok\")? }\n        Err(e) => { io.println(e.code)? }\n    }",
        ),
        "E0300",
    );
}

#[test]
fn untrusted_text_as_a_replacement_template_is_refused() {
    let body = format!(
        "{}    match re.replace(\"abc\", text) {{\n        Ok(done) => {{ io.println(done)? }}\n        Err(e) => {{ io.println(e.code)? }}\n    }}",
        compiled("a")
    );
    assert_refused(&with_untrusted(&body), "E0300");
}

#[test]
fn a_match_a_capture_and_a_replacement_of_untrusted_input_are_untrusted() {
    // Each is used where trusted text is required.
    let head = compiled("(b)");
    let found = format!(
        "{head}    match re.find(text) {{\n        Some(m) => {{\n            let trusted: String = m.text\n            io.println(trusted)?\n        }}\n        None => {{}}\n    }}"
    );
    assert_refused(&with_untrusted(&found), "E0300");
    let captured = format!(
        "{head}    match re.captures(text) {{\n        Some(c) => {{\n            match c.get(1) {{\n                Some(g) => {{\n                    let trusted: String = g.text\n                    io.println(trusted)?\n                }}\n                None => {{}}\n            }}\n        }}\n        None => {{}}\n    }}"
    );
    assert_refused(&with_untrusted(&captured), "E0300");
    let replaced = format!(
        "{head}    match re.replace_all(text, \"x\") {{\n        Ok(done) => {{\n            let trusted: String = done\n            io.println(trusted)?\n        }}\n        Err(e) => {{ io.println(e.code)? }}\n    }}"
    );
    assert_refused(&with_untrusted(&replaced), "E0300");
    let split = format!(
        "{head}    for piece in re.split(text) {{\n        let trusted: String = piece\n        io.println(trusted)?\n    }}"
    );
    assert_refused(&with_untrusted(&split), "E0300");
    let all = format!(
        "{head}    for m in re.find_all(text) {{\n        let trusted: String = m.text\n        io.println(trusted)?\n    }}"
    );
    assert_refused(&with_untrusted(&all), "E0300");
}

#[test]
fn positions_and_counts_of_a_match_are_trusted_numbers() {
    // An offset can size a buffer or index a list; only text carries the flag.
    let body = format!(
        "{}    match re.find(text) {{\n        Some(m) => {{\n            let start: Int = m.start\n            let width: Int = m.end - m.start\n            io.println(\"{{start}} {{width}}\")?\n        }}\n        None => {{}}\n    }}\n    let n: Int = re.find_all(text).len()\n    io.println(\"{{n}}\")?",
        compiled("c")
    );
    assert_runs(&with_untrusted(&body), &[], "2 1\n1\n");
}

#[test]
fn escape_makes_untrusted_text_a_literal_that_matches_only_itself() {
    // The attacker's text is a pattern's worth of syntax; as a literal it
    // matches itself and nothing else.
    let src = with_untrusted(
        "    let literal = regex.escape(text)\n    match regex.compile(literal) {\n        Ok(re) => {\n            io.println(literal)?\n            io.println(if re.is_match(\"xa.cx\") { \"hit\" } else { \"miss\" })?\n            io.println(if re.is_match(\"xabcx\") { \"hit\" } else { \"miss\" })?\n        }\n        Err(e) => { io.println(e.code)? }\n    }",
    );
    assert_runs(&src, &[], "a\\.c\nhit\nmiss\n");
}

#[test]
fn every_syntax_character_survives_escape_as_a_literal() {
    let src = r#"use std.regex

fn main(io: Stdout) -> Result<(), IoError> {
    let all = "\\.+*?()|[]\{\}^$-é"
    match regex.compile(regex.escape(all)) {
        Ok(re) => {
            io.println(if re.is_match(all) { "hit" } else { "miss" })?
            match re.find("xx{all}yy") {
                Some(m) => { io.println("{m.start}..{m.end}")? }
                None => { io.println("none")? }
            }
        }
        Err(e) => { io.println(e.code)? }
    }
    Ok(())
}
"#;
    // The text is 16 characters, 17 bytes (é is two), after two bytes.
    assert_runs(src, &[], "hit\n2..19\n");
}

#[test]
fn a_hostile_input_chosen_to_make_a_backtracker_explode_matches_in_one_pass() {
    let src = r#"use std.regex

fn main(io: Stdout) -> Result<(), IoError> {
    match regex.compile("^(a+)+$") {
        Ok(re) => {
            let head = "a".repeat(3000)
            let hostile = "{head}!"
            io.println(if re.is_match(hostile) { "hit" } else { "miss" })?
        }
        Err(e) => { io.println(e.code)? }
    }
    Ok(())
}
"#;
    assert_runs(src, &[], "miss\n");
}

#[test]
fn escape_template_makes_untrusted_text_a_template_that_inserts_itself() {
    let src = r#"use std.regex

fn main(io: Stdout) -> Result<(), IoError> {
    match regex.compile("(b)") {
        Ok(re) => {
            let template = regex.escape_template("$1 and $\{x\}")
            io.println(template)?
            match re.replace("abc", template) {
                Ok(done) => { io.println(done)? }
                Err(e) => { io.println(e.code)? }
            }
            io.println(re.replace_literal("abc", "$1"))?
        }
        Err(e) => { io.println(e.code)? }
    }
    Ok(())
}
"#;
    assert_runs(src, &[], "$$1 and $${x}\na$1 and ${x}c\na$1c\n");
}

#[test]
fn a_template_that_names_a_missing_group_is_an_error_not_a_panic() {
    let src = r#"use std.regex

fn main(io: Stdout) -> Result<(), IoError> {
    match regex.compile("(?<a>b)") {
        Ok(re) => {
            for template in ["$2", "$\{nope\}", "$", "$\{a", "$x", "$1", "$\{a\}", "$0$$"] {
                match re.replace("abc", template) {
                    Ok(done) => { io.println("ok {done}")? }
                    Err(e) => { io.println("{e.code} {e.offset}")? }
                }
            }
        }
        Err(e) => { io.println(e.code)? }
    }
    Ok(())
}
"#;
    assert_runs(
        src,
        &[],
        "R0016 0\nR0016 0\nR0016 0\nR0016 0\nR0016 0\nok abc\nok abc\nok ab$c\n",
    );
}
