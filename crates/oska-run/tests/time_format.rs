// SPDX-License-Identifier: Apache-2.0
//! `std.time` RFC 3339 and ISO 8601 formatting and parsing (spec #937,
//! ticket #941): a closed grammar, the byte offset of the first problem,
//! linear and bounded work, and the trust flag of parsed text. Every
//! program also runs natively.

mod common;

use common::{assert_refused, assert_runs};

fn main_with(body: &str) -> String {
    format!("use std.time\n\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n")
}

#[test]
fn rfc_3339_text_round_trips_and_other_forms_are_formatted_one_way() {
    let body = r#"    let inputs = ["2026-11-29T07:06:04Z", "2026-11-29T07:06:04.5Z", "2026-11-29t07:06:04.123456789z", "2026-11-29T01:06:04.050-06:00", "2026-11-29T12:36:04+05:30", "0001-01-01T00:00:00Z", "9999-12-31T23:59:59.999Z", "2026-02-28T23:59:59-18:00", "2000-02-29T00:00:00+18:00", "2026-11-29T07:06:04-00:00"]
    for text in inputs {
        match time.parse_rfc3339(text) {
            Ok(p) => {
                match p.to_rfc3339() {
                    Ok(out) => io.println("{out}")?
                    Err(x) => io.println("{x.code}")?
                }
            }
            Err(x) => io.println("{x.code} {x.offset}")?
        }
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "2026-11-29T07:06:04.000Z\n2026-11-29T07:06:04.500Z\n2026-11-29T07:06:04.123Z\n2026-11-29T01:06:04.050-06:00\n2026-11-29T12:36:04.000+05:30\n0001-01-01T00:00:00.000Z\n9999-12-31T23:59:59.999Z\n2026-02-28T23:59:59.000-18:00\n2000-02-29T00:00:00.000+18:00\n2026-11-29T07:06:04.000Z\n",
    );
}

