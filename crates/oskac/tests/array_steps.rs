// SPDX-License-Identifier: Apache-2.0
//! Arrays under `--max-steps` (spec #1255, ticket #1295, ADR 0071 and
//! ADR 0021). The rule: making an array, `len`, `get`, `at` and `set` are
//! not steps; a call (a generic function over a length included) and a loop
//! back-edge are, and the entry call of `main` is not. An array-heavy
//! program stops at the same step, with the same output and report, on the
//! interpreter and in native code.

#![cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "aarch64", target_arch = "x86_64")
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
