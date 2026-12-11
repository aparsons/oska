// SPDX-License-Identifier: Apache-2.0
//! Arrays under `--max-memory` and `--max-steps` (spec #1255, ticket #1295,
//! ADR 0071 and ADR 0021). An array is a list at run time, so it is charged
//! as a `List` is: its room when it is made, a copy when a write meets a
//! shared array, and nothing for a write to an array held alone. Making,
//! reading and writing an array are not steps; a call and a loop back-edge
//! are. The interpreter's meter is the only memory meter, so these run on
//! the interpreter; the same-step check on both backends is
//! `crates/oskac/tests/array_steps.rs`.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

mod common;

use common::{run_under_limit, PROGRAM_PATH};
use oska_run::{codes, run_with_limits, FakeHost, Limits, RunOutcome};

/// Run `src` under `--max-steps=<limit>` on the interpreter.
fn run_under_steps(src: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_steps: Some(limit),
        ..Limits::NONE
    };
    run_with_limits(
        src,
        &mut FakeHost::new(),
        &[PROGRAM_PATH.to_string()],
        limits,
    )
}

#[test]
fn under_max_memory_copying_shared_arrays_stops_with_p0040() {
    // Every `set` on an array that a kept copy shares copies it, and the
    // copy is charged as for a list: 2,000 arrays of 1,000 items are far
    // past 1 MiB.
    let zeros = vec!["0"; 1000].join(", ");
    let src = format!(
        "fn main(io: Stdout) {{
    var a: Array<Int, 1000> = [{zeros}]
    var kept: List<Array<Int, 1000>> = []
    var n = 0
    while n < 2000 {{
        kept.push(a)
        a.set(0, n)
        n = n + 1
    }}
    let _ = io.println(\"unreached\")
}}
"
    );
    let outcome = run_under_limit(&src, 1 << 20);
    let Some(panic) = &outcome.panic else {
        panic!("2,000 copies of 1,000 items pass 1 MiB: {outcome:#?}");
    };
    assert_eq!(panic.code, codes::MEMORY_LIMIT, "{panic:#?}");
    assert_eq!(outcome.stdout, "");
}

#[test]
fn under_max_memory_making_many_arrays_stops_with_p0040() {
    // Each literal is a new array that the list keeps.
    let src = "fn main(io: Stdout) {
    var kept: List<Array<Int, 8>> = []
    var n = 0
    while n < 100000 {
        kept.push([n, 1, 2, 3, 4, 5, 6, 7])
        n = n + 1
    }
    let _ = io.println(\"unreached\")
}
";
    let outcome = run_under_limit(src, 1 << 20);
    let Some(panic) = &outcome.panic else {
        panic!("100,000 arrays of 8 items pass 1 MiB: {outcome:#?}");
    };
    assert_eq!(panic.code, codes::MEMORY_LIMIT, "{panic:#?}");
}

#[test]
fn under_max_memory_writes_to_an_array_held_alone_charge_nothing_more() {
    // One array held alone, written 200,000 times: nothing is allocated,
    // so a 1 MiB limit is never reached.
    let src = "fn main(io: Stdout) {
    var a: Array<Int, 4> = [1, 2, 3, 4]
    var i = 0
    while i < 200000 {
        a.set(i % 4, i)
        i = i + 1
    }
    let n = a.len()
    let _ = io.println(\"{n}\")
}
";
    let outcome = run_under_limit(src, 1 << 20);
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    assert_eq!(outcome.stdout, "4\n");
}

/// Makes an array, writes it three times and reads it twice, in a loop of
/// `n` rounds that calls `bump` once each.
fn rounds(n: u32) -> String {
    format!(
        "fn bump(a: Array<Int, 3>, i: Int) -> Int {{
    a.at(i % 3) + 1
}}

fn main(io: Stdout) {{
    var a: Array<Int, 3> = [7, 8, 9]
    var total = 0
    var i = 0
    while i < {n} {{
        a.set(0, i)
        a.set(1, i)
        a.set(2, i)
        total = total + bump(a, i) + a.get(0).unwrap_or(0)
        i = i + 1
    }}
    let _ = io.println(\"{{total}}\")
}}
"
    )
}

#[test]
fn under_max_steps_an_array_program_stops_at_the_stated_step() {
    // The rule (ADR 0071): a step is a call or a loop back-edge, as for any
    // program. A literal, `set`, `at`, `get` and `len` are not steps, and
    // the entry call of `main` is not one. Each round is 1 back-edge of
    // the loop and 1 call to `bump`, so `n` rounds take 2 * n steps.
    let src = rounds(10);
    let steps = 2 * 10;
    let done = run_under_steps(&src, steps);
    assert!(done.panic.is_none(), "{done:#?}");
    assert_eq!(done.stdout, "100\n");
    let stopped = run_under_steps(&src, steps - 1);
    let Some(panic) = &stopped.panic else {
        panic!("one step fewer must stop: {stopped:#?}");
    };
    assert_eq!(panic.code, codes::STEP_LIMIT, "{panic:#?}");
    assert_eq!(stopped.stdout, "");
}

#[test]
fn array_operations_alone_take_no_steps() {
    // Making, reading and writing arrays with no call and no loop takes no
    // step, so a limit of 1 is never reached.
    let src = "fn main(io: Stdout) {
    var a: Array<Int, 3> = [1, 2, 3]
    a.set(1, 5)
    let b = a
    a.set(2, 6)
    let n = a.len() + a.at(1) + b.at(2) + a.get(0).unwrap_or(0)
    let _ = io.println(\"{n}\")
}
";
    let outcome = run_under_steps(src, 1);
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    assert_eq!(outcome.stdout, "12\n");
}
