// SPDX-License-Identifier: Apache-2.0
//! The lockfile's refusals, one case for each error code and each way the
//! strict JSON reader says no (#1147): the diagnostics that name
//! `oska.lock`, the escapes the writer and the reader agree on, and the
//! malformed text the reader turns away with `E0426`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::{
    lock_unwritable, lock_would_change, lockfile_unreadable, LockEntry, Lockfile, LOCKFILE_PATH,
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn entry(url: &str, authority: &[&str]) -> LockEntry {
    LockEntry {
        url: url.to_string(),
        version: "1.0.0".to_string(),
        edition: "2026".to_string(),
        commit: COMMIT.to_string(),
        sha256: SHA.to_string(),
        authority: authority.iter().map(|s| s.to_string()).collect(),
    }
}

/// A lockfile text with one package whose `url` field is `url_json`, a
/// JSON value, and whose `authority` is the JSON `authority`.
fn text_with(url_json: &str, authority: &str) -> String {
    format!(
        "{{\"format\": 2, \"packages\": [{{\"url\": {url_json}, \"version\": \"1\", \
         \"edition\": \"2026\", \"commit\": \"{COMMIT}\", \"sha256\": \"{SHA}\", \"authority\": {authority}}}]}}"
    )
}

/// The message of the `E0426` that `text` gives.
fn malformed(text: &str) -> String {
    let d = Lockfile::parse(text).expect_err(text);
    assert_eq!(d.code, "E0426", "{text}: {}", d.message);
    d.message
}

// ---- The diagnostics the commands give ------------------------------------------

#[test]
fn an_unreadable_lockfile_is_e0426_naming_the_file_and_the_reason() {
    let d = lockfile_unreadable("it is a directory");
    assert_eq!(d.code, "E0426");
    assert_eq!(d.location.expect("a file").path, LOCKFILE_PATH);
    assert!(d.message.contains("cannot be read: it is a directory"));
    assert!(d.message.contains("delete it"), "{}", d.message);
}

#[test]
fn a_lock_that_would_change_under_locked_is_e0435_naming_the_change() {
    let d = lock_would_change("a new package `github.com/acme/json`");
    assert_eq!(d.code, "E0435");
    assert_eq!(d.location.expect("a file").path, LOCKFILE_PATH);
    assert!(
        d.message
            .contains("would change (a new package `github.com/acme/json`)"),
        "{}",
        d.message
    );
    assert!(d.message.contains("--locked"), "{}", d.message);
}

#[test]
fn a_lock_that_cannot_be_written_is_e0436_naming_the_reason() {
    let d = lock_unwritable("permission denied");
    assert_eq!(d.code, "E0436");
    assert_eq!(d.location.expect("a file").path, LOCKFILE_PATH);
    assert!(d.message.contains("cannot be written: permission denied"));
}

// ---- The writer's escapes -------------------------------------------------------

