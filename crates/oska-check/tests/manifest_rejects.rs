// SPDX-License-Identifier: Apache-2.0
//! `oska.toml` text the parser refuses (#1147): each way a table header, a
//! key, a value, an escape or an array is wrong gives its own code and
//! says what to change, and the fix of an unapproved dependency lands
//! where `[approved]` is. Also the order of two versions.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

use oska_check::{compare_semver, parse_manifest, Manifest};
use oska_syntax::Diagnostic;
use std::cmp::Ordering;

fn parse(text: &str) -> Result<Manifest, Vec<Diagnostic>> {
    parse_manifest("oska.toml", text)
}

/// The `(code, message, spanned text)` of each diagnostic of `text`.
fn refused(text: &str) -> Vec<(&'static str, String, String)> {
    parse(text)
        .expect_err(text)
        .into_iter()
        .map(|d| {
            (
                d.code,
                d.message,
                text[d.span.start..d.span.end].to_string(),
            )
        })
        .collect()
}

/// The one diagnostic `text` gives, as its code, message and spanned text.
fn one(text: &str) -> (&'static str, String, String) {
    let mut all = refused(text);
    assert_eq!(all.len(), 1, "{text:?}: {all:#?}");
    all.remove(0)
}

/// The first diagnostic `text` gives, as its code, message and spanned
/// text; others, such as a key left unpaired, may follow.
fn first(text: &str) -> (&'static str, String, String) {
    refused(text).remove(0)
}

const PACKAGE: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";

fn after_package(rest: &str) -> String {
    format!("{PACKAGE}{rest}")
}

// ---- Table headers --------------------------------------------------------------

#[test]
fn a_dotted_table_header_is_unsupported_and_names_the_dotted_key() {
    let (code, message, text) = one(&after_package("[a.b]\n"));
    assert_eq!(code, "E0401");
    assert!(message.contains("dotted keys"), "{message}");
    assert_eq!(text, "a.b");
}

#[test]
fn a_quoted_table_header_is_unsupported() {
    for header in ["[\"a\"]", "['a']"] {
        let (code, message, _) = one(&after_package(&format!("{header}\n")));
        assert_eq!(code, "E0401", "{header}");
        assert!(message.contains("quoted keys"), "{message}");
    }
}

#[test]
fn a_table_header_with_no_name_or_a_bad_name_is_a_syntax_error() {
    for header in ["[]", "[ ]", "[a b]", "[a!]"] {
        let (code, message, _) = one(&after_package(&format!("{header}\n")));
        assert_eq!(code, "E0400", "{header}");
        assert!(
            message.contains("letters, digits, `_` and `-`"),
            "{message}"
        );
    }
}

#[test]
fn text_after_a_table_header_is_a_syntax_error_naming_that_text() {
    let (code, message, text) = one("[package] oops\nname = \"demo\"\nversion = \"0.1.0\"\n");
    assert_eq!(code, "E0400");
    assert!(message.contains("after a table header"), "{message}");
    assert_eq!(text, "oops");
    // A comment after it is fine.
    assert!(parse("[package] # fine\nname = \"demo\"\nversion = \"0.1.0\"\n").is_ok());
}

// ---- Keys -----------------------------------------------------------------------

#[test]
fn a_line_that_is_not_a_key_or_a_header_is_a_syntax_error_and_the_next_line_is_read() {
    let text = "[package]\n= \"x\"\nname = \"demo\"\nversion = \"0.1.0\"\n";
    let (code, message, _) = one(text);
    assert_eq!(code, "E0400");
    assert!(message.contains("expected a key"), "{message}");
}

#[test]
fn a_key_with_no_equals_sign_is_a_syntax_error_naming_the_key() {
    let (code, message, text) = first("[package]\nname \"demo\"\nversion = \"0.1.0\"\n");
    assert_eq!(code, "E0400");
    assert!(message.contains("expected `=`"), "{message}");
    assert_eq!(text, "name");
}

#[test]
fn a_dotted_key_is_unsupported_and_does_not_also_report_the_key_missing() {
    let (code, message, text) = one("[package]\nname.first = \"x\"\nversion = \"0.1.0\"\n");
    assert_eq!(code, "E0401");
    assert!(message.contains("dotted keys"), "{message}");
    assert_eq!(text, "name.first");
}

#[test]
fn a_package_key_whose_value_is_refused_is_not_also_reported_missing() {
    let (code, _, _) = one("[package]\nname = 5\nversion = \"0.1.0\"\n");
    assert_eq!(code, "E0401");
}

// ---- Values ---------------------------------------------------------------------

