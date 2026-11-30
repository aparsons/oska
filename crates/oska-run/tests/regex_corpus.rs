// SPDX-License-Identifier: Apache-2.0
//! The `std.regex` conformance corpus (#947, #949, spec #945, ADR 0044): one
//! row for each construct and each error, as pattern, input and the expected
//! result. A row is run as one program on the interpreter and, on Linux,
//! natively, and both must print the same (`common/mod.rs`, ADR 0011).
//!
//! The result is `start..end` of the match in bytes, then `[start..end]` or
//! `[-]` for each capture group, or `none`, or `error CODE OFFSET` when the
//! pattern does not compile.

mod common;

use common::assert_runs;

/// (pattern, input, expected)
const CORPUS: &[(&str, &str, &str)] = &[
    // Literals and the dot.
    ("a", "a", "0..1"),
    ("a", "b", "none"),
    ("abc", "xabcx", "1..4"),
    ("a.c", "abc", "0..3"),
    ("a.c", "a\nc", "none"),
    ("(?s)a.c", "a\nc", "0..3"),
    ("é", "café", "3..5"),
    (".", "é", "0..2"),
    ("\\x{41}", "A", "0..1"),
    ("\\x{1F600}", "a😀", "1..5"),
    ("\\.", "a.b", "1..2"),
    ("\\-\\/\\ ", "a-/ b", "1..4"),
    // Alternation: leftmost, then the earlier alternative.
    ("a|b", "xb", "1..2"),
    ("a|ab", "ab", "0..1"),
    ("ab|a", "ab", "0..2"),
    ("(a|ab)(c|bcd)(d*)", "abcd", "0..4 [0..1] [1..4] [4..4]"),
    ("a|", "b", "0..0"),
    ("", "abc", "0..0"),
    // Repeats, greedy and lazy.
    ("a*", "baa", "0..0"),
    ("a+", "baa", "1..3"),
    ("a?", "a", "0..1"),
    ("a+?", "aaa", "0..1"),
    ("a*?", "aaa", "0..0"),
    ("a??", "a", "0..0"),
    ("a{2}", "aaa", "0..2"),
    ("a{2,}", "aaaa", "0..4"),
    ("a{1,2}", "aaa", "0..2"),
    ("a{1,2}?", "aaa", "0..1"),
    ("a{0}b", "ab", "1..2"),
    ("(?:ab)+", "xababab", "1..7"),
    // Groups.
    ("(a)(b)", "ab", "0..2 [0..1] [1..2]"),
    ("(a)|(b)", "b", "0..1 [-] [0..1]"),
    ("(a)?b", "b", "0..1 [-]"),
    (
        "(?<year>\\d{4})-(?<month>\\d{2})",
        "on 2026-11-29",
        "3..10 [3..7] [8..10]",
    ),
    ("(a(b))c", "abc", "0..3 [0..2] [1..2]"),
    // Anchors.
    ("^ab", "ab", "0..2"),
    ("^b", "ab", "none"),
    ("b$", "ab", "1..2"),
    ("a$", "ab", "none"),
    ("(?m)^b$", "a\nb\nc", "2..3"),
    ("(?m)^$", "a\n\nb", "2..2"),
    ("\\Ab", "ab", "none"),
    ("b\\z", "ab", "1..2"),
    ("^", "abc", "0..0"),
    ("$", "abc", "3..3"),
    ("\\bfoo\\b", "a foo b", "2..5"),
    ("\\Boo", "foo", "1..3"),
    ("\\bfoo", "afoo", "none"),
    // Sets and classes.
    ("[abc]+", "xxbca", "2..5"),
    ("[^abc]+", "abxyc", "2..4"),
    ("[a-c-]+", "x-ab", "1..4"),
    ("[\\]]", "a]", "1..2"),
    ("[\\d\\s]+", "a1 2b", "1..4"),
    ("[^\\d]+", "12ab3", "2..4"),
    ("\\d+", "ab123", "2..5"),
    ("\\D+", "12ab3", "2..4"),
    ("\\d", "٣", "none"),
    ("\\w+", "  héllo wörld", "2..8"),
    ("\\W+", "ab,. cd", "2..5"),
    ("\\s+", "a \t b", "1..4"),
    ("\\S+", " ab ", "1..3"),
    ("\\p{Alphabetic}+", "12ab3", "2..4"),
    ("\\P{Alphabetic}+", "ab12cd", "2..4"),
    ("\\p{Uppercase}\\p{Lowercase}+", "xHello", "1..6"),
    ("\\p{Numeric}", "a٣", "1..3"),
    ("\\p{White_Space}", "a\u{a0}", "1..3"),
    ("\\p{Control}", "a\t", "1..2"),
    // Case-insensitive.
    ("(?i)abc", "xABC", "1..4"),
    ("(?i)é", "É", "0..2"),
    ("(?i)[a-c]+", "xABCabc", "1..7"),
    ("(?i)\\w+", "ÉA", "0..3"),
    ("(?is)A.B", "a\nb", "0..3"),
    ("(?im)^b", "a\nB", "2..3"),
    // Errors, with the byte offset.
    ("(a", "", "error R0006 2"),
    ("[a", "", "error R0006 2"),
    ("a\\", "", "error R0006 2"),
    ("a)", "", "error R0007 1"),
    ("\\1", "", "error R0003 0"),
    ("(a)\\2", "", "error R0003 3"),
    ("\\k<n>", "", "error R0003 0"),
    ("(?=a)", "", "error R0004 0"),
    ("(?!a)", "", "error R0004 0"),
    ("a(?<=b)", "", "error R0004 1"),
    ("(?<!a)", "", "error R0004 0"),
    ("(?>a)", "", "error R0005 0"),
    ("(?P<n>a)", "", "error R0005 0"),
    ("a*+", "", "error R0005 2"),
    ("(?x)a", "", "error R0005 2"),
    ("a(?i)", "", "error R0005 1"),
    ("\\q", "", "error R0008 0"),
    ("}", "", "error R0008 0"),
    ("]", "", "error R0008 0"),
    ("{", "", "error R0008 0"),
    ("\\x41", "", "error R0008 0"),
    ("\\x{D800}", "", "error R0008 0"),
    ("a**", "", "error R0009 2"),
    ("*a", "", "error R0009 0"),
    ("^*", "", "error R0009 0"),
    ("a{2", "", "error R0010 1"),
    ("a{,2}", "", "error R0010 1"),
    ("a{3,2}", "", "error R0010 1"),
    ("a{1001}", "", "error R0010 1"),
    ("[z-a]", "", "error R0011 1"),
    ("[]", "", "error R0011 0"),
    ("[\\d-z]", "", "error R0011 1"),
    ("(?<n>a)(?<n>b)", "", "error R0012 10"),
    ("(?<1a>a)", "", "error R0012 3"),
    ("\\p{Foo}", "", "error R0013 0"),
    ("\\pL", "", "error R0013 0"),
];

