// SPDX-License-Identifier: Apache-2.0
//! The `Bytes` operations of the prelude, run on the test host: the
//! results they give, the edges of each (empty, at the end, at the
//! limit) and the panic each refusal raises, with its code and span.

mod common;

use common::{assert_panics, assert_runs};

/// A program whose `main` runs `body` with `io` for output.
fn program(body: &str) -> String {
    format!("fn main(io: Stdout) {{\n{body}\n}}\n")
}

/// `setup`, then each of `exprs` printed on a line of its own. An
/// interpolation takes only a name, so each is bound first. An
/// expression that starts with `?` is a `Bool` and one that starts with
/// `#` an unsigned integer, each printed as text.
fn shown(setup: &str, exprs: &[&str]) -> String {
    let mut body = format!("{setup}\n");
    for (i, expr) in exprs.iter().enumerate() {
        let value = match expr.split_at(1) {
            ("?", flag) => format!("if {flag} {{ \"true\" }} else {{ \"false\" }}"),
            ("#", number) => format!("({number}).to_int()"),
            _ => (*expr).to_string(),
        };
        body += &format!("    let v{i} = {value}\n    let _ = io.println(\"{{v{i}}}\")\n");
    }
    body
}

/// A binding of `b` to the bytes of the hexadecimal text `hex`.
fn with(hex: &str) -> String {
    format!("    let b = Bytes.from_hex(\"{hex}\").unwrap_or(Bytes.new())")
}

/// Run `setup` then print `exprs`, and compare the output with `expected`.
fn prints(setup: &str, exprs: &[&str], expected: &str) {
    assert_runs(&program(&shown(setup, exprs)), &[], expected);
}

/// Assert that `stmt` after `setup` panics with `code`, spanning `stmt`'s
/// call text `spanned`.
fn panics(setup: &str, stmt: &str, code: &str, spanned: &str) {
    assert_panics(&program(&format!("{setup}\n    {stmt}")), code, spanned);
}

#[test]
fn from_hex_reads_either_case_and_refuses_odd_or_stray_digits() {
    prints(
        "    let odd = Bytes.from_hex(\"abc\")\n\
         \x20   let stray = Bytes.from_hex(\"zz\")\n\
         \x20   let half = Bytes.from_hex(\"0g\")\n\
         \x20   let empty = Bytes.from_hex(\"\")\n\
         \x20   let a = Bytes.from_hex(\"00fFaB\").unwrap_or(Bytes.new())",
        &[
            "a.to_hex()",
            "?odd.is_some()",
            "?stray.is_some()",
            "?half.is_some()",
            "empty.unwrap_or(Bytes.zeroed(1)).len()",
        ],
        "00ffab\nfalse\nfalse\nfalse\n0\n",
    );
}

#[test]
fn get_gives_none_past_the_end_and_for_a_negative_index() {
    prints(
        &with("0a0b"),
        &[
            "#b.get(1).unwrap_or(0)",
            "?b.get(2).is_some()",
            "?b.get(-1).is_some()",
        ],
        "11\nfalse\nfalse\n",
    );
}

#[test]
fn at_gives_the_byte_and_panics_past_the_end() {
    prints(&with("0a0b"), &["#b.at(0)", "#b.at(1)"], "10\n11\n");
    let setup = "    let b = Bytes.zeroed(2)";
    panics(setup, "let _ = b.at(2)", "P0002", "b.at(2)");
    panics(setup, "let _ = b.at(-1)", "P0002", "b.at(-1)");
}

#[test]
fn slice_takes_a_range_and_refuses_reversed_or_out_of_range_bounds() {
    prints(
        &with("01020304"),
        &[
            "b.slice(1, 3).to_hex()",
            "b.slice(4, 4).len()",
            "b.slice(0, 4).to_hex()",
        ],
        "0203\n0\n01020304\n",
    );
    for call in [
        "b.slice(3, 2)",
        "b.slice(0, 5)",
        "b.slice(-1, 2)",
        "b.slice(5, 5)",
    ] {
        panics(
            "    let b = Bytes.zeroed(4)",
            &format!("let _ = {call}"),
            "P0042",
            call,
        );
    }
}

#[test]
fn reads_give_each_width_in_both_byte_orders() {
    prints(
        &with("0102030405060708"),
        &[
            "#b.read_u16_be(0)",
            "#b.read_u16_le(0)",
            "#b.read_u32_be(2)",
            "#b.read_u32_le(2)",
            "#b.read_u64_be(0)",
            "#b.read_u64_le(0)",
        ],
        "258\n513\n50595078\n100992003\n72623859790382856\n578437695752307201\n",
    );
}

#[test]
fn a_read_at_the_last_fitting_offset_works_and_one_past_it_panics() {
    prints(
        &with("ff00ff00"),
        &["#b.read_u16_be(2)", "#b.read_u32_be(0)"],
        "65280\n4278255360\n",
    );
    for call in [
        "b.read_u16_be(3)",
        "b.read_u16_le(-1)",
        "b.read_u32_be(1)",
        "b.read_u32_le(5)",
        "b.read_u64_be(0)",
        "b.read_u64_le(0)",
    ] {
        panics(
            "    let b = Bytes.zeroed(4)",
            &format!("let _ = {call}"),
            "P0042",
            call,
        );
    }
}

