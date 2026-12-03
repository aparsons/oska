// SPDX-License-Identifier: Apache-2.0
//! Pure tasks run in parallel (ADR 0046, #967): a task that captures no
//! capability may run on a worker thread, and every program gives the
//! result that running its tasks in spawn order gives.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_panics, assert_runs};

/// A program of `items` and a `main` that runs `body` with `io: Stdout`.
fn program(items: &str, body: &str) -> String {
    format!("{items}\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n}}\n")
}

const SUM_TO: &str = "fn sum_to(n: Int) -> Int {
    var total = 0
    var i = 0
    while i < n {
        total = total + i
        i = i + 1
    }
    total
}
";

#[test]
fn pure_tasks_give_the_sequential_result() {
    assert_runs(
        &program(
            SUM_TO,
            "    let total = scope |s| {
        let a = s.spawn(|| sum_to(100000))
        let b = s.spawn(|| sum_to(200000))
        let c = s.spawn(|| sum_to(300000))
        let d = s.spawn(|| sum_to(400000))
        d.join() + c.join() + b.join() + a.join()
    }
    io.println(\"{total}\")",
        ),
        &[],
        // The sum of n * (n - 1) / 2 for the four n.
        "149999500000\n",
    );
}

#[test]
fn many_pure_tasks_finish_with_few_workers() {
    // 300 tasks, each joining the one before it, on any number of workers.
    assert_runs(
        &program(
            SUM_TO,
            "    let total = scope |s| {
        var handles: List<Task<Int>> = []
        var i = 0
        while i < 300 {
            let n = i
            handles.push(s.spawn(|| sum_to(n)))
            i = i + 1
        }
        var sum = 0
        for h in handles {
            sum = sum + h.join()
        }
        sum
    }
    io.println(\"{total}\")",
        ),
        &[],
        "4455100\n",
    );
}

