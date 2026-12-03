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
2. Per-thread arenas with a remote-free list, behind the flag, tested on one thread with a simulated remote free.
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
