# Tasks run in parallel, and a task that holds a capability runs in parallel only in a scope that holds Sched

- **Status:** Accepted (2026-11-29), for the parallel tasks spec (#963). Amends the Concurrency sections of `docs/design.md`, and builds on [ADR 0019](0019-concurrency-is-model-checked-in-tla-before-it-is-built.md).

Spawned tasks have run one at a time, in spawn order, so that the design could settle before any thread existed. The TLA+ models of ADR 0019 now pass, so this record decides what parallel execution means for the language. It does not cover channels and `select`, which are a later spec.

## Decision

- **A task that captures no capability may run in parallel, in any scope.** Such a task can only compute, so running it beside others gives the result that spawn order gives. `par_map` and `join` are library functions on scopes that need no capability and are as deterministic as their sequential versions.
- **A task that captures a capability runs in parallel only in a scope that holds `Sched`.** Such a task can have effects (output, files, network), and parallel effects can interleave. `Sched` is the capability that names that nondeterminism in a signature and in `oskac audit`. Without `Sched` in the scope, a capability-holding task runs in spawn order, as it does today, so no existing program gains nondeterminism. The checker decides this for each spawned closure and records it in the checked program; the runtimes never recompute it.
- **Waiting parks.** A task that waits (at `join` of a task that has not finished, or at the end of a `scope` while one of its tasks still runs) gives its worker back. A worker never runs another task on a waiting task's stack. A join may run the joined task itself when it has not started, after an atomic claim, and runs no other task. The scheduler is fair: every ready task starts eventually (`formal/tla/parallel-tasks.md`).
- **The pool is fixed.** The worker count defaults to the number of cores and can be capped by a flag or an environment variable. The step limit (ADR 0021), the memory limit and the worker count hold for the whole program. A run under `--max-steps`, `--max-memory` or `--timeout` starts no worker and runs every task in order on one thread, so the program stops at the same step on every run, as ADR 0021 requires; a shared budget across workers would stop it at a different step each time.
- **Counts are atomic.** A reference count changes by an atomic update, and a value that is shared is never changed in place (ADR 0001). The `SharedCounts` model settles the rule; the unsafe code that implements it stays in `oska-sys` (ADR 0013).
- **A join cannot deadlock.** A handle exists only after its task is spawned, so a cycle of joins cannot be written, and a task that waits on a task that panicked gets that task's panic. A long chain of joins ends with a fixed pool because a waiting task gives its worker back or runs what it waits for. A test checks a chain of 200.
- **Tests are reproducible.** A test's `t.sched` is a capability value like `t.clock`. It chooses the order of tasks from a seed, which defaults to a fixed value and can be set with a flag on `oskac test`. A failing test prints its seed, and the JSON report carries it. A test that never uses `Sched` behaves as before.
- **Parity.** A pure parallel program gives the same output, exit code and panics on the interpreter and on every native backend (ADR 0014). `Sched` programs are nondeterministic by design, and the differential suite runs them only under a seed.

## Why

Parallelism is where memory safety, determinism and the capability model meet. Tying capability-holding tasks to `Sched` keeps the rule that nondeterminism is visible in a signature, as it is for time (`Clock`) and randomness (`Random`), and it keeps every existing program exactly as it was. Pure tasks cost nothing in review, so they need no ceremony, and an agent that maps over a list gets the cores with no extra syntax. A seeded scheduler lets a test fail the same way twice, which an agent needs to fix a race.

## Considered options

- **All tasks in parallel, with no `Sched`.** Rejected: two tasks writing to one `Stdout` would change the output order from run to run, with nothing in the signature to say so, and every existing program would change behaviour.
- **Only pure tasks ever run in parallel.** Rejected: a server could not overlap the waiting on its connections, which is the main use of parallelism for the web services spec (#826).
- **A new keyword or `par` block for parallelism.** Rejected: the capability model already has the right tool, and syntax would split `scope` in two.
- **Join blocks the worker thread.** Rejected: with a fixed pool, two workers that each join a task still in the queue deadlock (`formal/tla/parallel-tasks.md`).
- **A pool that grows without bound.** Rejected: it defeats the memory and worker limits.
- **A real-time random scheduler in tests.** Rejected: a failure would not reproduce.

## Consequences

- `docs/design.md` replaces "Concurrency in v0" with the rules above, and the Concurrency section says which tasks run in parallel.
- The authority report gets an audit site for a scope that runs a capability-holding task in order because it lacks `Sched` (`scope_in_order`, a note, not an error) and one for each `scope(sched)` (`scope_sched`), so a reviewer sees where `Sched` is held and where tasks run in order.
- The TLA+ models gain the `Sched` gate, and a broken variant that ignores it (ticket #965). No implementation ticket of the spec opens before TLC passes.
- Channels and `select` stay out until their own spec; they will need `Sched` and build on the `Channels` models.
- `scope` stays a keyword, and only a bare `scope` opens a task scope. After a `.` and in a method declaration of an `impl` or `trait` it is a name, so `st.scope(prefix)` (ADR 0081) parses and changes nothing about how a task scope parses, runs or is confined (#1355).