#[test]
fn tasks_share_a_list_and_each_changes_its_own_copy() {
    // Every task writes to a `var` copy of one shared list. A write while
    // the list is shared copies it first, so no task sees another's push.
    assert_runs(
        &program(
            "",
            "    let shared = [1, 2, 3]
    let total = scope |s| {
        var handles: List<Task<Int>> = []
        var i = 0
        while i < 64 {
            let n = i
            handles.push(s.spawn(|| {
                var mine = shared
                mine.push(n)
                mine.len() * 1000 + mine.at(3)
            }))
            i = i + 1
        }
        var sum = 0
        for h in handles {
            sum = sum + h.join()
        }
        sum
    }
    io.println(\"{total}\")",
        ),
        &[],
        // 64 tasks of 4000 plus the pushed values 0 to 63.
        "258016\n",
    );
}

#[test]
fn a_task_can_spawn_and_join_on_the_scope_it_captures() {
    assert_runs(
        &program(
            SUM_TO,
            "    let total = scope |s| {
        let outer = s.spawn(|| {
            let inner = s.spawn(|| sum_to(1000))
            sum_to(10) + inner.join()
        })
        outer.join()
    }
    io.println(\"{total}\")",
        ),
        &[],
        "499545\n",
    );
}

#[test]
fn tasks_that_hold_a_capability_still_run_in_spawn_order() {
    assert_runs(
        &program(
            SUM_TO,
            "    scope |s| {
        let p = s.spawn(|| sum_to(100000))
        let a = s.spawn(|| io.println(\"first\"))
        let b = s.spawn(|| io.println(\"second\"))
        let _ = p.join()
        let _ = a.join()
        let _ = b.join()
    }
    io.println(\"done\")",
        ),
        &[],
        "first\nsecond\ndone\n",
    );
}

#[test]
fn a_panic_in_a_pure_task_reaches_join() {
    assert_panics(
        &program(
            "fn boom(n: Int) -> Int {\n    [1, 2, 3].at(n)\n}\n",
            "    let n = scope |s| {
        let a = s.spawn(|| boom(7))
        a.join()
    }
    io.println(\"{n}\")",
        ),
        "P0002",
        "[1, 2, 3].at(n)",
    );
}

#[test]
fn the_first_panic_in_spawn_order_ends_the_scope() {
    assert_panics(
        &program(
            "fn boom(n: Int) -> Int {\n    [1, 2, 3].at(n)\n}\nfn zero(n: Int) -> Int {\n    n / 0\n}\n",
            "    scope |s| {
        let _a = s.spawn(|| boom(9))
        let _b = s.spawn(|| zero(1))
    }
    io.println(\"unreachable\")",
        ),
        "P0002",
        "[1, 2, 3].at(n)",
    );
}

#[test]
fn par_map_gives_what_map_gives() {
    assert_runs(
        &program(
            SUM_TO,
            "    let xs = [1000, 2000, 3000, 4000, 5000, 6000]
    let a = xs.map(|n| sum_to(n))
    let b = xs.par_map(|n| sum_to(n))
    let same = if a == b { 1 } else { 0 }
    let n = b.len()
    let last = b.at(5)
    io.println(\"{same} {n} {last}\")",
        ),
        &[],
        "1 6 17997000\n",
    );
}

#[test]
fn par_map_of_an_empty_list_is_empty() {
    assert_runs(
        &program(
            "",
            "    let xs: List<Int> = []
    let n = xs.par_map(|n| n + 1).len()
    io.println(\"{n}\")",
        ),
        &[],
        "0\n",
    );
}

/// A run under a limit runs every task in order on the main thread, so a
/// budget cannot be spent past by several threads at once, and the panic
/// stops at the same step every time (ADR 0021, ADR 0046).
fn under_limits(src: &str, limits: oska_run::Limits) -> oska_run::RunOutcome {
    oska_run::run_with_limits(
        src,
        &mut oska_run::FakeHost::new(),
        &["prog.osk".to_string()],
        limits,
    )
}

const FOUR_LONG_TASKS: &str = "fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        let a = s.spawn(|| sum_to(2000000))
        let b = s.spawn(|| sum_to(2000000))
        let c = s.spawn(|| sum_to(2000000))
        let d = s.spawn(|| sum_to(2000000))
        a.join() + b.join() + c.join() + d.join()
    }
    io.println(\"{total}\")
}
";

#[test]
fn the_step_limit_holds_across_tasks_and_stops_at_the_same_step() {
    let src = format!("{SUM_TO}{FOUR_LONG_TASKS}");
    let limits = oska_run::Limits {
        max_steps: Some(3_000_000),
        ..oska_run::Limits::NONE
    };
    let first = under_limits(&src, limits);
    let panic = first.panic.as_ref().expect("the step limit stops the run");
    assert_eq!(panic.code, "P0038");
    for _ in 0..5 {
        let again = under_limits(&src, limits);
        let again = again.panic.as_ref().expect("the step limit stops the run");
        assert_eq!((again.code, again.span), (panic.code, panic.span));
    }
}

#[test]
fn the_memory_limit_holds_across_tasks() {
    let src = program(
        "fn grow(n: Int) -> Int {
    var xs: List<Int> = []
    var i = 0
    while i < n {
        xs.push(i)
        i = i + 1
    }
    xs.len()
}
",
        "    let total = scope |s| {
        let a = s.spawn(|| grow(400000))
        let b = s.spawn(|| grow(400000))
        let c = s.spawn(|| grow(400000))
        a.join() + b.join() + c.join()
    }
    io.println(\"{total}\")",
    );
    let limits = oska_run::Limits {
        max_memory: Some(1_000_000),
        ..oska_run::Limits::NONE
    };
    let outcome = under_limits(&src, limits);
    assert_eq!(
        outcome.panic.expect("the memory limit stops the run").code,
        "P0040"
    );
}

#[test]
fn a_long_chain_of_tasks_that_join_each_other_never_hangs() {
    // Each task joins the one before it, so at any moment most workers
    // wait on a task that has not finished, or has not started. A waiting
    // task gives its worker back or runs what it waits for, so the chain
    // ends. A handle exists only after its task is spawned, so the tasks
    // a task waits for can never wait for it: a cycle cannot be written,
    // and a program that waits on a task that cannot finish (one that
    // panicked) gets that task's panic, not a hang.
    assert_runs(
        &program(
            "",
            "    let total = scope |s| {
        var prev = s.spawn(|| 1)
        var i = 0
        while i < 200 {
            let before = prev
            prev = s.spawn(|| before.join() + 1)
            i = i + 1
        }
        prev.join()
    }
    io.println(\"{total}\")",
        ),
        &[],
        "201\n",
    );
}
