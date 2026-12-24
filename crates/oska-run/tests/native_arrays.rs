// SPDX-License-Identifier: Apache-2.0
//! Arrays on the native backend (spec #1255, ticket #1296, ADR 0071,
//! ADR 0011, ADR 0021). Every `assert_runs` and `assert_panics` here is a
//! differential test: the program runs on the interpreter and, on aarch64
//! and x86_64 Linux, is compiled by `oska-native` and run as a process;
//! stdout, stderr (a panic's report), and the exit code must be equal. The
//! step count on both backends (plain, nested, secret, generic-length and
//! conversion programs) is `crates/oskac/tests/array_steps.rs`, because
//! only `oskac run` takes `--max-steps` natively. `--max-memory` is the
//! interpreter's meter alone (`array_limits.rs`).
//!
//! An array is a `List` at run time on both backends, so native code gives
//! it the heap, copy-on-write and bounds-checked access of `List`: an
//! index out of range is `P0002` and never a read past the end. A packed
//! layout for primitive items is not built (ADR 0071, ticket #1296).

mod common;

use common::{assert_panics, assert_runs};

/// A program whose `main` runs `body`, after `items`.
fn program(items: &str, body: &str) -> String {
    format!("{items}\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n}}\n")
}

#[test]
fn primitive_arrays_read_write_and_copy_as_values() {
    let body = r#"    var u: Array<U8, 4> = [1, 2, 3, 4]
    var n: Array<Int, 3> = [10, 20, 30]
    var b: Array<Bool, 2> = [true, false]
    let kept = u
    u.set(0, 200)
    n.set(2, -5)
    b.set(1, true)
    let x = u.at(0).to_int() + kept.at(0).to_int() * 1000
    let y = n.at(0) + n.at(2)
    let z = if b.at(0) && b.at(1) { "both" } else { "no" }
    let len = u.len() + n.len() + b.len()
    io.println("{x} {y} {z} {len}")"#;
    assert_runs(&program("", body), &[], "1200 5 both 9\n");
}

#[test]
fn a_large_array_lives_on_the_heap_and_copies_on_write() {
    // 8,192 items are 64 KB of `Int`, past the 57 KB of the largest ML-DSA
    // matrix (ADR 0071, "Large arrays on the heap"): the stack is never
    // asked for it.
    let zeros = vec!["0"; 8192].join(", ");
    let body = format!(
        "    var a: Array<Int, 8192> = [{zeros}]
    let before = a
    var i = 0
    while i < 8192 {{
        a.set(i, i)
        i = i + 1
    }}
    let last = a.at(8191)
    let old = before.at(8191)
    let n = a.len()
    io.println(\"{{last}} {{old}} {{n}}\")"
    );
    assert_runs(&program("", &body), &[], "8191 0 8192\n");
}

#[test]
fn nested_arrays_run_natively() {
    let body = r#"    var m: Array<Array<U8, 2>, 3> = [[1, 2], [3, 4], [5, 6]]
    let before = m
    m.set(1, [9, 8])
    let x = m.at(1).at(0).to_int() * 10 + m.at(2).at(1).to_int()
    let y = before.at(1).at(0).to_int()
    let n = m.len()
    let w = m.at(0).len()
    io.println("{x} {y} {n} {w}")"#;
    assert_runs(&program("", body), &[], "96 3 3 2\n");
}

#[test]
fn arrays_of_secrets_compare_and_select_natively() {
    let body = r#"    let a: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(2)]
    let b: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(3)]
    let first = a.at(0).ct_eq(b.at(0))
    let second = a.at(1).ct_eq(b.at(1))
    let picked = first.ct_select(a.at(1), b.at(1)).expose().to_int()
    let both = if first.and(second).expose() { 1 } else { 0 }
    io.println("{picked} {both}")"#;
    assert_runs(&program("", body), &[], "2 0\n");
}

#[test]
fn a_generic_function_over_a_length_runs_natively() {
    let items = "fn total<const N: Int>(a: Array<Int, N>) -> Int {
    var sum = 0
    var i = 0
    while i < a.len() {
        sum = sum + a.at(i)
        i = i + 1
    }
    sum
}";
    let body = r#"    let a: Array<Int, 3> = [1, 2, 3]
    let b: Array<Int, 5> = [1, 2, 3, 4, 5]
    let s = total(a) * 100 + total(b)
    io.println("{s}")"#;
    assert_runs(&program(items, body), &[], "615\n");
}

#[test]
fn conversions_run_natively() {
    let body = r#"    let raw = Bytes.from_hex("01020304").unwrap_or(Bytes.new())
    let made: Result<Array<U8, 4>, ArrayLengthError> = Array.from_bytes(raw)
    match made {
        Ok(a) => {
            let same = if a.to_bytes() == raw { "true" } else { "false" }
            let third = a.at(2).to_int()
            io.println("{third} {same}")?
        }
        Err(_) => io.println("error")?
    }
    let short: Result<Array<Int, 3>, ArrayLengthError> = Array.from_list([7, 8])
    match short {
        Ok(_) => io.println("ok")
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }"#;
    assert_runs(&program("", body), &[], "3 true\nwanted 3 found 2\n");
}