#[test]
fn text_with_quotes_backslashes_and_control_characters_is_escaped_and_read_back() {
    let url = "a\"b\\c\nd\re\tf\u{1}g";
    let lock = Lockfile::new(vec![entry(url, &["Fs"])]);
    let written = lock.write();
    assert!(
        written.contains(r#""url": "a\"b\\c\nd\re\tf\u0001g","#),
        "{written}"
    );
    assert_eq!(Lockfile::parse(&written).expect("read back"), lock);
}

#[test]
fn authority_kinds_are_written_one_to_a_line_and_read_back_sorted() {
    let lock = Lockfile::new(vec![entry("u", &["Fs", "Net"])]);
    let written = lock.write();
    assert!(
        written.contains("\"authority\": [\n        \"Fs\",\n        \"Net\"\n      ]"),
        "{written}"
    );
    assert_eq!(
        Lockfile::parse(&written).expect("read").packages[0].authority,
        ["Fs", "Net"]
    );
}

#[test]
fn the_reader_takes_every_json_escape_of_a_text() {
    let text = text_with(r#""a\"\\\/\n\r\t\b\fAéz""#, "[]");
    let lock = Lockfile::parse(&text).expect("escapes");
    assert_eq!(
        lock.packages[0].url,
        "a\"\\/\n\r\t\u{8}\u{c}A\u{e9}z".to_string()
    );
}

#[test]
fn a_package_is_found_by_its_url_and_version() {
    let lock = Lockfile::new(vec![entry("github.com/acme/json", &[])]);
    assert!(lock.entry("github.com/acme/json", "1.0.0").is_some());
    assert!(lock.entry("github.com/acme/json", "1.0.1").is_none());
    assert!(lock.entry("github.com/acme/other", "1.0.0").is_none());
}

#[test]
fn the_same_package_at_two_versions_is_listed_by_version() {
    let mut newer = entry("u", &[]);
    newer.version = "2.0.0".into();
    let lock = Lockfile::new(vec![newer, entry("u", &[])]);
    let versions: Vec<&str> = lock.packages.iter().map(|e| e.version.as_str()).collect();
    assert_eq!(versions, ["1.0.0", "2.0.0"]);
    assert_eq!(Lockfile::parse(&lock.write()).expect("read"), lock);
}

// ---- Text the reader refuses ----------------------------------------------------

#[test]
fn a_text_that_is_not_closed_is_refused() {
    assert!(malformed("{\"format").contains("not closed"));
    assert!(malformed("{\"format\\").contains("not closed"));
}

#[test]
fn a_bad_unicode_escape_or_unknown_escape_is_refused() {
    assert!(malformed(&text_with(r#""\u12""#, "[]")).contains("bad `\\u` escape"));
    assert!(malformed(&text_with(r#""\uZZZZ""#, "[]")).contains("bad `\\u` escape"));
    // A lone surrogate is not a character.
    assert!(malformed(&text_with(r#""\ud800""#, "[]")).contains("bad `\\u` escape"));
    assert!(malformed(&text_with(r#""\q""#, "[]")).contains("unknown escape"));
}

#[test]
fn a_raw_control_character_in_a_text_is_refused() {
    assert!(malformed(&text_with("\"a\nb\"", "[]")).contains("control character"));
}

#[test]
fn a_number_with_a_leading_zero_or_too_large_is_refused() {
    assert!(malformed("{\"format\": 01, \"packages\": []}").contains("leading zero"));
    assert!(
        malformed("{\"format\": 99999999999999999999999, \"packages\": []}").contains("too large")
    );
}

#[test]
fn text_where_a_value_should_be_is_refused() {
    assert!(malformed("{\"format\": }").contains("unexpected text"));
    assert!(malformed("{\"format\": -1, \"packages\": []}").contains("unexpected text"));
    assert!(malformed("{\"format\": true, \"packages\": []}").contains("unexpected text"));
}

#[test]
fn nesting_deeper_than_sixteen_levels_is_refused() {
    let deep = format!("{}{}", "[".repeat(17), "]".repeat(17));
    assert!(malformed(&deep).contains("nested too deeply"));
    let ok = format!("{}{}", "[".repeat(16), "]".repeat(16));
    assert!(malformed(&ok).contains("not a JSON object"));
}

#[test]
fn a_missing_colon_comma_or_bracket_is_refused() {
    assert!(malformed("{\"format\" 1}").contains("expected `:`"));
    assert!(malformed("{\"format\": 1 \"packages\": []}").contains("expected `,` or `}`"));
    assert!(malformed("{\"format\": 2, \"packages\": [}").contains("unexpected text"));
    assert!(malformed("{\"format\": 2, \"packages\": [{} {}]}").contains("expected `,` or `]`"));
    assert!(malformed("{\"format\": 2, \"packages\":").contains("unexpected text"));
    assert!(malformed("{1: 2}").contains("expected `\"`"));
    assert!(malformed("{").contains("expected `\"`"));
}

#[test]
fn an_empty_object_is_not_a_lockfile() {
    assert!(malformed("{}").contains("`format` is missing"));
}

#[test]
fn a_format_that_is_not_a_number_is_refused() {
    assert!(malformed("{\"format\": \"1\", \"packages\": []}").contains("`format` is missing"));
}

#[test]
fn packages_that_are_not_a_list_of_objects_are_refused() {
    assert!(malformed("{\"format\": 2, \"packages\": {}}").contains("`packages` is not a list"));
    assert!(malformed("{\"format\": 2, \"packages\": [1]}").contains("not an object"));
}

#[test]
fn a_key_twice_or_unknown_or_missing_is_refused_naming_it() {
    assert!(malformed("{\"format\": 2, \"format\": 2, \"packages\": []}").contains("given twice"));
    assert!(malformed("{\"format\": 2, \"packages\": [], \"x\": 1}")
        .contains("`x` is not a key of a lockfile"));
    let no_url = text_with("\"u\"", "[]").replace("\"url\": \"u\", ", "");
    assert!(malformed(&no_url).contains("`url` is missing"));
    let extra = text_with("\"u\"", "[]").replace("\"url\"", "\"link\"");
    assert!(malformed(&extra).contains("`link` is not a key"));
}

#[test]
fn a_package_field_that_is_empty_or_not_a_text_is_refused() {
    assert!(malformed(&text_with("\"\"", "[]")).contains("`url` is missing or not a text"));
    assert!(malformed(&text_with("5", "[]")).contains("`url` is missing or not a text"));
}

#[test]
fn a_commit_or_hash_of_the_wrong_length_is_refused() {
    let short = text_with("\"u\"", "[]").replace(COMMIT, &COMMIT[..39]);
    assert!(malformed(&short).contains("`commit` is not 40 lowercase hex digits"));
    let long = text_with("\"u\"", "[]").replace(SHA, &format!("{SHA}0"));
    assert!(malformed(&long).contains("`sha256` is not 64 lowercase hex digits"));
}

#[test]
fn an_authority_that_is_not_a_list_of_texts_is_refused() {
    assert!(malformed(&text_with("\"u\"", "\"Fs\"")).contains("`authority` is not a list"));
    assert!(malformed(&text_with("\"u\"", "[1]")).contains("`authority` entry is not a text"));
}

#[test]
fn an_authority_with_a_repeat_or_out_of_order_is_refused() {
    let repeat = text_with("\"u\"", "[\"Fs\", \"Fs\"]");
    assert!(malformed(&repeat).contains("not sorted without repeats"));
    let unsorted = text_with("\"u\"", "[\"Net\", \"Fs\"]");
    assert!(malformed(&unsorted).contains("not sorted without repeats"));
}

#[test]
fn white_space_between_tokens_is_allowed_and_text_after_the_document_is_not() {
    let spaced = "\t{ \"format\" :\r\n2 , \"packages\" : [ ] }\n";
    assert!(Lockfile::parse(spaced).expect("spaced").packages.is_empty());
    assert!(malformed("{\"format\": 2, \"packages\": []} {}").contains("text after the JSON"));
}

#[test]
fn another_format_names_the_format_it_found() {
    let d = Lockfile::parse("{\"format\": 0, \"packages\": []}").expect_err("format 0");
    assert_eq!(d.code, "E0427");
    assert!(d.message.contains("format 0"), "{}", d.message);
}