#[test]
fn a_read_from_an_empty_buffer_panics() {
    panics(
        "    let b = Bytes.new()",
        "let _ = b.read_u16_be(0)",
        "P0042",
        "b.read_u16_be(0)",
    );
}

#[test]
fn pushes_write_each_width_in_both_byte_orders() {
    prints(
        "    var b = Bytes.new()\n\
         \x20   b.push_u16_be(258)\n\
         \x20   b.push_u16_le(258)\n\
         \x20   b.push_u32_be(16909060)\n\
         \x20   b.push_u32_le(16909060)\n\
         \x20   b.push_u64_be(72623859790382856)\n\
         \x20   b.push_u64_le(72623859790382856)",
        &["b.to_hex()"],
        "010202010102030404030201\
         01020304050607080807060504030201\n",
    );
}

#[test]
fn push_append_and_set_change_only_the_buffer_they_are_called_on() {
    prints(
        "    var a = Bytes.from_hex(\"0102\").unwrap_or(Bytes.new())\n\
         \x20   let shared = a\n\
         \x20   a.push(3)\n\
         \x20   a.append(shared)\n\
         \x20   a.set(0, 255)",
        &["a.to_hex()", "shared.to_hex()", "a.len()", "shared.len()"],
        "ff02030102\n0102\n5\n2\n",
    );
}

#[test]
fn set_out_of_bounds_panics() {
    for index in ["2", "-1"] {
        let call = format!("b.set({index}, 9)");
        panics("    var b = Bytes.zeroed(2)", &call, "P0002", &call);
    }
}

#[test]
fn set_on_an_empty_buffer_panics() {
    panics(
        "    var b = Bytes.new()",
        "b.set(0, 1)",
        "P0002",
        "b.set(0, 1)",
    );
}

#[test]
fn to_text_decodes_utf8_and_gives_none_for_anything_else() {
    prints(
        "    let ok = \"h\u{e9}\".to_bytes().to_text()\n\
         \x20   let bad = Bytes.from_hex(\"c328\").unwrap_or(Bytes.new()).to_text()\n\
         \x20   let empty = Bytes.new().to_text()",
        &[
            "ok.unwrap_or(\"none\")",
            "?bad.is_some()",
            "empty.unwrap_or(\"none\").len()",
        ],
        "h\u{e9}\nfalse\n0\n",
    );
}

#[test]
fn eq_compares_contents_and_length() {
    prints(
        "    let a = Bytes.from_hex(\"0102\").unwrap_or(Bytes.new())\n\
         \x20   let b = Bytes.from_hex(\"0102\").unwrap_or(Bytes.new())\n\
         \x20   let c = Bytes.from_hex(\"010203\").unwrap_or(Bytes.new())\n\
         \x20   let e = Bytes.new()",
        &["?a.eq(b)", "?a.eq(c)", "?e.eq(Bytes.new())"],
        "true\nfalse\ntrue\n",
    );
}

#[test]
fn to_bytes_gives_the_utf8_encoding() {
    prints(
        "    let text = \"a\u{e9}\"\n    let empty = \"\"",
        &["text.to_bytes().to_hex()", "empty.to_bytes().len()"],
        "61c3a9\n0\n",
    );
}

#[test]
fn zeroed_refuses_a_negative_length_and_one_past_the_limit() {
    panics("", "let _ = Bytes.zeroed(-1)", "P0042", "Bytes.zeroed(-1)");
    panics(
        "",
        "let _ = Bytes.zeroed(268435457)",
        "P0043",
        "Bytes.zeroed(268435457)",
    );
}

#[test]
fn a_buffer_at_the_limit_is_allowed_and_one_more_byte_panics() {
    prints(
        "    let b = Bytes.zeroed(268435456)",
        &["b.len()"],
        "268435456\n",
    );
    panics(
        "    var b = Bytes.zeroed(268435456)",
        "b.push(1)",
        "P0043",
        "b.push(1)",
    );
}

#[test]
fn appending_or_a_wide_push_past_the_limit_panics() {
    panics(
        "    var b = Bytes.zeroed(268435456)\n    let c = Bytes.zeroed(1)",
        "b.append(c)",
        "P0043",
        "b.append(c)",
    );
    panics(
        "    var b = Bytes.zeroed(268435455)",
        "b.push_u16_be(1)",
        "P0043",
        "b.push_u16_be(1)",
    );
}

#[test]
fn hash_of_the_empty_buffer_is_the_fnv_offset_basis() {
    // 0xcbf29ce484222325 as a signed 64-bit integer.
    prints(
        "    let e = Bytes.new()",
        &["e.hash()"],
        "-3750763034362895579\n",
    );
}