/// `text` as the inside of an Oska string literal.
fn lit(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// The program that prints one result line for each row of `rows`.
fn program(rows: &[(&str, &str, &str)]) -> String {
    let mut calls = String::new();
    for (pattern, input, _) in rows {
        calls.push_str(&format!(
            "    show(io, \"{}\", \"{}\")?\n",
            lit(pattern),
            lit(input)
        ));
    }
    format!(
        "use std.regex\n\n\
         fn show(io: Stdout, pattern: String, input: String) -> Result<(), IoError> {{\n    \
             match regex.compile(pattern) {{\n        \
                 Ok(re) => {{\n            \
                     match re.captures(input) {{\n                \
                         Some(c) => {{\n                    \
                             let whole = c.whole()\n                    \
                             var line = \"{{whole.start}}..{{whole.end}}\"\n                    \
                             var i = 1\n                    \
                             while i <= re.group_count() {{\n                        \
                                 match c.get(i) {{\n                            \
                                     Some(g) => {{ line = \"{{line}} [{{g.start}}..{{g.end}}]\" }}\n                            \
                                     None => {{ line = \"{{line}} [-]\" }}\n                        \
                                 }}\n                        \
                                 i = i + 1\n                    \
                             }}\n                    \
                             io.println(line)?\n                \
                         }}\n                \
                         None => {{ io.println(\"none\")? }}\n            \
                     }}\n        \
                 }}\n        \
                 Err(e) => {{ io.println(\"error {{e.code}} {{e.offset}}\")? }}\n    \
             }}\n    \
             Ok(())\n\
         }}\n\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n{calls}    Ok(())\n}}\n"
    )
}

#[test]
fn every_row_of_the_corpus_gives_its_result_on_both_backends() {
    let mut expected = String::new();
    for (_, _, result) in CORPUS {
        expected.push_str(result);
        expected.push('\n');
    }
    assert_runs(&program(CORPUS), &[], &expected);
}

#[test]
fn the_corpus_names_every_error_code_the_grammar_has_but_the_limits() {
    for code in [
        "R0003", "R0004", "R0005", "R0006", "R0007", "R0008", "R0009", "R0010", "R0011", "R0012",
        "R0013",
    ] {
        assert!(
            CORPUS.iter().any(|(_, _, result)| result.contains(code)),
            "no row for {code}"
        );
    }
}
