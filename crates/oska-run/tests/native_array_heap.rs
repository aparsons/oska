// SPDX-License-Identifier: Apache-2.0
//! A large array runs natively without a stack overflow, and keeps value
//! semantics (spec #1255, ticket #1297, ADR 0071 "Large arrays on the
//! heap", ADR 0011, ADR 0014). Each `assert_runs` is a differential test:
//! the interpreter and, on aarch64 and x86_64 Linux, the native executable
//! must print the same.
//!
//! The matrix is the shape of the largest ML-DSA matrix `A` (ML-DSA-87:
//! 8 x 7 polynomials of 256 coefficients): `Array<Array<Array<Int, 256>,
//! 7>, 8>`, 14,336 items. At 4 bytes a coefficient that is 57,344 bytes
//! (the "57 KB" of the research note); an `Int` is 8 bytes, so this test
//! asks for twice that. Every array is a `List` at run time on both
//! backends, so all of it lives on the heap whatever its size (the
//! threshold recorded in ADR 0071 is "every array"). The benchmark is
//! `scripts/bench-native.sh` (workload `array`).

mod common;

use common::assert_runs;

/// The matrix types and builders, shared by the tests.
const MATRIX: &str = r#"fn poly(seed: Int) -> Result<Array<Int, 256>, ArrayLengthError> {
    var xs: List<Int> = []
    var i = 0
    while i < 256 {
        xs.push(seed * 1000 + i)
        i = i + 1
    }
    Array.from_list(xs)
}

fn row(r: Int) -> Result<Array<Array<Int, 256>, 7>, ArrayLengthError> {
    var ps: List<Array<Int, 256>> = []
    var c = 0
    while c < 7 {
        ps.push(poly(r * 10 + c)?)
        c = c + 1
    }
    Array.from_list(ps)
}

fn matrix() -> Result<Array<Array<Array<Int, 256>, 7>, 8>, ArrayLengthError> {
    var rows: List<Array<Array<Int, 256>, 7>> = []
    var r = 0
    while r < 8 {
        rows.push(row(r)?)
        r = r + 1
    }
    Array.from_list(rows)
}

fn sum(m: Array<Array<Array<Int, 256>, 7>, 8>) -> Int {
    var total = 0
    var r = 0
    while r < 8 {
        var c = 0
        while c < 7 {
            var i = 0
            while i < 256 {
                total = total + m.at(r).at(c).at(i)
                i = i + 1
            }
            c = c + 1
        }
        r = r + 1
    }
    total
}
"#;

fn program(body: &str) -> String {
    format!("{MATRIX}\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n}}\n")
}

#[test]
fn a_matrix_of_polynomials_builds_and_reads_without_a_stack_overflow() {
    // Sum of (r * 10 + c) * 1000 * 256 + 256 * 255 / 2 over the 56 polys.
    // r * 10 + c summed over r in 0..8, c in 0..7: 7 * 10 * 28 + 8 * 21 = 2128.
    // 2128 * 1000 * 256 + 56 * 32640 = 544_768_000 + 1_827_840 = 546_595_840.
    let body = r#"    match matrix() {
        Ok(m) => {
            let n = m.len() * m.at(0).len() * m.at(0).at(0).len()
            let total = sum(m)
            let last = m.at(7).at(6).at(255)
            io.println("{n} {total} {last}")
        }
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }"#;
    assert_runs(&program(body), &[], "14336 546595840 76255\n");
}

#[test]
fn a_write_after_a_copy_does_not_change_the_copy() {
    let body = r#"    match matrix() {
        Ok(m) => {
            var a = m
            let kept = a
            var inner = a.at(3)
            var p = inner.at(2)
            p.set(100, -1)
            inner.set(2, p)
            a.set(3, inner)
            let new = a.at(3).at(2).at(100)
            let old = kept.at(3).at(2).at(100)
            let orig = m.at(3).at(2).at(100)
            let other = a.at(3).at(1).at(100)
            io.println("{new} {old} {orig} {other}")
        }
        Err(_) => io.println("error")
    }"#;
    assert_runs(&program(body), &[], "-1 32100 32100 31100\n");
}

#[test]
fn a_matrix_passes_through_calls_and_a_struct_by_value() {
    let items = r#"struct Key {
    a: Array<Array<Array<Int, 256>, 7>, 8>
}

fn bump(k: Key) -> Key {
    var a = k.a
    var r = a.at(0)
    var p = r.at(0)
    p.set(0, 7)
    r.set(0, p)
    a.set(0, r)
    Key(a: a)
}
"#;
    let body = r#"    match matrix() {
        Ok(m) => {
            let k = Key(a: m)
            let k2 = bump(k)
            let x = k.a.at(0).at(0).at(0)
            let y = k2.a.at(0).at(0).at(0)
            io.println("{x} {y}")
        }
        Err(_) => io.println("error")
    }"#;
    let source = format!("{items}\n{}", program(body));
    assert_runs(&source, &[], "0 7\n");
}

#[test]
fn one_contiguous_57_kb_array_builds_reads_and_copies() {
    // One flat `Array<U8, 57344>`: 57,344 bytes in a single array, the size of
    // the largest ML-DSA matrix at 4 bytes a coefficient. This proves the
    // program works at that size on the native path (and the interpreter).
    // It does not prove the array is off the stack: every array is a heap
    // `List` today (ADR 0071), and the test cannot see where an array lives.
    let body = r#"    var xs: List<U8> = []
    var i = 0
    while i < 57344 {
        xs.push((i % 251).to_u8())
        i = i + 1
    }
    match Array.from_list(xs) {
        Ok(a) => {
            let a: Array<U8, 57344> = a
            var b = a
            b.set(57343, 7)
            var total = 0
            var j = 0
            while j < 57344 {
                total = total + a.at(j).to_int()
                j = j + 1
            }
            let n = a.len()
            let x = a.at(57343).to_int()
            let y = b.at(57343).to_int()
            io.println("{n} {total} {x} {y}")
        }
        Err(e) => io.println("wanted {e.expected} found {e.found}")
    }"#;
    let source = format!("fn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n}}\n");
    assert_runs(&source, &[], "57344 7160170 115 7\n");
}
