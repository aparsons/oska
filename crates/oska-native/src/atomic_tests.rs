// SPDX-License-Identifier: Apache-2.0
//! The atomic instructions (`Inst::AtomicAdd`, `Inst::AtomicCas`) on real
//! hardware: a module that uses each, built into an executable for the
//! machine the tests run on and run. The instruction forms' encodings are
//! tested in `x86_64/encode/tests.rs` and `aarch64/tests.rs`; this shows the
//! code they make does what the IR says, including how the old value
//! comes back, and on an aarch64 machine with ARMv8.1 atomics, both forms.
//! Only Linux, where an executable runs without signing or a loader.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use crate::ir::{Cond, Function, Inst, Module, Symbol, Width};
use crate::target::{Code, Target};
use std::os::unix::fs::PermissionsExt;

/// The Linux system call `exit_group` for this machine (`exit` would end only the calling thread).
#[cfg(target_arch = "x86_64")]
const EXIT: u16 = 231;
#[cfg(target_arch = "aarch64")]
const EXIT: u16 = 94;

/// A `main` that runs the operations on the data word at offset 0 and exits
/// with a bit set for each result that was as expected, `CHECKS` in all.
fn module() -> Module {
    let mut insts = vec![
        // t0 = &word; word = 5.
        Inst::Addr {
            dst: 0,
            symbol: Symbol::Data(0),
        },
        Inst::Const { dst: 1, value: 5 },
        Inst::Store {
            width: Width::W64,
            base: 0,
            offset: 0,
            src: 1,
        },
        // t3 = the old 5; the word is 8.
        Inst::Const { dst: 2, value: 3 },
        Inst::AtomicAdd {
            dst: 3,
            base: 0,
            src: 2,
        },
        Inst::Load {
            width: Width::W64,
            dst: 4,
            base: 0,
            offset: 0,
        },
        // A swap that happens: t7 = the old 8; the word is 100.
        Inst::Const { dst: 5, value: 8 },
        Inst::Const { dst: 6, value: 100 },
        Inst::AtomicCas {
            dst: 7,
            base: 0,
            expected: 5,
            new: 6,
        },
        Inst::Load {
            width: Width::W64,
            dst: 8,
            base: 0,
            offset: 0,
        },
        // A swap that does not: t11 = the old 100; the word stays 100.
        Inst::Const { dst: 9, value: 7 },
        Inst::Const {
            dst: 10,
            value: 200,
        },
        Inst::AtomicCas {
            dst: 11,
            base: 0,
            expected: 9,
            new: 10,
        },
        Inst::Load {
            width: Width::W64,
            dst: 12,
            base: 0,
            offset: 0,
        },
        // A negative addend wraps: t14 = the old 100; the word is 99.
        Inst::Const { dst: 13, value: -1 },
        Inst::AtomicAdd {
            dst: 14,
            base: 0,
            src: 13,
        },
        Inst::Load {
            width: Width::W64,
            dst: 15,
            base: 0,
            offset: 0,
        },
        // The sum of the checks, in t60.
        Inst::Const { dst: 60, value: 0 },
    ];
    let expected = [
        (3, 5),
        (4, 8),
        (7, 8),
        (8, 100),
        (11, 100),
        (12, 100),
        (14, 100),
        (15, 99),
    ];
    for (i, (temp, value)) in expected.into_iter().enumerate() {
        let want = 16 + i as u32;
        let ok = 40 + i as u32;
        insts.push(Inst::Const {
            dst: want,
            value: value as i64,
        });
        insts.push(Inst::Compare {
            cond: Cond::Eq,
            dst: ok,
            lhs: temp,
            rhs: want,
        });
        insts.push(Inst::BinaryImm {
            op: crate::ir::BinOp::Shl,
            dst: ok,
            lhs: ok,
            imm: i as i64,
        });
        insts.push(Inst::Binary {
            op: crate::ir::BinOp::Or,
            dst: 60,
            lhs: 60,
            rhs: ok,
        });
    }
    insts.push(Inst::Syscall {
        dst: 61,
        number: EXIT,
        args: vec![60],
    });
    insts.push(Inst::Return(61));
    let cold = insts.len();
    Module {
        functions: vec![Function {
            name: "main".to_string(),
            params: 0,
            temps: 64,
            labels: 0,
            insts,
            cold,
        }],
        entry: 0,
        rodata: Vec::new(),
        data_size: 16,
        extra_args: 0,
        callback: None,
        stack: 0,
        secret_users: Vec::new(),
    }
}