#[test]
fn a_run_time_index_out_of_range_stops_with_p0002_natively() {
    // The index is a run-time value (a constant one is E0239 at check
    // time). Native code must stop, not read past the array, for a read
    // and a write, below zero and at or past the length, in a nested
    // array and in a primitive one.
    // Each case: its items, its setup, the call that takes `{i}`, and the
    // code it must panic at.
    let cases = [
        (
            "fn at(a: Array<Int, 3>, i: Int) -> Int {\n    a.at(i)\n}",
            "let a: Array<Int, 3> = [1, 2, 3]\n    let x = at(a, {i})\n    io.println(\"{x}\")",
            "a.at(i)",
        ),
        (
            "fn put(a: Array<U8, 3>, i: Int) -> Array<U8, 3> {\n    var b = a\n    b.set(i, 7)\n    b\n}",
            "let a: Array<U8, 3> = [1, 2, 3]\n    let b = put(a, {i})\n    let n = b.len()\n    io.println(\"{n}\")",
            "b.set(i, 7)",
        ),
        (
            "fn inner(m: Array<Array<U8, 2>, 2>, i: Int) -> U8 {\n    m.at(1).at(i)\n}",
            "let m: Array<Array<U8, 2>, 2> = [[1, 2], [3, 4]]\n    let x = inner(m, {i})\n    let n = x.to_int()\n    io.println(\"{n}\")",
            "m.at(1).at(i)",
        ),
    ];
    for index in ["3", "-1", "100", "9223372036854775807"] {
        for (items, body, spanned) in cases {
            let body = format!("    {}", body.replace("{i}", index));
            assert_panics(&program(items, &body), "P0002", spanned);
        }
    }
}

#[test]
fn an_in_range_index_at_each_end_is_not_a_panic() {
    let items = "fn pick(a: Array<Int, 3>, i: Int) -> Int {\n    a.at(i)\n}";
    let body = r#"    let a: Array<Int, 3> = [1, 2, 3]
    let lo = pick(a, 0)
    let hi = pick(a, 2)
    io.println("{lo} {hi}")"#;
    assert_runs(&program(items, body), &[], "1 3\n");
}

#[test]
fn a_function_that_writes_its_array_argument_leaves_the_caller_unchanged() {
    let items = "fn scribble_bytes(a: Array<U8, 3>) -> Int {
    var b = a
    b.set(0, 99)
    b.at(0).to_int()
}

fn scribble_flags(a: Array<Bool, 2>) -> Bool {
    var b = a
    b.set(0, false)
    b.set(1, false)
    b.at(0) || b.at(1)
}";
    let body = r#"    let u: Array<U8, 3> = [1, 2, 3]
    let f: Array<Bool, 2> = [true, true]
    let wrote = scribble_bytes(u)
    let any = if scribble_flags(f) { "some" } else { "none" }
    let kept = u.at(0).to_int()
    let both = if f.at(0) && f.at(1) { "kept" } else { "lost" }
    io.println("{wrote} {any} {kept} {both}")"#;
    assert_runs(&program(items, body), &[], "99 none 1 kept\n");
}

#[test]
fn an_inner_array_copies_on_write_when_the_nested_array_is_shared() {
    let body = r#"    var m: Array<Array<U8, 2>, 2> = [[1, 2], [3, 4]]
    let before = m
    var row = m.at(0)
    row.set(0, 9)
    let still = m.at(0).at(0).to_int()
    m.set(0, row)
    let now = m.at(0).at(0).to_int()
    let old = before.at(0).at(0).to_int()
    io.println("{still} {now} {old}")"#;
    assert_runs(&program("", body), &[], "1 9 1\n");
}

#[test]
fn from_bytes_of_the_wrong_length_is_an_error_natively() {
    let body = r#"    let long: Result<Array<U8, 4>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(5))
    match long {
        Ok(_) => io.println("ok")?
        Err(e) => io.println("wanted {e.expected} found {e.found}")?
    }
    let empty: Result<Array<U8, 2>, ArrayLengthError> = Array.from_bytes(Bytes.new())
    match empty {
        Ok(_) => io.println("ok")
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }"#;
    assert_runs(
        &program("", body),
        &[],
        "wanted 4 found 5\nwanted 2 found 0\n",
    );
}

#[test]
fn arrays_of_untrusted_text_run_natively() {
    // The program's arguments are untrusted text.
    let items = "fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    match args.get(1) {
        Some(x) => match args.get(2) {
            Some(y) => {
                let a: Array<Untrusted<String>, 2> = [x, y]
                let b = a
                let first: String = b.at(0).assume_trusted()
                let second: String = a.at(1).assume_trusted()
                let n = a.len()
                io.println(\"{first} {second} {n}\")
            }
            None => io.println(\"none\")
        }
        None => io.println(\"none\")
    }
}";
    assert_runs(items, &["left", "right"], "left right 2\n");
}
