// SPDX-License-Identifier: Apache-2.0
//! Nested arrays and arrays of secrets at run time (spec #1255, ticket
//! #1293, ADR 0071): the interpreter and, where native executables run,
//! the native build agree.

mod common;

use common::assert_runs;

#[test]
fn a_nested_array_reads_writes_and_copies_as_a_value() {
    let src = r#"fn main(io: Stdout) -> Result<(), IoError> {
    var m: Array<Array<U8, 2>, 3> = [[1, 2], [3, 4], [5, 6]]
    let before = m
    m.set(1, [9, 8])
    let x = m.at(1).at(0).to_int() * 10 + m.at(2).at(1).to_int()
    let y = before.at(1).at(0).to_int()
    let n = m.len()
    let w = m.at(0).len()
    io.println("{x} {y} {n} {w}")
}
"#;
    assert_runs(src, &[], "96 3 3 2\n");
}

#[test]
fn an_array_of_secrets_compares_and_selects_in_constant_time() {
    let src = r#"fn main(io: Stdout) -> Result<(), IoError> {
    let a: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(2)]
    let b: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(3)]
    let first = a.at(0).ct_eq(b.at(0))
    let second = a.at(1).ct_eq(b.at(1))
    let picked = first.ct_select(a.at(1), b.at(1)).expose().to_int()
    let both = if first.and(second).expose() { 1 } else { 0 }
    io.println("{picked} {both}")
}
"#;
    assert_runs(src, &[], "2 0\n");
}
