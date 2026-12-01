// SPDX-License-Identifier: Apache-2.0
//! The property tables of `std.regex` (#948, spec #945, ADR 0044) are the
//! Unicode data of the pinned Rust (`rust-toolchain.toml`): each table in
//! `std/regex.osk` lists, as ranges, exactly the characters for which the
//! matching `char` method is true, for every code point. A hand edit to a
//! table, or a Rust upgrade that `scripts/bump-rust.sh` did not follow with
//! new tables, fails here.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

const SOURCE: &str = include_str!("../src/std/regex.osk");

/// The ranges `fn <name>() -> String` holds, as (first, last) pairs.
fn table(name: &str) -> Vec<(u32, u32)> {
    let head = format!("fn {name}() -> String {{\n    \"");
    let start = SOURCE.find(&head).unwrap_or_else(|| panic!("fn {name}")) + head.len();
    let text = &SOURCE[start..start + SOURCE[start..].find('"').expect("its end")];
    assert_eq!(text.len() % 12, 0, "{name}: records are 12 digits");
    assert!(
        text.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{name}: lower-case hex digits only"
    );
    let hex = |at: usize| u32::from_str_radix(&text[at..at + 6], 16).expect("hex digits");
    let ranges: Vec<(u32, u32)> = (0..text.len() / 12)
        .map(|i| (hex(i * 12), hex(i * 12 + 6)))
        .collect();
    for pair in ranges.windows(2) {
        assert!(
            pair[0].1 + 1 < pair[1].0,
            "{name}: ranges are ascending and never touch (U+{:X})",
            pair[1].0
        );
    }
    ranges
}

/// Whether every code point is in `name`'s table exactly when `has` says so.
fn assert_table_is(name: &str, has: impl Fn(char) -> bool) {
    let ranges = table(name);
    let mut next = 0;
    for cp in 0..=0x10FFFFu32 {
        while next < ranges.len() && ranges[next].1 < cp {
            next += 1;
        }
        let listed = next < ranges.len() && ranges[next].0 <= cp;
        let expected = char::from_u32(cp).is_some_and(&has);
        assert_eq!(listed, expected, "{name}: U+{cp:X}");
    }
}

#[test]
fn the_alphabetic_table_is_rusts_for_every_code_point() {
    assert_table_is("alphabetic_table", char::is_alphabetic);
}

#[test]
fn the_numeric_table_is_rusts_for_every_code_point() {
    assert_table_is("numeric_table", char::is_numeric);
}

#[test]
fn the_lowercase_table_is_rusts_for_every_code_point() {
    assert_table_is("lowercase_table", char::is_lowercase);
}

#[test]
fn the_uppercase_table_is_rusts_for_every_code_point() {
    assert_table_is("uppercase_table", char::is_uppercase);
}

#[test]
fn the_white_space_table_is_rusts_for_every_code_point() {
    assert_table_is("white_space_table", char::is_whitespace);
}

#[test]
fn the_control_table_is_rusts_for_every_code_point() {
    assert_table_is("control_table", char::is_control);
}

#[test]
fn the_unicode_version_the_adr_names_is_the_pinned_rusts() {
    // ADR 0044 names the version; a Rust upgrade changes both.
    assert_eq!(char::UNICODE_VERSION, (18, 0, 0));
}