/// One bit for each of the eight results that was as expected.
const CHECKS: i32 = 0xff;

/// Write `text` as an executable and run it: its exit status.
/// Run `start`, again while Linux says "text file busy": another test's
/// `fork` may hold the file's write descriptor for a moment after this
/// test wrote and closed it.
pub(super) fn retry_busy<T>(start: impl Fn() -> std::io::Result<T>) -> T {
    let mut tries = 0;
    loop {
        match start() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            result => return result.expect("the executable runs"),
        }
    }
}

fn run(name: &str, text: &dyn Code, module: &Module) -> i32 {
    let target = Target::host().expect("a Linux host with a target");
    let bytes = target.file(
        text,
        &module.rodata,
        module.data_size,
        module.stack,
        &[],
        None,
        None,
    );
    let dir = std::env::temp_dir().join(format!("oska-atomics-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let path = dir.join("main");
    // Test threads run in parallel and start processes. A fork between this
    // thread's open for writing and the exec leaves a copy of the descriptor
    // in the child, and the kernel refuses to run the file meanwhile
    // (`ETXTBSY`, "Text file busy"). So the bytes go to a scratch file, never
    // run, and `cp`, a process of its own, writes the executable (as in
    // crates/oska-run/tests/common/native.rs).
    let scratch = dir.join("bytes");
    retry_busy(|| std::fs::write(&scratch, &bytes));
    let copied = std::process::Command::new("cp")
        .arg(&scratch)
        .arg(&path)
        .status()
        .expect("cp runs");
    assert!(copied.success(), "cp copies the executable");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the executable is marked executable");
    let status = retry_busy(|| std::process::Command::new(&path).status());
    let _ = std::fs::remove_dir_all(&dir);
    status.code().expect("the executable exits")
}

#[test]
fn the_default_form_does_what_the_ir_says() {
    let module = module();
    let target = Target::host().expect("a Linux host with a target");
    let text = target.emit(&module).expect("the module is emitted");
    assert_eq!(run("default", &*text, &module), CHECKS);
}

/// The ARMv8.1 form, where this machine has it (`HWCAP_ATOMICS`).
#[cfg(target_arch = "aarch64")]
#[test]
fn the_armv8_1_form_does_what_the_ir_says_where_the_machine_has_it() {
    let has = std::fs::read_to_string("/proc/cpuinfo")
        .expect("cpuinfo is readable")
        .lines()
        .any(|line| {
            line.starts_with("Features") && line.split_whitespace().any(|f| f == "atomics")
        });
    if !has {
        return;
    }
    let module = module();
    let text = crate::aarch64::emit_with(&module, true).expect("the module is emitted");
    assert_eq!(run("lse", &text, &module), CHECKS);
}

/// `SetThreadPointer` makes the block this thread's, with its own address in
/// its first word, and `ThreadPointer` reads it back: the exit status has
/// a bit for each of those two facts.
#[test]
fn the_thread_pointer_reads_back_what_was_set() {
    let insts = vec![
        Inst::Addr {
            dst: 0,
            symbol: Symbol::Data(0),
        },
        Inst::SetThreadPointer { src: 0 },
        Inst::ThreadPointer { dst: 1 },
        Inst::Compare {
            cond: Cond::Eq,
            dst: 2,
            lhs: 1,
            rhs: 0,
        },
        Inst::Load {
            width: Width::W64,
            dst: 3,
            base: 0,
            offset: 0,
        },
        Inst::Compare {
            cond: Cond::Eq,
            dst: 4,
            lhs: 3,
            rhs: 0,
        },
        Inst::BinaryImm {
            op: crate::ir::BinOp::Shl,
            dst: 4,
            lhs: 4,
            imm: 1,
        },
        Inst::Binary {
            op: crate::ir::BinOp::Or,
            dst: 5,
            lhs: 2,
            rhs: 4,
        },
        Inst::Syscall {
            dst: 6,
            number: EXIT,
            args: vec![5],
        },
        Inst::Return(6),
    ];
    let cold = insts.len();
    let module = Module {
        functions: vec![Function {
            name: "main".to_string(),
            params: 0,
            temps: 8,
            labels: 0,
            insts,
            cold,
        }],
        entry: 0,
        rodata: Vec::new(),
        data_size: 16,
        extra_args: 0,
        callback: None,
        stack: 0,
        secret_users: Vec::new(),
    };
    let target = Target::host().expect("a Linux host with a target");
    let text = target.emit(&module).expect("the module is emitted");
    assert_eq!(run("thread-pointer", &*text, &module), 3);
}

/// `StartThread` starts a thread on a stack the program made, which calls
/// its function with the word at the top of that stack and stores the
/// result where the first thread, which waits for it, reads it: the exit
/// status is that result, 21 + 21.
#[test]
fn a_started_thread_runs_its_function_with_its_argument() {
    let main = vec![
        // t0 = &result; t1 = the new thread's block, its own address in its
        // first word; t2 = the new stack's top, 16-aligned, whose first
        // word is the argument 21.
        Inst::Addr {
            dst: 0,
            symbol: Symbol::Data(0),
        },
        Inst::Addr {
            dst: 1,
            symbol: Symbol::Data(64),
        },
        Inst::Store {
            width: Width::W64,
            base: 1,
            offset: 0,
            src: 1,
        },
        Inst::Addr {
            dst: 2,
            symbol: Symbol::Data(8176),
        },
        Inst::Const { dst: 3, value: 21 },
        Inst::Store {
            width: Width::W64,
            base: 2,
            offset: 0,
            src: 3,
        },
        Inst::StartThread {
            dst: 4,
            stack: 2,
            block: 1,
            callee: 1,
            depth: 100,
        },
        // Wait for the result word to become non-zero.
        Inst::Label(0),
        Inst::Load {
            width: Width::W64,
            dst: 5,
            base: 0,
            offset: 0,
        },
        Inst::JumpIfZero { cond: 5, target: 0 },
        Inst::Syscall {
            dst: 6,
            number: EXIT,
            args: vec![5],
        },
        Inst::Return(6),
    ];
    let child = vec![
        // t0 = the argument; the result = argument + 21.
        Inst::Const { dst: 1, value: 21 },
        Inst::Binary {
            op: crate::ir::BinOp::Add,
            dst: 2,
            lhs: 0,
            rhs: 1,
        },
        Inst::Addr {
            dst: 3,
            symbol: Symbol::Data(0),
        },
        Inst::Store {
            width: Width::W64,
            base: 3,
            offset: 0,
            src: 2,
        },
        Inst::Return(2),
    ];
    let function = |name: &str, params: u32, temps: u32, labels: u32, insts: Vec<Inst>| {
        let cold = insts.len();
        Function {
            name: name.to_string(),
            params,
            temps,
            labels,
            insts,
            cold,
        }
    };
    let module = Module {
        functions: vec![
            function("main", 0, 8, 1, main),
            function("child", 1, 4, 0, child),
        ],
        entry: 0,
        rodata: Vec::new(),
        data_size: 8192,
        extra_args: 0,
        callback: None,
        stack: 0,
        secret_users: Vec::new(),
    };
    let target = Target::host().expect("a Linux host with a target");
    let text = target.emit(&module).expect("the module is emitted");
    assert_eq!(run("start-thread", &*text, &module), 42);
}

/// A program that allocates: a list that grows, texts built and dropped,
/// and a large text, so every size class and a large mapping are used.
const ALLOCATING: &str = "fn main(io: Stdout) -> Result<(), IoError> {
    var items: List<String> = []
    var i = 0
    while i < 2000 {
        items.push(\"item {i}\")
        i = i + 1
    }
    var big = \"\"
    var j = 0
    while j < 300 {
        big = \"{big}0123456789\"
        j = j + 1
    }
    let count = items.len()
    let size = big.len()
    io.println(\"{count} {size}\")
}
";

pub(super) fn build_run(src: &str, threads: bool) -> (i32, String) {
    let (code, out, _) = build_run_all(src, threads);
    (code, out)
}

/// [`build_run`], and what the program wrote to standard error.
pub(super) fn build_run_all(src: &str, threads: bool) -> (i32, String, String) {
    let (dir, path) = build_exe(src, threads);
    let outcome = run_exe(&path);
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

/// Build `src` (for threads or not) to an executable in a new scratch
/// directory: the directory, which the caller removes, and the file.
pub(super) fn build_exe(src: &str, threads: bool) -> (std::path::PathBuf, std::path::PathBuf) {
    let report = oska_check::check_module(src);
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("the program checks");
    let rt = oska_check::check_toolchain_rt();
    assert!(rt.diagnostics.is_empty(), "{:?}", rt.diagnostics);
    let rt = rt.program.expect("std.rt checks");
    let target = Target::host().expect("a Linux host with a target");
    let module = if threads {
        crate::lower::program_threaded(
            &program,
            &rt,
            &crate::Unplaced,
            crate::lower::Entry::Main,
            target,
        )
    } else {
        crate::lower::program(
            &program,
            &rt,
            &crate::Unplaced,
            crate::lower::Entry::Main,
            target,
            oska_check::limits::Limits::NONE,
            false,
        )
    }
    .expect("the program lowers");
    let text = target.emit(&module).expect("the module is emitted");
    let bytes = target.file(
        &*text,
        &module.rodata,
        module.data_size,
        module.stack,
        &[],
        None,
        None,
    );
    // One directory for each call: two tests of this process build in
    // parallel, and one's cleanup must not remove the other's file.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "oska-threaded-{}-{}-{}",
        std::process::id(),
        if threads { "on" } else { "off" },
        CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let path = dir.join("main");
    retry_busy(|| std::fs::write(&path, &bytes));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the executable is marked executable");
    (dir, path)
}

/// Run the executable at `path`: its exit code, standard output and
/// standard error.
pub(super) fn run_exe(path: &std::path::Path) -> (i32, String, String) {
    let out = retry_busy(|| std::process::Command::new(path).output());
    (
        out.status.code().expect("the executable exits"),
        String::from_utf8(out.stdout).expect("UTF-8 output"),
        String::from_utf8(out.stderr).expect("UTF-8 output"),
    )
}

#[test]
fn a_program_built_for_threads_allocates_from_its_thread_block_and_prints_the_same() {
    let plain = build_run(ALLOCATING, false);
    assert_eq!(plain, (0, "2000 3000\n".to_string()));
    assert_eq!(build_run(ALLOCATING, true), plain);
}

/// Built for threads or not, the arena is where the allocator's words are:
/// not built for them, the program's code reads the process's words as
/// before (`Addr`), so it is the code it always was.
#[test]
fn a_program_not_built_for_threads_never_reads_the_thread_pointer() {
    let report = oska_check::check_module(ALLOCATING);
    let program = report.program.expect("the program checks");
    let rt = oska_check::check_toolchain_rt()
        .program
        .expect("std.rt checks");
    let target = Target::host().expect("a Linux host with a target");
    let plain = crate::lower::program(
        &program,
        &rt,
        &crate::Unplaced,
        crate::lower::Entry::Main,
        target,
        oska_check::limits::Limits::NONE,
        false,
    )
    .expect("the program lowers");
    let threaded = crate::lower::program_threaded(
        &program,
        &rt,
        &crate::Unplaced,
        crate::lower::Entry::Main,
        target,
    )
    .expect("the program lowers");
    let reads = |m: &Module| {
        m.functions
            .iter()
            .flat_map(|f| &f.insts)
            .filter(|i| {
                matches!(
                    i,
                    Inst::ThreadPointer { .. } | Inst::SetThreadPointer { .. }
                )
            })
            .count()
    };
    assert_eq!(reads(&plain), 0);
    assert!(reads(&threaded) > 0);
}

/// Reference counts are atomic in a program built for threads (an object
/// may be reachable from two threads) and plain loads and stores in one
/// that is not, which is the code it always was.
#[test]
fn reference_counts_are_atomic_only_in_a_program_built_for_threads() {
    let report = oska_check::check_module(ALLOCATING);
    let program = report.program.expect("the program checks");
    let rt = oska_check::check_toolchain_rt()
        .program
        .expect("std.rt checks");
    let target = Target::host().expect("a Linux host with a target");
    let plain = crate::lower::program(
        &program,
        &rt,
        &crate::Unplaced,
        crate::lower::Entry::Main,
        target,
        oska_check::limits::Limits::NONE,
        false,
    )
    .expect("the program lowers");
    let threaded = crate::lower::program_threaded(
        &program,
        &rt,
        &crate::Unplaced,
        crate::lower::Entry::Main,
        target,
    )
    .expect("the program lowers");
    let adds = |m: &Module| {
        m.functions
            .iter()
            .flat_map(|f| &f.insts)
            .filter(|i| matches!(i, Inst::AtomicAdd { .. }))
            .count()
    };
    assert_eq!(adds(&plain), 0);
    assert!(adds(&threaded) > 0);
}

/// A panic three calls deep reports the same frames when the thread's
/// call stack (word 50), the deferred drops (24 to 27) and the rest of its
/// words are the thread's own, found from its block.
const PANICKING: &str = "fn third(items: List<Int>, at: Int) -> Int {
    items.at(at)
}

fn second(items: List<Int>, at: Int) -> Int {
    third(items, at) + 1
}

fn first(items: List<Int>, at: Int) -> Int {
    second(items, at) + 1
}

fn main(io: Stdout) -> Result<(), IoError> {
    let f = |x: Int| x + 1
    let items = [1, 2, 3]
    let good = f(first(items, 1))
    io.println(\"{good}\")?
    let bad = first(items, 9)
    io.println(\"{bad}\")
}
";

#[test]
fn a_panic_reports_the_same_frames_from_the_threads_own_call_stack() {
    let plain = build_run_all(PANICKING, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    assert!(plain.1.starts_with("5\n"), "{plain:?}");
    assert!(plain.2.contains("third"), "{plain:?}");
    assert_eq!(build_run_all(PANICKING, true), plain);
}

/// Tasks that allocate, joined in an order other than the one they were
/// spawned in, and tasks never joined: the end of the scope waits for them.
pub(super) const TASKS: &str = "fn build(n: Int) -> String {
    var text = \"\"
    var i = 0
    while i < 200 {
        text = \"{text}{n}\"
        i = i + 1
    }
    text
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        var handles: List<Task<String>> = []
        var k = 0
        while k < 40 {
            handles.push(s.spawn(|| build(k)))
            k = k + 1
        }
        let last = s.spawn(|| build(99))
        var sum = last.join().len()
        for h in handles {
            sum = sum + h.join().len()
        }
        let _ = s.spawn(|| build(7))
        let _ = s.spawn(|| build(8))
        sum
    }
    io.println(\"{total}\")
}
";

/// A program built for threads runs its tasks on the pool's workers and
/// prints what the plain build prints.
#[test]
fn tasks_run_on_the_pool_and_give_the_same_output_as_in_order() {
    let plain = build_run(TASKS, false);
    assert_eq!(plain.0, 0, "{plain:?}");
    // Task n gives 200 copies of n's digits: 200 characters for n < 10,
    // 400 for the other 30 and for 99.
    assert_eq!(plain.1, "14400\n");
    for _ in 0..20 {
        assert_eq!(build_run(TASKS, true), plain);
    }
}

/// Tasks that hold a capability never go to the pool (ADR 0046): their
/// output comes in spawn order, as the plain build gives it.
const CAPABILITY_TASKS: &str = "fn say(io: Stdout, n: Int) -> Int {
    let _ = io.println(\"task {n}\")
    n
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        var handles: List<Task<Int>> = []
        var k = 0
        while k < 30 {
            handles.push(s.spawn(|| say(io, k)))
            k = k + 1
        }
        var sum = 0
        for h in handles {
            sum = sum + h.join()
        }
        sum
    }
    io.println(\"{total}\")
}
";

#[test]
fn tasks_that_hold_a_capability_stay_in_spawn_order_on_a_threaded_build() {
    let plain = build_run(CAPABILITY_TASKS, false);
    assert_eq!(plain.0, 0, "{plain:?}");
    for _ in 0..10 {
        assert_eq!(build_run(CAPABILITY_TASKS, true), plain);
    }
}

/// A chain of 200 tasks, each joining the next one, on a pool of 3
/// workers: a waiting task never needs a worker of its own to finish,
/// because a join runs a task nobody has claimed and waits for one that
/// somebody is running (ADR 0046).
pub(super) const CHAIN: &str = "fn chain(n: Int) -> Int {
    if n == 0 {
        return 1
    }
    scope |s| {
        let next = s.spawn(|| chain(n - 1))
        next.join() + 1
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    let depth = chain(200)
    io.println(\"{depth}\")
}
";

#[test]
fn a_chain_of_200_joins_ends_on_a_pool_of_three_workers() {
    let plain = build_run(CHAIN, false);
    assert_eq!(plain, (0, "201\n".to_string()));
    for _ in 0..10 {
        assert_eq!(build_run(CHAIN, true), plain);
    }
}

const PANICKING_TASK: &str = "fn boom(items: List<Int>, at: Int) -> Int {
    items.at(at)
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        let a = s.spawn(|| boom([1, 2, 3], 1))
        let b = s.spawn(|| boom([1, 2, 3], 9))
        a.join() + b.join()
    }
    io.println(\"{total}\")
}
";

#[test]
fn a_panic_in_a_task_ends_the_program_the_same_way_on_a_threaded_build() {
    let plain = build_run_all(PANICKING_TASK, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    assert!(plain.2.contains("boom"), "{plain:?}");
    for _ in 0..10 {
        assert_eq!(build_run_all(PANICKING_TASK, true), plain);
    }
}

/// A run under a limit sends no task to the pool: the lowering never
/// calls `task_dispatch` (ADR 0046), so it is not in the module; without a
/// limit it is.
#[test]
fn a_run_under_a_limit_never_dispatches_a_task() {
    let program = oska_check::check_module(TASKS)
        .program
        .expect("the program checks");
    let rt = oska_check::check_toolchain_rt()
        .program
        .expect("std.rt checks");
    let target = Target::host().expect("a Linux host with a target");
    let dispatches = |limits: oska_check::limits::Limits| {
        crate::lower::program_threaded_under(
            &program,
            &rt,
            &crate::Unplaced,
            crate::lower::Entry::Main,
            target,
            limits,
        )
        .expect("the program lowers")
        .functions
        .iter()
        .any(|function| function.name.ends_with("task_dispatch"))
    };
    assert!(dispatches(oska_check::limits::Limits::NONE));
    for limits in [
        oska_check::limits::Limits {
            max_steps: Some(1 << 40),
            ..oska_check::limits::Limits::NONE
        },
        oska_check::limits::Limits {
            max_memory: Some(1 << 40),
            ..oska_check::limits::Limits::NONE
        },
        oska_check::limits::Limits {
            timeout: Some(1 << 30),
            ..oska_check::limits::Limits::NONE
        },
        oska_check::limits::Limits {
            max_output: Some(1 << 40),
            ..oska_check::limits::Limits::NONE
        },
    ] {
        assert!(!dispatches(limits), "{limits:?}");
    }
}

/// What the program writes between a task's spawn and its join is still
/// written when the task panics: the panic comes out at the join, as it
/// does when tasks run in order.
const OUTPUT_BEFORE_THE_JOIN: &str = "fn boom(items: List<Int>, at: Int) -> Int {
    items.at(at)
}

fn busy(n: Int) -> Int {
    var total = 0
    var i = 0
    while i < n {
        total = total + i
        i = i + 1
    }
    total
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        let bad = s.spawn(|| boom([1, 2, 3], 9))
        let _ = busy(3000000)
        io.println(\"before the join\")?
        bad.join()
    }
    io.println(\"{total}\")
}
";

#[test]
fn a_task_panic_on_a_worker_comes_out_at_the_join() {
    let plain = build_run_all(OUTPUT_BEFORE_THE_JOIN, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    assert!(plain.1.contains("before the join"), "{plain:?}");
    for _ in 0..10 {
        assert_eq!(build_run_all(OUTPUT_BEFORE_THE_JOIN, true), plain);
    }
}

/// Of several panicking tasks that nobody joins, the first spawned is the
/// one the end of the block raises.
pub(super) const FIRST_PANIC: &str = "fn boom(items: List<Int>, at: Int) -> Int {
    items.at(at)
}

fn main(io: Stdout) -> Result<(), IoError> {
    scope |s| {
        let _ = s.spawn(|| boom([1], 5))
        let _ = s.spawn(|| boom([1, 2], 6))
        let _ = s.spawn(|| boom([1, 2, 3], 7))
        let _ = s.spawn(|| boom([1, 2, 3, 4], 8))
    }
    io.println(\"not reached\")
}
";

#[test]
fn the_first_panic_in_spawn_order_ends_the_scope() {
    let plain = build_run_all(FIRST_PANIC, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    for _ in 0..20 {
        assert_eq!(build_run_all(FIRST_PANIC, true), plain);
    }
}

/// Joining a later task after an earlier one has panicked raises the
/// earlier panic, as the interpreter's join does, and the later task's
/// output is never written.
pub(super) const EARLIER_PANIC_AT_A_LATER_JOIN: &str = "fn boom(items: List<Int>, at: Int) -> Int {
    items.at(at)
}

fn busy(n: Int) -> Int {
    var total = 0
    var i = 0
    while i < n {
        total = total + i
        i = i + 1
    }
    total
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        let _first = s.spawn(|| boom([1], 5))
        let later = s.spawn(|| busy(10))
        let _ = busy(5000000)
        io.println(\"before the join\")?
        later.join()
    }
    io.println(\"{total}\")
}
";

#[test]
fn an_earlier_panic_comes_out_at_the_join_of_a_later_task() {
    let plain = build_run_all(EARLIER_PANIC_AT_A_LATER_JOIN, false);
    assert_eq!(plain.0, 101, "{plain:?}");
    for _ in 0..10 {
        assert_eq!(build_run_all(EARLIER_PANIC_AT_A_LATER_JOIN, true), plain);
    }
}