#[test]
fn a_key_with_no_value_is_a_syntax_error() {
    for text in [
        "[package]\nname =\nversion = \"0.1.0\"\n",
        "[package]\nname = # none\nversion = \"0.1.0\"\n",
    ] {
        let (code, message, _) = one(text);
        assert_eq!(code, "E0400", "{text:?}");
        assert!(message.contains("expected a value"), "{message}");
    }
}

#[test]
fn a_value_that_is_not_a_string_names_the_toml_feature_it_is() {
    let cases = [
        ("true", "booleans"),
        ("false", "booleans"),
        ("1979-05-27", "dates"),
        ("07:32:00", "dates"),
        ("1.5", "floats"),
        ("1e3", "floats"),
        ("inf", "floats"),
        ("-nan", "floats"),
        ("42", "integers"),
        ("+7", "integers"),
        ("-7", "integers"),
    ];
    for (value, feature) in cases {
        let (code, message, spanned) =
            one(&format!("[package]\nname = {value}\nversion = \"0.1.0\"\n"));
        assert_eq!(code, "E0401", "{value}");
        assert!(
            message.contains(&format!("does not support {feature}")),
            "{value}: {message}"
        );
        assert_eq!(spanned, value);
    }
}

#[test]
fn an_unquoted_word_is_a_syntax_error_naming_it() {
    let (code, message, spanned) = one("[package]\nname = demo\nversion = \"0.1.0\"\n");
    assert_eq!(code, "E0400");
    assert!(
        message.contains("expected a quoted string, found `demo`"),
        "{message}"
    );
    assert_eq!(spanned, "demo");
}

#[test]
fn an_inline_table_is_unsupported() {
    let (code, message, _) = first(&after_package("[dependencies]\nx = { a = 1 }\n"));
    assert_eq!(code, "E0401");
    assert!(message.contains("inline tables"), "{message}");
}

// ---- Escapes --------------------------------------------------------------------

/// The text of the one approved kind `value`, as the manifest read it:
/// not a kind, so the refusal quotes it.
fn read_as(value: &str) -> String {
    let text = after_package(&format!(
        "[dependencies]\nj = \"github.com/a/j@1.0.0\"\n[approved]\nj = [{value}]\n"
    ));
    let d = parse(&text).expect_err(&text).remove(0);
    assert_eq!(d.code, "E0415", "{}", d.message);
    let quoted = d.message.strip_prefix('`').expect("a quoted kind");
    quoted[..quoted
        .find("` is not a capability kind")
        .expect("the refusal")]
        .to_string()
}

/// The codes of the diagnostics of a package named with `escaped`.
fn escape_codes(escaped: &str) -> Vec<&'static str> {
    match parse(&format!(
        "[package]\nname = \"{escaped}\"\nversion = \"0.1.0\"\n"
    )) {
        Ok(_) => vec![],
        Err(d) => d.iter().map(|d| d.code).collect(),
    }
}

#[test]
fn every_escape_of_a_basic_string_is_read() {
    for (escape, c) in [
        ("\\\"", '"'),
        ("\\\\", '\\'),
        ("\\n", '\n'),
        ("\\t", '\t'),
        ("\\r", '\r'),
        ("\\b", '\u{8}'),
        ("\\f", '\u{c}'),
        ("\\u0041", 'A'),
        ("\\U0001F600", '\u{1F600}'),
    ] {
        assert_eq!(
            read_as(&format!("\"a{escape}b\"")),
            format!("a{c}b"),
            "{escape}"
        );
    }
}

#[test]
fn a_literal_string_keeps_its_backslashes() {
    assert_eq!(read_as("'a\\nb'"), "a\\nb");
}

#[test]
fn an_escape_that_is_not_one_is_refused_as_a_syntax_error() {
    for bad in ["\\q", "\\u12", "\\uZZZZ", "\\ud800", "\\U00110000"] {
        assert_eq!(escape_codes(&format!("a{bad}b")), ["E0400"], "{bad}");
    }
}

// ---- Arrays ---------------------------------------------------------------------

#[test]
fn an_array_that_is_not_closed_is_a_syntax_error_at_the_end_of_the_text() {
    let text = after_package("[dependencies]\n[approved]\njson = [\"Fs\"");
    let (code, message, _) = first(&text);
    assert_eq!(code, "E0400");
    assert!(message.contains("array is not closed"), "{message}");
}

#[test]
fn an_array_in_an_array_is_unsupported() {
    let (code, message, _) = first(&after_package("[approved]\njson = [[\"Fs\"]]\n"));
    assert_eq!(code, "E0401");
    assert!(message.contains("nested arrays"), "{message}");
}

