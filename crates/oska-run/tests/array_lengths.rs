// SPDX-License-Identifier: Apache-2.0
//! Length parameters at run time (spec #1255, ticket #1292, ADR 0071): a
//! generic `const N: Int` function runs in the interpreter and, where native
//! executables run, natively; the two must agree.

mod common;

use common::assert_runs;

#[test]
fn one_generic_function_runs_on_arrays_of_three_lengths() {
    let src = r#"fn count<const N: Int>(a: Array<U8, N>) -> Int {
    a.len() + a.at(0).to_int()
}

fn main(io: Stdout) -> Result<(), IoError> {
    let a: Array<U8, 2> = [1, 2]
    let b: Array<U8, 3> = [4, 5, 6]
    let c: Array<U8, 4> = [7, 8, 9, 10]
    let total = count(a) + count(b) + count(c)
    io.println("{total}")
}
"#;
    assert_runs(src, &[], "21\n");
}
