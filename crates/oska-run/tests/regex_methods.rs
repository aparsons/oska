// SPDX-License-Identifier: Apache-2.0
//! `std.regex` methods that find, replace and split (#950, spec #945, ADR
//! 0044): `find_all`, `split`, `replace`, `replace_all`, `replace_literal`,
//! `replace_all_literal`, the rule for empty matches, and `escape`. Each
//! program also runs natively on Linux and must print the same
//! (`common/mod.rs`).

mod common;

use common::assert_runs;

/// A program that compiles `pattern` (the body of an Oska string literal),
/// then runs `body` with `re` bound. `show` prints an untrusted text.
fn program(pattern: &str, body: &str) -> String {
    format!(
        "use std.regex\n\n\
         fn pieces(items: List<Untrusted<String>>) -> Untrusted<String> {{\n    \
             var out: Untrusted<String> = \"\"\n    \
             for item in items {{\n        \
                 out = \"{{out}}[{{item}}]\"\n    \
             }}\n    \
             out\n\
         }}\n\n\
         fn spans(items: List<regex.Match>) -> String {{\n    \
             var out = \"\"\n    \
             for m in items {{\n        \
                 out = \"{{out}} {{m.start}}..{{m.end}}\"\n    \
             }}\n    \
             out\n\
         }}\n\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n    \
             let re = match regex.compile(\"{pattern}\") {{\n        \
                 Ok(re) => re\n        \
                 Err(e) => {{\n            \
                     io.println(e.code)?\n            \
                     return Ok(())\n        \
                 }}\n    \
             }}\n{body}\n    Ok(())\n}}\n"
    )
}

#[test]
fn find_all_gives_the_matches_in_order_and_never_overlaps() {
    let src = program(
        "\\\\w+=\\\\d*",
        "    io.println(spans(re.find_all(\"a=1, b=, c=33\")))?\n    io.println(spans(re.find_all(\"none here\")))?",
    );
    assert_runs(&src, &[], " 0..3 5..7 9..13\n\n");
}

#[test]
fn an_empty_match_moves_on_one_character_and_never_follows_a_match_directly() {
    // `a*` on `baaac`: empty at 0, `aaa` at 1..4, and no empty match at 4,
    // where the last one ended; then the empty match at the end.
    let src = program(
        "a*",
        "    io.println(spans(re.find_all(\"baaac\")))?\n    io.println(spans(re.find_all(\"é\")))?\n    io.println(spans(re.find_all(\"\")))?",
    );
    assert_runs(&src, &[], " 0..0 1..4 5..5\n 0..0 2..2\n 0..0\n");
}

#[test]
fn split_cuts_between_the_matches() {
    let src = program(
        ",\\\\s*",
        "    io.println(pieces(re.split(\"a, b,c,  d\")))?\n    io.println(pieces(re.split(\"abc\")))?\n    io.println(pieces(re.split(\",a,\")))?\n    io.println(pieces(re.split(\"\")))?",
    );
    assert_runs(&src, &[], "[a][b][c][d]\n[abc]\n[][a][]\n[]\n");
}

#[test]
fn split_on_an_empty_match_cuts_between_characters() {
    let src = program("", "    io.println(pieces(re.split(\"aé\")))?");
    assert_runs(&src, &[], "[][a][é][]\n");
}

#[test]
fn replace_reads_numbered_and_named_groups_and_a_dollar_pair() {
    let src = program(
        "(?<k>\\\\w+)=(\\\\d*)",
        "    for template in [\"$\\{k\\}:$2\", \"[$0]\", \"$$\", \"$2$1\", \"$\\{1\\}0\", \"\"] {\n        match re.replace_all(\"a=1 b=22\", template) {\n            Ok(done) => { io.println(done)? }\n            Err(e) => { io.println(e.code)? }\n        }\n    }\n    match re.replace(\"a=1 b=22\", \"<$1>\") {\n        Ok(done) => { io.println(done)? }\n        Err(e) => { io.println(e.code)? }\n    }",
    );
    assert_runs(
        &src,
        &[],
        "a:1 b:22\n[a=1] [b=22]\n$ $\n1a 22b\na0 b0\n \n<a> b=22\n",
    );
}

#[test]
fn a_group_that_took_no_part_gives_no_text() {
    let src = program(
        "(a)|(b)",
        "    match re.replace_all(\"ab\", \"[$1|$2]\") {\n        Ok(done) => { io.println(done)? }\n        Err(e) => { io.println(e.code)? }\n    }",
    );
    assert_runs(&src, &[], "[a|][|b]\n");
}

#[test]
fn replace_literal_puts_the_text_in_as_it_is() {
    let src = program(
        "b",
        "    io.println(re.replace_literal(\"abcb\", \"$1\"))?\n    io.println(re.replace_all_literal(\"abcb\", \"$1\"))?\n    io.println(re.replace_all_literal(\"xyz\", \"-\"))?",
    );
    assert_runs(&src, &[], "a$1cb\na$1c$1\nxyz\n");
}

#[test]
fn captures_gives_the_whole_match_the_groups_and_the_names() {
    let src = program(
        "(?<year>\\\\d{4})-(?<month>\\\\d{2})(-(?<day>\\\\d{2}))?",
        "    match re.captures(\"on 2026-11\") {\n        Some(c) => {\n            let n = c.len()\n            io.println(\"groups {n}\")?\n            match c.name(\"year\") {\n                Some(g) => { io.println(\"year {g.text} {g.start}\")? }\n                None => { io.println(\"no year\")? }\n            }\n            match c.name(\"day\") {\n                Some(g) => { io.println(\"day {g.text}\")? }\n                None => { io.println(\"no day\")? }\n            }\n            match c.name(\"nope\") {\n                Some(g) => { io.println(\"nope {g.text}\")? }\n                None => { io.println(\"no nope\")? }\n            }\n            match c.get(9) {\n                Some(g) => { io.println(\"nine {g.text}\")? }\n                None => { io.println(\"no nine\")? }\n            }\n            let names = \",\".join(re.group_names())\n            io.println(names)?\n        }\n        None => { io.println(\"none\")? }\n    }",
    );
    // The pattern has `\{4\}` escaped for Oska in `program`'s caller.
    let src = src
        .replace("\\\\d{4}", "\\\\d\\{4\\}")
        .replace("\\\\d{2}", "\\\\d\\{2\\}");
    assert_runs(
        &src,
        &[],
        "groups 4\nyear 2026 3\nno day\nno nope\nno nine\nyear,month,,day\n",
    );
}

#[test]
fn matches_of_text_with_multi_byte_characters_report_byte_offsets() {
    let src = program("é+", "    io.println(spans(re.find_all(\"aééb é\")))?");
    assert_runs(&src, &[], " 1..5 7..9\n");
}
