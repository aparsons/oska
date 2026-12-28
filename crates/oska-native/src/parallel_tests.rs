// SPDX-License-Identifier: Apache-2.0
//! Parallel tasks on a threaded native build against the plain build.
//!
//! A test build of a threaded program runs its pure tasks on a pool of
//! three workers (`pool_selftest`); the plain build runs every task in
//! order on the main thread. `oskac`'s `native_tasks` suite already holds
//! the plain build to the interpreter, so a program whose threaded runs
//! all give the plain build's output, exit code and report gives the
//! interpreter's too (ADR 0046).
//!
//! Each program is run on the plain build once and on the threaded build
//! [`RUNS`] times: a race shows as one run in many, so a program that
//! passes once proves little.

use super::atomic_tests::build_run_all;

/// Runs of the threaded build for each program.
const RUNS: usize = 12;

/// Run `src` plain once, require `stdout` and exit 0 there, then run it
/// threaded [`RUNS`] times and require the same outcome each time.
fn same_threaded(name: &str, src: &str, stdout: &str) {
    let plain = build_run_all(src, false);
    assert_eq!(
        plain,
        (0, stdout.to_string(), String::new()),
        "{name}: plain"
    );
    for run in 0..RUNS {
        assert_eq!(
            build_run_all(src, true),
            plain,
            "{name}: threaded run {run}"
        );
    }
}

/// Results that are counted values (a struct holding a text and a list, a
/// split text) cross from a worker to the joiner, and are joined twice.
#[test]
fn counted_results_cross_from_a_worker_to_the_joiner() {
    let src = "struct Card { title: String, tags: List<String> }

fn card(n: Int) -> Card {
    Card(title: \"card {n}\", tags: [\"a\", \"b\", \"c{n}\"])
}

fn main(io: Stdout) -> Result<(), IoError> {
    let tasks = scope |s| {
        var tasks: List<Task<Card>> = []
        var n = 0
        while n < 24 {
            tasks.push(s.spawn(|| card(n)))
            n = n + 1
        }
        let words = s.spawn(|| \"x y z\".split(\" \"))
        let _ = words.join()
        tasks
    }
    var seen = 0
    for t in tasks {
        let first = t.join()
        let again = t.join()
        seen = seen + first.title.len() + again.tags.len()
    }
    io.println(\"{seen}\")
}
";
    // Titles are 6 characters for n < 10 and 7 for the other 14 (158);
    // every one of the 24 cards has 3 tags (72).
    same_threaded("counted results", src, "230\n");
}

/// A task joins a task spawned before it, three deep, and a main thread
/// joins the last one: each join runs or waits for exactly one task.
#[test]
fn a_task_joins_a_task_spawned_before_it() {
    let src = "fn main(io: Stdout) -> Result<(), IoError> {
    let n = scope |s| {
        let a = s.spawn(|| 5)
        let b = s.spawn(|| a.join() + 1)
        let c = s.spawn(|| b.join() * 2)
        let d = s.spawn(|| c.join() + a.join())
        d.join()
    }
    io.println(\"{n}\")
}
";
    same_threaded("join in a task", src, "17\n");
}

/// A task that opens a scope of its own on a worker, and spawns and joins
/// tasks there: a nested spawn from a worker.
#[test]
fn a_task_opens_a_scope_of_its_own_on_a_worker() {
    let src = "fn inner(n: Int) -> Int {
    scope |t| {
        let a = t.spawn(|| n * 2)
        let b = t.spawn(|| n + 1)
        let c = t.spawn(|| a.join() + b.join())
        c.join()
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        var tasks: List<Task<Int>> = []
        var n = 0
        while n < 30 {
            tasks.push(s.spawn(|| inner(n)))
            n = n + 1
        }
        var sum = 0
        for t in tasks {
            sum = sum + t.join()
        }
        sum
    }
    io.println(\"{total}\")
}
";
    // inner(n) = 3n + 1; the sum over n < 30 is 3 * 435 + 30.
    same_threaded("nested scope", src, "1335\n");
}

/// Scopes in a loop, each with tasks that allocate and a task never
/// joined, so the scope's end waits for it and frees its result. The
/// output proves the work; the 4 KB texts over 3000 rounds would take
/// 36 MB more than the plain build if a task, its closure or its result
/// leaked, which the run's exit would not show, so this test is only a
/// guard against a crash or a lost result.
#[test]
fn scopes_in_a_loop_keep_their_results() {
    let src = "fn main(io: Stdout) -> Result<(), IoError> {
    let big = \"x\".repeat(4096)
    var total = 0
    var i = 0
    while i < 3000 {
        i = i + 1
        total = total + scope |s| {
            let a = s.spawn(|| big.len())
            let b = s.spawn(|| big)
            let _ = s.spawn(|| big)
            a.join() + b.join().len()
        }
    }
    io.println(\"{total}\")
}
";
    same_threaded("scopes in a loop", src, "24576000\n");
}

/// A scope left by `break` and `continue` waits for its tasks first.
#[test]
fn a_scope_left_early_waits_for_its_tasks() {
    let src = "fn work(n: Int) -> Int {
    var sum = 0
    var i = 0
    while i < 2000 {
        sum = sum + i % (n + 2)
        i = i + 1
    }
    sum
}

fn main(io: Stdout) -> Result<(), IoError> {
    var total = 0
    var i = 0
    while i < 8 {
        i = i + 1
        let part = scope |s| {
            let t = s.spawn(|| work(i))
            if i == 3 {
                continue
            }
            if i == 6 {
                break
            }
            t.join()
        }
        total = total + part
    }
    io.println(\"{total}\")
}
";
    // Rounds 1, 2, 4 and 5 add their task's result; round 3 continues
    // and round 6 breaks, each after the scope has waited for its task.
    same_threaded("a scope left early", src, "15990\n");
}

/// Two panicking tasks nobody joins: the first spawned is slow and the
/// second is fast, so the second panics first on a worker. The end of the
/// block must still report the first's panic, as the plain build does.
/// The race that `scope_quiet` closes is a gap of a few instructions
/// between a worker taking a task off the pool and counting it as running,
/// so no program forces it: this test and `atomic_tests`'s first-panic
/// test catch it only now and then (once in about 20 runs of the second).
#[test]
fn a_slow_earlier_panic_comes_before_a_fast_later_one() {
    let src = "fn slow_boom(n: Int) -> Int {
    var sum = 0
    var i = 0
    while i < 200000 {
        sum = sum + i % 7
        i = i + 1
    }
    [1, 2].at(n + sum - sum)
}

fn fast_boom(n: Int) -> Int {
    [1].at(n)
}

fn main(io: Stdout) -> Result<(), IoError> {
    scope |s| {
        let _ = s.spawn(|| slow_boom(5))
        let _ = s.spawn(|| fast_boom(6))
        let _ = s.spawn(|| fast_boom(7))
    }
    io.println(\"not reached\")
}
";
    let plain = build_run_all(src, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    assert!(plain.2.contains("index 5 is out of bounds"), "{plain:?}");
    for run in 0..RUNS {
        assert_eq!(build_run_all(src, true), plain, "threaded run {run}");
    }
}