#[test]
fn the_other_forms_parse_and_format() {
    let body = r#"    match time.parse_date("2026-11-29") {
        Ok(d) => {
            let t = d.to_iso()
            io.println("{t}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match time.parse_time("07:06:04.25") {
        Ok(t) => {
            let s = t.to_iso()
            io.println("{s}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match time.parse_datetime("2026-11-29T07:06:04") {
        Ok(d) => {
            let s = d.to_iso()
            io.println("{s}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match time.parse_instant("2026-11-29T01:06:04.5-06:00") {
        Ok(i) => {
            let ms = i.to_millis()
            let s = i.to_rfc3339()
            io.println("{ms} {s}")?
            match i.to_rfc3339_at(time.Offset.of_hours_minutes(9, 0).unwrap_or(time.Offset.utc())) {
                Ok(t) => io.println("{t}")?
                Err(x) => io.println("{x.code}")?
            }
        }
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "2026-11-29\n07:06:04.250\n2026-11-29T07:06:04.000\n1795935964500 2026-11-29T07:06:04.500Z\n2026-11-29T16:06:04.500+09:00\n",
    );
}

#[test]
fn text_outside_the_grammar_is_refused_with_the_byte_offset_of_the_first_problem() {
    // (input, code, offset)
    let cases: &[(&str, &str, i64)] = &[
        ("", "time.syntax", 0),
        ("2026", "time.syntax", 4),
        ("2026-11-29", "time.syntax", 10),
        ("2026-11-29T", "time.syntax", 11),
        ("2026-11-29T07:06", "time.syntax", 16),
        ("2026-11-29T07:06:04", "time.syntax", 19),
        ("2026-11-29T07:06:04.", "time.syntax", 20),
        ("2026-11-29 07:06:04Z", "time.syntax", 10),
        ("20261129T070604Z", "time.syntax", 4),
        ("26-11-29T07:06:04Z", "time.syntax", 0),
        ("2026/11/29T07:06:04Z", "time.syntax", 4),
        ("2026-1-29T07:06:04Z", "time.syntax", 5),
        ("2026-11-29T7:06:04Z", "time.syntax", 11),
        ("2026-11-29T07:06:04ZZ", "time.syntax", 20),
        ("2026-11-29T07:06:04Z ", "time.syntax", 20),
        (" 2026-11-29T07:06:04Z", "time.syntax", 0),
        ("2026-11-29T07:06:04+0530", "time.syntax", 22),
        ("2026-11-29T07:06:04+5:30", "time.syntax", 20),
        ("2026-11-29T07:06:04.1234567890Z", "time.syntax", 29),
        ("2026-13-29T07:06:04Z", "time.date", 5),
        ("2026-00-29T07:06:04Z", "time.date", 5),
        ("2026-02-29T07:06:04Z", "time.date", 8),
        ("2026-04-31T07:06:04Z", "time.date", 8),
        ("2026-11-00T07:06:04Z", "time.date", 8),
        ("0000-01-01T00:00:00Z", "time.range", 0),
        ("2026-11-29T24:00:00Z", "time.time", 11),
        ("2026-11-29T07:60:00Z", "time.time", 14),
        ("2026-11-29T23:59:60Z", "time.time", 17),
        ("2026-11-29T07:06:04+18:01", "time.offset", 20),
        ("2026-11-29T07:06:04+19:00", "time.offset", 20),
        ("2026-11-29T07:06:04+05:60", "time.offset", 23),
        ("9999-12-31T23:59:59.999-01:00", "time.range", -1),
    ];
    let list: Vec<String> = cases.iter().map(|(t, _, _)| format!("{t:?}")).collect();
    let body = format!(
        r#"    let inputs = [{}]
    for text in inputs {{
        match time.parse_instant(text) {{
            Ok(i) => io.println("ok")?
            Err(x) => io.println("{{x.code}} {{x.offset}}")?
        }}
    }}"#,
        list.join(", ")
    );
    let mut expected = String::new();
    for (_, code, offset) in cases {
        expected += &format!("{code} {offset}\n");
    }
    assert_runs(&main_with(&body), &[], &expected);
}

#[test]
fn an_offset_with_seconds_cannot_be_written_in_rfc_3339() {
    let body = r#"    let odd = time.Offset.of_seconds(1234).unwrap_or(time.Offset.utc())
    let dt = time.DateTime.of(time.Date.epoch(), time.TimeOfDay.midnight())
    match dt.to_rfc3339(odd) {
        Ok(t) => io.println("{t}")?
        Err(x) => io.println("{x.code}")?
    }
    let neg = time.Offset.of_seconds(-5400).unwrap_or(time.Offset.utc())
    match dt.to_rfc3339(neg) {
        Ok(t) => io.println("{t}")?
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "time.offset\n1970-01-01T00:00:00.000-01:30\n",
    );
}

#[test]
fn input_longer_than_the_cap_is_refused_at_the_cap_without_being_read() {
    // A megabyte of digits is refused at byte 64: the cost does not grow
    // with the input.
    let body = r#"    let big = "1".repeat(1000000)
    match time.parse_date(big) {
        Ok(d) => io.println("ok")?
        Err(x) => io.println("{x.code} {x.offset}")?
    }
    let edge = "2026-11-29T07:06:04.1234567".repeat(2)
    match time.parse_rfc3339(edge) {
        Ok(d) => io.println("ok")?
        Err(x) => io.println("{x.code} {x.offset}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "time.syntax 64\ntime.syntax 29\n",
    );
}

#[test]
fn untrusted_text_is_parsed_but_cannot_reach_a_trusted_position_unchecked() {
    // The attack: a date string read from outside goes straight into a
    // function that takes trusted text. The checker refuses it (E0300), so
    // parsing it is the only way to use it, and parsing gives a typed value
    // that holds no text.
    let program = "use std.time\n\nfn trusted_only(text: String) -> Int {\n    text.len()\n}\n\nfn main(io: Stdout, args: Args) -> Result<(), IoError> {\n    let raw = args.get(1).unwrap_or(\"2026-11-29\")\n    let n = trusted_only(raw)\n    io.println(\"{n}\")?\n    Ok(())\n}\n";
    assert_refused(program, "E0300");
}

#[test]
fn a_parse_function_accepts_untrusted_and_trusted_text_and_gives_a_trusted_result() {
    let program = "use std.time\n\nfn when(raw: Untrusted<String>) -> String {\n    match time.parse_date(raw) {\n        Ok(d) => d.to_iso()\n        Err(x) => x.message\n    }\n}\n\nfn main(io: Stdout, args: Args) -> Result<(), IoError> {\n    let raw = args.get(1).unwrap_or(\"x\")\n    let a = when(raw)\n    let b = when(\"2026-11-29\")\n    io.println(\"{a} {b}\")?\n    Ok(())\n}\n";
    assert_runs(
        program,
        &["2026-02-30"],
        "month 2 of 2026 has 28 days; got day 30 2026-11-29\n",
    );
}

#[test]
fn an_error_never_repeats_the_input() {
    let body = r#"    let secret = "SECRET-TEXT-2026-11-29T07:06:04Z"
    match time.parse_rfc3339(secret) {
        Ok(d) => io.println("ok")?
        Err(x) => io.println("{x}")?
    }
    match time.zone("SECRET/Zone") {
        Ok(z) => io.println("ok")?
        Err(x) => io.println("{x}")?
    }"#;
    let src = main_with(body);
    let outcome = common::run_fake(&src, &[]);
    assert!(!outcome.stdout.contains("SECRET"), "{}", outcome.stdout);
    assert!(outcome.stdout.contains("time.syntax"), "{}", outcome.stdout);
    assert!(outcome.stdout.contains("time.zone"), "{}", outcome.stdout);
}