#[test]
fn an_array_item_that_is_not_a_string_is_refused_and_the_other_items_are_read() {
    let text = after_package("[approved]\njson = [\"Fs\", 5, \"Net\"]\n");
    let all = refused(&text);
    assert_eq!(all[0].0, "E0401", "{all:#?}");
    assert!(all[0].1.contains("integers"), "{}", all[0].1);
    assert_eq!(all[0].2, "5");
}

#[test]
fn an_array_item_that_is_a_bare_word_is_a_syntax_error() {
    let (code, message, _) = first(&after_package("[approved]\njson = [Fs]\n"));
    assert_eq!(code, "E0400");
    assert!(
        message.contains("expected a quoted string, found `Fs`"),
        "{message}"
    );
}

#[test]
fn an_approval_whose_value_is_refused_still_counts_as_given() {
    // The dependency is approved by a key that failed, so the pairing
    // check adds no `E0415` on top of the value's own error.
    let text = after_package(
        "[dependencies]\njson = \"github.com/acme/json@1.0.0\"\n[approved]\njson = 5\n",
    );
    let all = refused(&text);
    assert_eq!(all.len(), 1, "{all:#?}");
    assert_eq!(all[0].0, "E0401");
}

// ---- The fix of a dependency with no approval -----------------------------------

/// The text after the only fix of the only `E0415` of `text`.
fn after_fix(text: &str) -> String {
    let diagnostics = parse(text).expect_err(text);
    let d = diagnostics
        .iter()
        .find(|d| d.code == "E0415")
        .unwrap_or_else(|| panic!("no E0415: {diagnostics:#?}"));
    let fix = d.fix.as_ref().expect("a fix");
    oska_syntax::edits::apply(text, &fix.edits).expect("the edits apply")
}

#[test]
fn the_approval_of_a_dependency_is_added_at_the_end_of_a_file_with_no_approved_table() {
    let text = after_package("[dependencies]\njson = \"github.com/acme/json@1.0.0\"\n");
    let fixed = after_fix(&text);
    assert_eq!(fixed, format!("{text}\n[approved]\njson = []\n"));
    parse(&fixed).expect("the fixed manifest parses");
}

#[test]
fn the_approval_follows_a_file_with_no_final_newline_after_a_blank_line() {
    let text = after_package("[dependencies]\njson = \"github.com/acme/json@1.0.0\"");
    let fixed = after_fix(&text);
    assert_eq!(fixed, format!("{text}\n\n[approved]\njson = []\n"));
    parse(&fixed).expect("the fixed manifest parses");
}

#[test]
fn the_approval_goes_under_an_existing_approved_table() {
    let text = after_package(
        "[dependencies]\njson = \"github.com/acme/json@1.0.0\"\nfmt = \"github.com/acme/fmt@1.0.0\"\n[approved]\nfmt = []\n",
    );
    let fixed = after_fix(&text);
    assert!(
        fixed.ends_with("[approved]\njson = []\nfmt = []\n"),
        "{fixed}"
    );
    parse(&fixed).expect("the fixed manifest parses");
}

#[test]
fn an_approved_header_on_the_last_line_without_a_newline_gets_one() {
    let text = after_package("[dependencies]\njson = \"github.com/acme/json@1.0.0\"\n[approved]");
    let fixed = after_fix(&text);
    assert!(fixed.ends_with("[approved]\njson = []\n"), "{fixed:?}");
    parse(&fixed).expect("the fixed manifest parses");
}

// ---- The order of two versions --------------------------------------------------

#[test]
fn versions_order_by_number_then_a_release_beats_its_pre_releases() {
    assert_eq!(compare_semver("1.2.3", "1.10.0"), Ordering::Less);
    assert_eq!(compare_semver("2.0.0", "1.99.99"), Ordering::Greater);
    assert_eq!(compare_semver("1.0.0", "1.0.0"), Ordering::Equal);
    assert_eq!(compare_semver("1.0.0", "1.0.0-rc.1"), Ordering::Greater);
    assert_eq!(compare_semver("1.0.0-rc.1", "1.0.0"), Ordering::Less);
    // Build metadata is not part of the order.
    assert_eq!(compare_semver("1.0.0+a", "1.0.0+b"), Ordering::Equal);
}

#[test]
fn pre_release_identifiers_order_as_semver_says() {
    // From the SemVer 2.0.0 text, in order.
    let ordered = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
    ];
    for (i, a) in ordered.iter().enumerate() {
        for (j, b) in ordered.iter().enumerate() {
            assert_eq!(compare_semver(a, b), i.cmp(&j), "{a} against {b}");
        }
    }
}
