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

#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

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
    let src = COUNTED;
    // Titles are 6 characters for n < 10 and 7 for the other 14 (158);
    // every one of the 24 cards has 3 tags (72).
    same_threaded("counted results", src, "230\n");
}

/// A task joins a task spawned before it, three deep, and a main thread
/// joins the last one: each join runs or waits for exactly one task.
#[test]
fn a_task_joins_a_task_spawned_before_it() {
    let src = JOIN_IN_TASK;
    same_threaded("join in a task", src, "17\n");
}

/// A task that opens a scope of its own on a worker, and spawns and joins
/// tasks there: a nested spawn from a worker.
#[test]
fn a_task_opens_a_scope_of_its_own_on_a_worker() {
    let src = NESTED_SCOPE;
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
    let src = SCOPES_IN_A_LOOP;
    same_threaded("scopes in a loop", src, "24576000\n");
}

/// A scope left by `break` and `continue` waits for its tasks first.
#[test]
fn a_scope_left_early_waits_for_its_tasks() {
    let src = LEFT_EARLY;
    // Rounds 1, 2, 4 and 5 add their task's result; round 3 continues
    // and round 6 breaks, each after the scope has waited for its task.
    same_threaded("a scope left early", src, "15990\n");
}

/// Forty tasks share one list and one text, each reading both and building
/// a result from them, so every task retains and releases the same two
/// reference counts at once; the program sums the results. A count that
/// lost an update would free a value too early (a crash or a wrong sum) or
/// never.
#[test]
fn many_tasks_share_one_value() {
    same_threaded("one value shared", SHARED, "6880\n");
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
    let src = SLOW_PANIC;
    let plain = build_run_all(src, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    assert!(plain.2.contains("index 5 is out of bounds"), "{plain:?}");
    for run in 0..RUNS {
        assert_eq!(build_run_all(src, true), plain, "threaded run {run}");
    }
}

/// What `oskac run --workers=<n>` builds: the program built by
/// [`crate::build_parallel`] for up to `workers` workers, run with its
/// standard input a pipe. It runs pure tasks, prints `done`, then waits for
/// a line; while it waits the test counts its threads in `/proc`. Returns
/// the thread count, and what the program printed once its input closed.
fn threads_of_a_parallel_build(workers: usize) -> (usize, String) {
    use std::io::{BufRead, Read};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    let src = "fn square(n: Int) -> Int {
    n * n
}

fn main(io: Stdout, input: Stdin) -> Result<(), IoError> {
    let total = scope |s| {
        let a = s.spawn(|| square(3))
        let b = s.spawn(|| square(4))
        let c = s.spawn(|| square(5))
        let d = s.spawn(|| square(6))
        a.join() + b.join() + c.join() + d.join()
    }
    io.println(\"done {total}\")?
    let _ = input.read_line()?
    io.println(\"closed\")
}
";
    let report = oska_check::check_module(src);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("the program checks");
    let target = crate::Target::host().expect("a Linux host with a target");
    let bytes = crate::build_parallel(
        &program,
        target,
        &crate::Unplaced,
        oska_check::limits::Limits::NONE,
        false,
        workers,
    )
    .expect("the program builds");
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "oska-parallel-{}-{}",
        std::process::id(),
        CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let path = dir.join("main");
    super::atomic_tests::retry_busy(|| std::fs::write(&path, &bytes));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the executable is marked executable");
    let mut child = super::atomic_tests::retry_busy(|| {
        Command::new(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    });
    let mut out = std::io::BufReader::new(child.stdout.take().expect("a stdout pipe"));
    let mut line = String::new();
    out.read_line(&mut line).expect("the program prints");
    assert_eq!(line, "done 86\n");
    let status = std::fs::read_to_string(format!("/proc/{}/status", child.id()))
        .expect("the process's status");
    let threads = status
        .lines()
        .find_map(|l| l.strip_prefix("Threads:"))
        .and_then(|n| n.trim().parse::<usize>().ok())
        .expect("a thread count");
    drop(child.stdin.take());
    let mut rest = String::new();
    out.read_to_string(&mut rest).expect("the rest of stdout");
    assert!(child.wait().expect("the program ends").success());
    let _ = std::fs::remove_dir_all(&dir);
    (threads, rest)
}

/// A program built for four threads starts workers for its pure tasks; one
/// built for one, or with no count, stays on its main thread.
#[test]
fn a_parallel_build_starts_workers_only_when_asked() {
    let (alone, rest) = threads_of_a_parallel_build(1);
    assert_eq!((alone, rest.as_str()), (1, "closed\n"));
    let (none, rest) = threads_of_a_parallel_build(0);
    assert_eq!((none, rest.as_str()), (1, "closed\n"));
    let (many, rest) = threads_of_a_parallel_build(4);
    assert_eq!(rest, "closed\n");
    assert!((2..=5).contains(&many), "{many} threads");
}

/// The worker count: as the interpreter's, 1 means none; a run under a
/// limit or off Linux has none, and the count is capped.
#[test]
fn the_worker_threads_of_a_build() {
    use crate::Target;
    use oska_check::limits::Limits;
    let linux = Target::LinuxX86_64;
    assert_eq!(crate::worker_threads(linux, Limits::NONE, 0), 0);
    assert_eq!(crate::worker_threads(linux, Limits::NONE, 1), 0);
    assert_eq!(crate::worker_threads(linux, Limits::NONE, 4), 4);
    assert_eq!(crate::worker_threads(linux, Limits::NONE, 100_000), 255);
    assert_eq!(
        crate::worker_threads(Target::LinuxAarch64, Limits::NONE, 4),
        4
    );
    assert_eq!(
        crate::worker_threads(Target::MacosAarch64, Limits::NONE, 4),
        0
    );
    assert_eq!(
        crate::worker_threads(Target::WindowsX86_64, Limits::NONE, 4),
        0
    );
    let mut limited = Limits::NONE;
    limited.timeout = Some(1000);
    assert_eq!(crate::worker_threads(linux, limited, 4), 0);
}

/// The nightly stress test (`ci.yml`, job `native-stress`): every program
/// of this file and of `atomic_tests` is built once for threads and once
/// plain, and the threaded executable is run `OSKA_STRESS_RUNS` times
/// (5 by default, so `cargo test` and `scripts/check.sh` run it; the
/// nightly job sets 500), each run's exit code, output and report equal to
/// the plain run's. A race that shows once in a thousand runs shows in the
/// nightly job, not in a pull request.
#[test]
fn parallel_stress() {
    use super::atomic_tests::{
        build_exe, run_exe, CHAIN, EARLIER_PANIC_AT_A_LATER_JOIN, FIRST_PANIC, TASKS,
    };
    let runs = std::env::var("OSKA_STRESS_RUNS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(5);
    let programs = [
        ("counted results", COUNTED),
        ("join in a task", JOIN_IN_TASK),
        ("nested scope", NESTED_SCOPE),
        ("scopes in a loop", SCOPES_IN_A_LOOP),
        ("a scope left early", LEFT_EARLY),
        ("slow earlier panic", SLOW_PANIC),
        ("one value shared by many tasks", SHARED),
        ("tasks that allocate", TASKS),
        ("a chain of joins", CHAIN),
        ("first panic in spawn order", FIRST_PANIC),
        (
            "earlier panic at a later join",
            EARLIER_PANIC_AT_A_LATER_JOIN,
        ),
    ];
    let mut failures = Vec::new();
    for (name, src) in programs {
        let (plain_dir, plain_exe) = build_exe(src, false);
        let (threaded_dir, threaded_exe) = build_exe(src, true);
        let plain = run_exe(&plain_exe);
        let mut differing = 0;
        for _ in 0..runs {
            if run_exe(&threaded_exe) != plain {
                differing += 1;
            }
        }
        if differing > 0 {
            failures.push(format!("{name}: {differing} of {runs} runs differ"));
        }
        let _ = std::fs::remove_dir_all(plain_dir);
        let _ = std::fs::remove_dir_all(threaded_dir);
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// ---- The programs ------------------------------------------------------------

const COUNTED: &str = "struct Card { title: String, tags: List<String> }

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

const JOIN_IN_TASK: &str = "fn main(io: Stdout) -> Result<(), IoError> {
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

const NESTED_SCOPE: &str = "fn inner(n: Int) -> Int {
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

const SCOPES_IN_A_LOOP: &str = "fn main(io: Stdout) -> Result<(), IoError> {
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

const LEFT_EARLY: &str = "fn work(n: Int) -> Int {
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

const SLOW_PANIC: &str = "fn slow_boom(n: Int) -> Int {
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

const SHARED: &str = "fn weigh(items: List<Int>, label: String, n: Int) -> Int {
    var sum = 0
    for item in items {
        sum = sum + item
    }
    sum + label.len() * n
}

fn main(io: Stdout) -> Result<(), IoError> {
    let items = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    let label = \"shared\"
    let total = scope |s| {
        var tasks: List<Task<Int>> = []
        var n = 0
        while n < 40 {
            tasks.push(s.spawn(|| weigh(items, label, n)))
            n = n + 1
        }
        var all = 0
        for t in tasks {
            all = all + t.join()
        }
        all
    }
    io.println(\"{total}\")
}
";
