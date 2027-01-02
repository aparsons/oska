<!-- SPDX-License-Identifier: Apache-2.0 -->
# Native threads for parallel tasks (#970, #971)

Status: design for review. Nothing here is built yet. It covers spec #963, tickets #970 (Linux) and #971 (macOS and Windows). ADR 0046 sets the rules; this note says what the native backend needs to follow them.

## Where native stands today

- `scope`, `spawn` and `join` run in the interpreter's old one-at-a-time order. A scope is `[count][closed][head][tail]`, a queue of tasks not yet started. `join` and the end of a scope run the queue on the calling thread (`crates/oska-native/src/lower/tasks.rs`).
- The backend writes its own x86_64 and aarch64 machine code. The runtime is Oska code in `std.rt`, which reaches the OS through one-call intrinsics (ADR 0013, 0015, 0020).
- The IR (`ir.rs`) has no atomic operation, no thread-local value and no way to start a thread. Reference counts are plain loads and stores on an object's first word. The step count and call depth are single process-wide values, and `Inst::CallOnStack` switches the entry stack only once, in `_start`.
- Native refuses `scope(sched)` with `E0390`, so native threads only need to cover tasks that hold no capability.

## What parallel pure tasks need

1. **Atomic reference counts.** New IR instructions: atomic add (`lock xadd` on x86_64, `ldaddal` on aarch64, which needs ARMv8.1, or an `ldaxr`/`stlxr` loop) and compare-and-swap for the claim of an unstarted task. Every count change on an object reachable from two threads must use them. Static objects (count `-1`) stay untouched. Plain counts stay for objects that never leave one task: the check can say which, but the first version should use atomic counts for every count and measure.
2. **Per-thread arenas (Adam's choice, 2026-12-03).** Each thread allocates from its own arena, so allocation scales with threads. A task's result and any object that crosses threads is freed by a thread other than the one that allocated it, so each arena has a shared, atomically pushed list of remote frees that its owner drains. The arena of a thread that ends is handed to the pool, not unmapped, so its live objects stay valid. Memory use is higher because each thread keeps its own free space. This is a redesign of the allocator every program uses, so it stays behind the build flag.
3. **Per-thread state.** The call depth, the step counter under `--max-steps`, the panic site and the crash-handler stack are per-thread. ADR 0046 already runs every task in order on one thread under any limit, so the step counter stays single-threaded. Depth and the panic site need a per-thread slot, found from a thread register (`fs` base on x86_64, `tpidr_el0` on aarch64).
4. **Thread start and park.** Linux needs `clone` with a new stack from `mmap`, and `futex` wait and wake, as new intrinsics (`rt_sys_clone`, `rt_sys_futex`). Each is one call, as ADR 0013 requires. The worker entry uses `CallOnStack`-like switching with the depth limit.
5. **Pool and scan, in Oska.** The worker pool, claim, park on join and wake follow `oska-run`'s `tasks.rs`: a shared locked state, owner-waits rule, unstarted join runs the task itself after an atomic claim. The lock is a futex word with the usual three states.
6. **Panics across threads.** A panic in a worker must reach the joiner as the interpreter does (the span of the `spawn`). The worker stores it in the task and wakes the joiner.

## What is not in the first version

- `scope(sched)` and tasks that hold a capability stay in spawn order (the same rule the interpreter already follows for capability tasks without a `Sched`).
- macOS and Windows (#971). They reuse the IR and the pool; only the intrinsics change (`__ulock_wait`/`__ulock_wake` and `pthread_create` through libSystem; `WaitOnAddress`, `WakeByAddress*` and `CreateThread`). Each is one platform call under ADR 0015 and ADR 0020.

## Risk

This changes the allocator, the reference counts and the entry code that every program uses, in two assemblers, with no memory checker for generated code. The plan keeps the change behind one build flag until the differential suite and the stress test pass, so a program with no `scope` runs exactly the code it runs today.

## Plan

1. Atomic add and compare-and-swap in the IR and both assemblers, with encoding tests. No behaviour change.
2. Per-thread arenas with a remote-free list, behind the flag, tested on one thread with a simulated remote free. Split in three, below.
3. Per-thread depth and panic slot, behind the flag.
4. `rt_sys_clone` and `rt_sys_futex` on Linux x86_64, then aarch64.
5. Worker pool and scan in `std.rt` and `tasks.rs`; the differential suite `native_parallel` against the interpreter.
6. Stress test with many seeds in the nightly job.
7. #971: macOS and Windows.

## Decisions

- Allocator: per-thread arenas from the start (Adam, 2026-12-03).
- aarch64 atomics: support both (Adam, 2026-12-03). The backend emits both forms and a program picks one at startup. Design below.

## aarch64: both atomic forms

- **Two encodings of each atomic IR instruction.** The v8.1 form (`ldaddal`, `casal`) and the v8.0 form (`ldaxr`/`stlxr` loop). Both get encoding tests.
- **One flag chosen at startup.** `_start` sets a word in writable data to 1 if the core has v8.1 atomics. Each atomic site loads the flag and branches to one of the two forms. The branch is predictable, so it costs about one cycle, and one binary runs on every aarch64 core.
- **Detection, one platform call each.** Linux reads `AT_HWCAP` bit `HWCAP_ATOMICS` from the auxiliary vector that follows envp on the entry stack, so it needs no system call. macOS asks `sysctlbyname("hw.optional.armv8_1_atomics")` through libSystem (ADR 0015). Windows calls `IsProcessorFeaturePresent(PF_ARM_V81_ATOMIC_INSTRUCTIONS_AVAILABLE)` in kernel32 (ADR 0020).
- **Test both paths on one machine.** A hidden build option forces the flag to 0, so CI on a v8.1 runner exercises the loops. Both forms run in the differential suite and the stress test.
- **x86_64** has one form (`lock xadd`, `lock cmpxchg`) and no flag.
- Cost: a few more bytes per atomic site and one extra data word. A later change can drop the branch for a build that targets v8.1 only.

## Step 2 in three parts (2026-12-05)

The runtime's writable words (`rt.osk`, "Memory") are one block shared by the whole process. Per-thread arenas need a block of the thread's own, found from a thread pointer.

- **2a, the thread pointer (done in the PR that adds this section).** `Inst::ThreadPointer` and `Inst::SetThreadPointer`: on Linux x86_64 the pointer is the FS base (`arch_prctl`, read as `mov r, fs:[0]`); on aarch64 it is `tpidr_el0` (`mrs`, `msr`). The block's first word holds its own address, so both targets read it the same way. The main thread keeps the process's own block, so a program that never starts a worker never sets a pointer and runs as today. macOS and Windows come with #971.
- **2b, per-thread words.** Words that must be per thread, from the list in `rt.osk`: 0 to 9 and 40 to 44 (free lists and the chunk), 22 and 23 (the kept large mapping), 24 to 27 (deferred drops), 50 (the call stack, whose depth register `r15` is already per thread). Words that stay shared and read-only after start: 10 to 12 (arguments, environment). Words that a pure task never touches, because they belong to effects it cannot perform: 13 to 21 (the standard streams and `Random`), 32 to 38 and 52 to 53 (the test host and approvals), 45 to 49 (Windows handles and console), 51 (budgets). Words that need care: 28 (the one-byte texts are made on first use, so they must be made before a worker starts), 29 and 30 (the fault report), and 39, 54, 55 (the limits), which ADR 0046 already keeps on one thread by running every task in order under a limit. 2b moves the per-thread words behind a `thread_block()` function that returns the thread pointer for a worker and the process block for the main thread, with a build flag so programs without parallel tasks keep today's code.
- **2c, arenas and remote frees.** A chunk is 1 MiB and aligned to 1 MiB, so a block's chunk header, found by masking its address, names the arena that owns it. `free` on an object of another arena pushes it, with an atomic compare-and-swap, onto that arena's remote-free stack; the owner drains the stack when its free list runs dry. A large object has its own mapping and is returned to the system by whoever frees it. An arena of a thread that ends is handed to the pool, not unmapped, because objects of other threads may still point into it.

### What 2b did (2026-12-08)

2b is narrower than the list above: it makes the allocator's own words the thread's. `std.rt`'s `alloc`, `try_alloc`, `carve` and `free` read the free lists (0 to 7, 40 to 44), the current chunk (8, 9) and the kept large mapping (22, 23) through `arena(index)`, which is `rt_mem_arena()` plus the index. A program not built for threads lowers `rt_mem_arena()` to the address of the runtime's words, as `rt_mem_globals()` always was, so one arena is the process's. A program built for threads (`Lowering::threads`, set only by tests until a worker pool exists) starts with `thread_start`, which maps the first thread's block (its own address, then its arena's) and makes it the thread pointer, and `rt_mem_arena()` reads the arena from it.

Not byte-for-byte the code it was, so the plan's "programs without parallel tasks keep today's code" holds for behaviour, not for bytes: an executable of a small program has the same size, but its functions are in another order, so addresses differ (the wasm module grows by 36 bytes). The plan's `thread_block()` is `arena(index)` over `rt_mem_arena()` here, which returns the arena rather than the block; word 28 (the one-byte texts) is made before a worker starts in 2c. The words still to make per thread are 24 to 27 (deferred drops) and 50 (the call stack); 2c does them with the worker's block, because only a worker needs them to differ from the process's.

### What 2c did (2026-12-09)

2c is the allocator's half of the arenas; the worker pool, its start and the arena pool come next. A program built for threads (`rt_mem_threads()` is a constant 1) maps its chunks twice their size and uses the half aligned to 1 MiB, whose first word is the address of the arena that carved it, so `free` finds the owner by masking the block's address. A block of another arena is pushed, with `rt_mem_cas` (`Inst::AtomicCas`), onto the owner's remote-free stack, word 54 of its arena (so `GLOBALS` is 55 and the step and memory-report words moved up one); the link is the block's second word, so its class stays in the first. When a size class's list is empty `alloc` takes the whole stack with one compare-and-swap and sorts it onto the lists. Not a program built for threads: the same code as 2b plus a branch on the constant. A test build runs `arena_selftest` before `main`: it makes two arenas by hand, frees blocks of the first in the second, and checks that the first gets them back and the second keeps its own.

Still to do: per-thread words 24 to 27 and 50 and the worker's own block (the pool), word 28 before a worker starts, and the arena pool for threads that end.

### What step 3 did first: atomic reference counts (2026-12-09)

Plan item 1's use of the atomic instructions. Generated code changes an object's count in `retain` and `release` (`lower/refs.rs`) and in the function-value unshare (`lower/data.rs`); `std.rt` does in `retain` and where a list or buffer is unshared or reserved (`list_reserve`, `list_unshare`, `bytes_reserve`). All go through one add: in a program built for threads it is an `AtomicAdd` (`Inst::AtomicAdd`, through the `rt_mem_count_add` intrinsic in `std.rt`), else the load and store it always was. The thread that sees the old count 1 on a release owns the object alone and frees it. A static object (count below zero) is still skipped by a plain load first. Tests (`atomic_tests.rs`): the threaded allocating program prints what the plain one does, and a threaded build has atomic adds where a plain one has none.

Known limit: where `std.rt` drops its reference to a shared list or buffer after copying it, a second thread doing the same at once can take the count to zero without anyone freeing the object. That leaks the object, never frees it early; the pool step (which can free there with the item types known) fixes it. A plain load for the "count is 1, so unique" test is sound for ownership (nobody else can retain), but on aarch64 it does not order the owner's earlier writes: the pool step makes those loads acquire loads. Left for the pool: the scope's task count and the claim of a task, which need the lock and compare-and-swap of plan item 5, and the per-thread depth and panic slot.

### What step 3b did (2026-12-11)

The call depth was already per thread: it is a register (`r15` on x86_64). The thread's own words are now found through its arena (`arena(index)`, which is the thread's block when the program is built for threads, else the runtime's own words): the deferred drops (24 to 27) and the call stack (50), which the generated code reads too (`record_call` uses `Body::arena_base`, the same lowering as `rt_mem_arena`). The one-byte texts (word 28) are shared, so `thread_start` makes them before anything else can race to. Words 29 and 30 (the fault report) are touched only by a fault handler, which the pool step runs on the faulting thread with its own signal stack; they and the limits stay as they are. A threaded build reports the same frames for a panic three calls deep as a plain one (`atomic_tests.rs`).

Two notes for the pool step (review of PR 1339): `record_call` stores through word 50 of the thread's arena without a zero check, so every worker must run `frames_init` on its own arena before it calls anything counted (only the first thread's arena has it today); and the plan's "per-thread words 24 to 27 and 50" and "per-thread depth and panic slot" above are done by this step for the first thread and wait only for the worker block.


### What step 4 did (2026-12-12)

One new IR instruction, `StartThread`, and one new system call, `rt_sys_futex(address, operation, value)` (Linux only; the other targets have no row until #971). The plan named `rt_sys_clone` as a system-call intrinsic, but a child that starts on a fresh stack cannot return through a generic call row: after `clone` it must load its argument from its stack, call its entry, and end itself with `exit` (this thread only; the program ends with `exit_group`). That is more than the one call ADR 0013 allows an intrinsic, so the three steps are one instruction, emitted by the x86_64 and aarch64 backends (`rt_mem_start_thread` lowers to it). It writes the block's own address into the block's first word, as `SetThreadPointer` does, then calls `std.rt`'s `worker_entry` with the argument at the top of the stack. The clone number and flag word are in the two emitters (Linux only; no other backend may emit this instruction, and wasm lowers the intrinsic to -1).

A build for threads (tests only) starts one thread before `main` (`thread_selftest`): the thread allocates and frees in its own arena, adds 42 to a cell and wakes the parent, which waits on the futex. No program starts threads yet. The aarch64 form is run only by CI's arm64 job.

Notes for the pool step: `worker_entry` does not run `frames_init`, so a worker that calls anything counted needs it first (3b note above); the stack must be sized like `_start`'s and have a guard page, because the thread is allowed `MAX_CALL_DEPTH` nested calls; stacks and blocks of ended threads are never freed yet; futex is tested through the one wait and wake pair only.

### What step 5a did (2026-12-15)

Step 5 is built in three parts: 5a the pool (here), 5b tasks use it (`spawn` submits, `join` claims by compare-and-swap or waits, panics cross threads), 5c the `native_parallel` differential suite.

The pool is one page of words that every thread block names in its word 2 (`thread_start` makes it, `new_thread_block` copies the address): a futex mutex (0 free, 1 held, 2 held with waiters), a queue of items `[count][next][runner][argument]`, the count of workers started and the most allowed (0 now: no program starts a worker yet), the size of a worker's stack (`stack_new` records the main stack's size, so a worker's is the same with the same guard), the texts and depth a worker's call stack records start with (`frames_init` records them; every worker runs `frames_setup`, which is `frames_init`'s body, on its own arena), the count of sleeping workers, and their futex word (a count of submissions, so a worker that reads it under the lock and sleeps cannot miss one). `pool_submit` queues an item and wakes a sleeper, or starts a worker while fewer than the most exist; an item is freed by the worker, which is a remote free into the submitter's arena. A worker runs `runner(argument)` through the new `rt_mem_call` intrinsic (`Inst::CallIndirect`, the call a task's runner already uses) and loops; it never ends (the process's exit ends it). `rt_mem_thread_block` gives the thread block.

A build for threads (tests only) runs `pool_selftest` after the stack is made: 200 items, 3 workers, each job allocates and frees in its own arena and adds one to a cell the main thread waits on.

Notes for 5b: the most workers is still 0 (read the processor count with `sched_getaffinity`, keep one for the main thread); a futex word is 32 bits (its low half on both targets); `pool_submit` does one `futex` wake per submission when a worker sleeps; workers do not yet exit when idle.

### What step 5b did (2026-12-23)

Tasks use the pool in a build for threads; a program not built for them keeps the one-at-a-time code it had (the new code is behind `Lowering.threads`, and the golden bytes change only through `std.rt`).

- A task's state is 0 queued, 2 claimed, 1 finished. Its **runner** claims it by compare-and-swap (0 to 2); the thread that loses lets go of the reference it was called with and returns. The winner runs the code, keeps the result, and calls `task_finish`: state 2 to 1 by an atomic add (the release that publishes the result), a futex wake, and one off the scope's new `pending` word (scope object `[count][closed][head][tail][pending]`, 40 bytes) with a wake.
- `spawn` still puts the task on the scope's queue (now under the pool's lock; the scope's count is changed atomically), counts it in `pending`, and, when the pool's most workers is above 0, calls `task_dispatch`: a second reference for the pool and `pool_submit(runner, task)`. So a task is run by the worker that takes it or by the thread that pops it off the queue first, never twice, and each caller of a runner owns one reference.
- `join` and the end of a block run the queue as before; when it is empty they sleep on the joined task's state (or on the scope's `pending`) until it has finished. They read the word before they look at the queue, so a change in between makes the sleep return at once. A join runs only the joined task, if nobody has claimed it (ADR 0046); the end of a block empties the queue first (finished tasks' entries too, which hold references), then sleeps until `pending` is 0.
- Most workers stays 0 in every real program, so no task runs on a thread yet. Tests that build for threads get 3 from `pool_selftest`; `tasks_run_on_the_pool_and_give_the_same_output_as_in_order` runs 43 tasks that build texts, joins them out of order, leaves two unjoined, and compares with the plain build 20 times.

Left for 5c, all of which must be done before the most workers can be above 0 in a real program: a task that joins on a worker sleeps on its worker instead of giving it back (ADR 0046 says a waiting task parks), the pure-or-`Sched` gate (`task_dispatch` submits every task), a panic in a task never counts the task off `pending`, and a test of a chain of 200 joins. Also: a panic in a worker reports from the worker's own call stack and ends the process (the interpreter returns the first panic in spawn order at `join`), the `native_parallel` differential suite against the interpreter, reading the processor count, and keeping a run under `--max-steps`, `--max-memory` or `--timeout` at 0 workers (ADR 0046); today nothing sets the most above 0 outside tests.

### What step 5c did first (2026-12-25)

Two of the 5b gaps are closed, and one claim of ADR 0046 is checked rather than built:

- **Only a pure task goes to the pool.** `spawn` calls `task_dispatch` only when its closure is not a `cap fn` (the interpreter's `pure`) and the run is under no limit (`Limits::is_empty`). A task that holds a capability, and every task of a run under `--max-steps`, `--max-memory`, `--timeout` or `--max-output`, stays on the scope's queue and runs at `join` or at the end of the block, in spawn order. A test spawns 30 tasks that print, 10 times on a threaded build, and gets the plain build's order (it fails when the gate is removed). A test lowers the same program under each of the four limits and finds no `task_dispatch` in the module (and one without a limit). An unknown closure type counts as one that holds a capability, as in the interpreter; `--max-output` is included because the run's output is one stream.
- **A chain of 200 joins ends.** ADR 0046 asks that a waiting task gives its worker back. The build does not do that, and does not need to for the join not to deadlock: a join runs the joined task itself when no one has claimed it, and waits only for a task that another thread is running, which is making progress, and joins form no cycle. So a worker that waits holds its worker (a throughput cost, not a deadlock). A test runs `chain(200)`, each task opening a scope and joining the next, on a pool of 3 workers, 10 times. Parking stays a later optimisation.
- **A panic in a worker** (second part of 5c). A worker cannot unwind, and the interpreter returns a task's panic at its `join`, or at the end of its block, first in spawn order. So while a worker runs a task its writes are captured: `write_all` and `write_text` append to the worker's buffer (thread-block word 4; word 3 is the task it runs, word 5 says it is a worker). `panic_end` reaches `worker_panicked` through the address `_start` stores in pool word 13 (a program not built for threads never holds the code, which waits on a futex, so the set of system calls of an executable is unchanged). It marks the task, and the tasks that wait for it on the same stack (a join that ran its task itself), as panicked (state 3) with that buffer, keeps the first in spawn order on the scope (`first panic`, by the task's `seq`, compare-and-swap), counts them off `pending` and `running`, and parks the worker. `join` calls `task_check` and the end of a block `scope_check`: the thread that waits writes the captured report, then its own frames and the end of the report, and exits with 101, so the output is what a panic that ran in order gives (a test compares them, with output between the spawn and the join, and with four panicking tasks nobody joins). Before the end of a block starts the next queued task itself it waits until no task of the scope runs on a worker (`running`, counted before the claim), so a panic of an earlier task on a worker comes first, not the one the block's own thread runs next.
- **Left**: a task that panics on a worker reports the frames of its own stack (the task's, as far as `most` lists) and then the waiting thread's, so a report that already fills `most` frames would list a few more than in order; a panic that is not one of `panic_end`'s (a stack overflow, an out-of-memory exit) still ends the process at once from the worker; a report longer than the 8 KiB capture buffer is cut; an earlier task that has not yet panicked when a later one is joined is not waited for (the interpreter's parallel scheduler has the same race); the end of a block does run the queued tasks spawned before a panicking one first, but a task takes its sequence number before it takes the pool lock, so two tasks spawning into one scope at once can queue out of order and a later panic could then come first. A join raises the first panic of its scope in spawn order if it is the joined task or earlier, and starts nothing after a panic.

### What step 5d did (2026-12-28)

The `native_parallel` suite is `parallel_tests.rs` in `oska-native` (a test build runs its tasks on three workers; only the library's tests can start one, so the suite lives there and compares each program's threaded runs with the plain build, which `native_tasks.rs` already holds to the interpreter). Workers are on only by request: `oskac run --workers=<n>` with `n` above 1 builds the program for threads (`oska_native::build_parallel`) and `_start` lets the pool start up to `n` workers (`pool_set_workers`), as the interpreter's flag counts them. Only Linux (x86-64 and, from step 5f, aarch64) and a run with no limit (`--timeout` too) are built this way; `oskac build`, `oskac test`, `OSKA_WORKERS` and the core count do not start workers natively, and the cache key holds the count when it takes effect. Left: the aarch64 atomics startup flag before any aarch64 target is built for threads, waiting that parks (ADR 0046; a joining task holds its worker, which costs throughput, not correctness), a stress test under many seeds (the spec asks for seeds; the schedule here comes from the machine, so seeds would need a seeded scheduler in the native pool), `sched_getaffinity` for a default count, and macOS and Windows (#971). Changing the default is Adam's decision.

### The nightly stress test (2026-12-30)

`parallel_stress` in `parallel_tests.rs` (ignored in a plain `cargo test`) builds each task program of that file and of `atomic_tests.rs` once plain and once for threads, runs the threaded executable `OSKA_STRESS_RUNS` times (5 by default, so `cargo test` and `scripts/check.sh` run it; the nightly job sets 500, on x86-64 and aarch64 Linux) and requires the plain run's exit code, output and report each time. The `native-stress` job of `ci.yml` runs it on dispatch and on the daily schedule. It runs the test build's pool of three workers, as the rest of the suite does; the `--workers` build of a real program has its own test (thread count) and is not stressed yet. No seed is used: the interleaving comes from the machine. The programs include one where forty tasks share one list and one text, to stress the reference counts.

### Step 5f (2026-12-30)

`oskac run --workers=<n>` builds for threads on Linux aarch64 too. The atomics there are the ARMv8.0 loops (`emit` passes `lse` false), correct on every core; the threaded test builds, the pool and the stress job already run on `ubuntu-24.04-arm`. The startup choice of the ARMv8.1 single instructions is a speed change only and is not built.

### Step 5g: a waiting worker gives its place away (2026-12-31)

ADR 0046 says waiting parks. A worker that waits for a task now counts itself in pool word 14 (`pool_lend_worker`, called by `task_sleep` on a worker thread) and the pool may start that many more workers than it was asked for, up to 255 more (`pool_room`). If items are queued and no worker is asleep, the waiter starts one at once; a worker that wakes takes its place back (`pool_take_back_worker`). So a worker that waits no longer takes a place from the queue, and a long chain of joins on a few workers keeps the others running. The cost is threads: a worker that waits keeps its stack, and the extra workers stay until the process ends. A join that finds its task unclaimed still runs it itself and waits for nothing. No test counts the extra threads, because whether a join waits depends on timing; the chain of 200 and the stress programs run through the new path.

