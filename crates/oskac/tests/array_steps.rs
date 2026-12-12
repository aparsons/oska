// SPDX-License-Identifier: Apache-2.0
//! Arrays under `--max-steps` (spec #1255, ticket #1295, ADR 0071 and
//! ADR 0021). The rule: making an array, `len`, `get`, `at` and `set` are
//! not steps; a call (a generic function over a length included) and a loop
//! back-edge are, and the entry call of `main` is not. An array-heavy
//! program stops at the same step, with the same output and report, on the
//! interpreter and in native code.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]

mod common;
mod differential;

use differential::{assert_same, Case};

/// 200 rounds; each is one loop back-edge and one call of `bump`, a
/// function generic over the length, around three writes and two reads. It
/// takes exactly `2 * 200 = 400` steps.
const ARRAY_HEAVY: &str = r#"fn bump<const N: Int>(a: Array<Int, N>, i: Int) -> Int {
    a.at(i % a.len()) + 1
}

fn main(io: Stdout) {
    var a: Array<Int, 3> = [7, 8, 9]
    var total = 0
    var i = 0
    while i < 200 {
        a.set(0, i)
        a.set(1, i)
        a.set(2, i)
        total = total + bump(a, i) + a.get(0).unwrap_or(0)
        i = i + 1
    }
    let _ = io.println("{total}")
}
"#;

/// The steps `ARRAY_HEAVY` takes, as the comment above states them.
const STEPS: u64 = 400;

#[test]
fn an_array_heavy_program_stops_at_the_stated_step_on_both_backends() {
    let mut limits = vec![1, 2, 3, STEPS / 31, STEPS / 7, STEPS / 3, STEPS / 2];
    limits.extend([STEPS * 2 / 3, STEPS - 2, STEPS - 1, STEPS, STEPS + 1]);
    limits.sort_unstable();
    limits.dedup();
    for limit in limits {
        let flag = format!("--max-steps={limit}");
        let case =
            Case::file(&format!("array_steps_{limit}"), ARRAY_HEAVY).with_run_flags(&[&flag]);
        let outcome = assert_same(&case);
        if limit < STEPS {
            assert_eq!(outcome.exit_code, Some(101), "{flag}: {outcome:#?}");
            assert!(
                outcome.stderr.contains("error[P0038]"),
                "{flag}: {outcome:#?}"
            );
            assert_eq!(outcome.stdout, "", "{flag}");
        } else {
            assert_eq!(outcome.exit_code, Some(0), "{flag}: {outcome:#?}");
            assert_eq!(outcome.stdout, "40000\n", "{flag}");
        }
    }
}

/// Run `source` under limits around `steps` and require both backends to
/// agree: it stops with `P0038` and no output below `steps`, and prints
/// `stdout` at `steps` and above. The count is the rule at the top of this
/// file; a wrong count in a program's comment fails here.
fn assert_stops_at(name: &str, source: &str, steps: u64, stdout: &str) {
    let mut limits = vec![1, steps / 3, steps / 2, steps - 1, steps, steps + 1];
    limits.sort_unstable();
    limits.dedup();
    for limit in limits {
        let flag = format!("--max-steps={limit}");
        let case = Case::file(&format!("{name}_{limit}"), source).with_run_flags(&[&flag]);
        let outcome = assert_same(&case);
        if limit < steps {
            assert_eq!(outcome.exit_code, Some(101), "{flag}: {outcome:#?}");
            assert!(
                outcome.stderr.contains("error[P0038]"),
                "{flag}: {outcome:#?}"
            );
            assert_eq!(outcome.stdout, "", "{flag}");
        } else {
            assert_eq!(outcome.exit_code, Some(0), "{flag}: {outcome:#?}");
            assert_eq!(outcome.stdout, stdout, "{flag}");
        }
    }
}

/// 50 rounds of one loop back-edge and one call of `touch`: 100 steps.
const NESTED: &str = r#"fn touch(m: Array<Array<U8, 2>, 2>, i: Int) -> Int {
    m.at(i % 2).at(1).to_int()
}

fn main(io: Stdout) {
    var m: Array<Array<U8, 2>, 2> = [[1, 2], [3, 4]]
    var total = 0
    var i = 0
    while i < 50 {
        let copy = m
        m.set(i % 2, [5, 6])
        total = total + touch(copy, i) + m.at(0).at(0).to_int()
        i = i + 1
    }
    let _ = io.println("{total}")
}
"#;

/// 30 rounds of one back-edge and one call of `same`: 60 steps.
const SECRETS: &str = r#"fn same(a: Array<Secret<U8>, 2>, b: Array<Secret<U8>, 2>) -> Int {
    if a.at(0).ct_eq(b.at(0)).expose() { 1 } else { 0 }
}

fn main(io: Stdout) {
    let a: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(2)]
    let b: Array<Secret<U8>, 2> = [Secret.new(1), Secret.new(3)]
    var total = 0
    var i = 0
    while i < 30 {
        total = total + same(a, b)
        i = i + 1
    }
    let _ = io.println("{total}")
}
"#;

/// 20 rounds of `total` over a length of 3 (one call, three back-edges),
/// over a length of 5 (one call, five back-edges), and the outer
/// back-edge: `20 * (4 + 6 + 1) = 220` steps.
const GENERIC: &str = r#"fn total<const N: Int>(a: Array<Int, N>) -> Int {
    var sum = 0
    var i = 0
    while i < a.len() {
        sum = sum + a.at(i)
        i = i + 1
    }
    sum
}

fn main(io: Stdout) {
    let a: Array<Int, 3> = [1, 2, 3]
    let b: Array<Int, 5> = [1, 2, 3, 4, 5]
    var sum = 0
    var i = 0
    while i < 20 {
        sum = sum + total(a) + total(b)
        i = i + 1
    }
    let _ = io.println("{sum}")
}
"#;

/// 40 rounds of one back-edge and one call of `third`, around a
/// `from_bytes`, a `from_list` and a `to_bytes`. The conversions are `std`
/// functions with calls and loops of their own, so a round takes 13 steps
/// and the program 520, as the interpreter counts them.
const CONVERSION: &str = r#"fn third(a: Array<U8, 4>) -> Int {
    a.at(2).to_int()
}

fn main(io: Stdout) {
    var sum = 0
    var i = 0
    while i < 40 {
        let made: Result<Array<U8, 4>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(4))
        let short: Result<Array<Int, 3>, ArrayLengthError> = Array.from_list([7, 8])
        match made {
            Ok(a) => {
                sum = sum + third(a) + a.to_bytes().len() + 1
            }
            Err(_) => {
                sum = sum + 1000
            }
        }
        match short {
            Ok(_) => {
                sum = sum + 1000
            }
            Err(e) => {
                sum = sum + e.found
            }
        }
        i = i + 1
    }
    let _ = io.println("{sum}")
}
"#;

#[test]
fn nested_arrays_stop_at_the_same_step_on_both_backends() {
    assert_stops_at("steps_nested", NESTED, 100, "544\n");
}

#[test]
fn arrays_of_secrets_stop_at_the_same_step_on_both_backends() {
    assert_stops_at("steps_secrets", SECRETS, 60, "30\n");
}

#[test]
fn a_generic_length_function_stops_at_the_same_step_on_both_backends() {
    assert_stops_at("steps_generic", GENERIC, 220, "420\n");
}

#[test]
fn conversions_stop_at_the_same_step_on_both_backends() {
    assert_stops_at("steps_conversion", CONVERSION, 520, "280\n");
}
