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
2. **A thread-safe allocator.** The allocator state is one shared structure. Either a lock around it (a futex word) or one arena per thread with a shared free path. A lock is the smallest change and the first version should use it.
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
2. Futex lock for the allocator, behind the flag.
3. Per-thread depth and panic slot, behind the flag.
4. `rt_sys_clone` and `rt_sys_futex` on Linux x86_64, then aarch64.
5. Worker pool and scan in `std.rt` and `tasks.rs`; the differential suite `native_parallel` against the interpreter.
6. Stress test with many seeds in the nightly job.
7. #971: macOS and Windows.

## Questions for Adam

- Is a lock around the allocator acceptable for the first version, or must it be per-thread arenas from the start?
- Is ARMv8.1 atomics (`ldaddal`) acceptable as the aarch64 floor, or must it also run on plain ARMv8.0 with `ldaxr`/`stlxr` loops?
