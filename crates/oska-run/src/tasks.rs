// SPDX-License-Identifier: Apache-2.0
//! Scopes and tasks.
//!
//! `scope |s| { ... }` is a block whose handle `s` spawns tasks
//! (`docs/design.md`, "Concurrency"; ADR 0046).
//!
//! - A task whose closure is **pure**, not a `cap fn`, may run on a worker
//!   thread beside the task that spawned it. Its result is the one that
//!   spawn order gives, because it can only compute.
//! - Any other task runs on the thread that holds the host, one at a
//!   time, in spawn order: `join` runs the queued ones, oldest first, up
//!   to and including the one joined, and the end of the block runs the
//!   rest. (Running a task that holds a capability in parallel, in a
//!   scope that holds `Sched`, is not built yet: it needs a host that
//!   several threads can share.)
//! - Waiting never takes a worker for nothing. A task that joins a task
//!   that has not started runs it itself, after an atomic claim under the
//!   table's lock; one that has started on another thread is waited for
//!   on a condition variable, and that thread is making progress. So a
//!   fixed number of workers cannot deadlock on joins, as the TLA+ model
//!   `ScopedTasks` checks for parked tasks (`formal/tla/parallel-tasks.md`).
//! - A scope does not exit until all of its tasks have finished. Then
//!   the scope is **closed**. The checker already keeps a handle from
//!   outliving its block (`E0292`), so spawning on a closed scope cannot
//!   happen in a checked program; the runtime panics (`P0005`) anyway, so
//!   work can never run outside a scope even if that check has a hole.
//! - A panic in a task reaches `join` or the end of the block, which
//!   return it, and ends the program as it did when tasks ran in order.
//!   When several tasks panic, the first in spawn order is the one
//!   returned.
//!
//! The scopes and tasks of a run live in one table behind a lock, shared
//! by the thread that runs `main` and by the workers, so a handle means
//! the same task on every thread. Workers are started on the first pure
//! `spawn`, up to [`workers`] of them, and stopped when the run ends. A
//! run under a limit (`--max-steps`, `--max-memory`, `--timeout`) starts
//! none, so a limit cannot be got around by a thread.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;

use oska_check::program::Program;
use oska_syntax::Span;

use crate::interp::{FrameName, Interpreter};
use crate::intrinsics::Intrinsic::HigherOrder;
use crate::intrinsics::{Args, Table};
use crate::panics::{codes, Panic};
use crate::prng::SplitMix64;
use crate::value::Value;

/// Every task intrinsic, by qualified name.
pub const INTRINSICS: Table = &[
    ("Scope.spawn", HigherOrder(scope_spawn)),
    ("Task.join", HigherOrder(task_join)),
];

thread_local! {
    /// Whether a scope has held a seeded `Sched` on this thread since
    /// [`take_seeded`] was last called.
    static SEEDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a scope that holds a seeded `Sched` was opened on this thread
/// since the last call, which a test report uses to name its seed.
pub(crate) fn take_seeded() -> bool {
    SEEDED.with(|seeded| seeded.replace(false))
}

/// The count `--workers` gave, or 0 when it was not given.
static WORKERS_FLAG: AtomicUsize = AtomicUsize::new(0);

/// Cap the worker threads of every run in this process at `count`, which
/// beats `OSKA_WORKERS`: what `--workers=<n>` does. `count` is positive.
pub fn set_workers(count: usize) {
    WORKERS_FLAG.store(count, Ordering::Relaxed);
}

/// The count `--workers=<n>` gave, or 0 when it was not given (neither
/// `OSKA_WORKERS` nor the number of cores): a native run starts worker
/// threads only on this explicit request.
pub fn workers_flag() -> usize {
    WORKERS_FLAG.load(Ordering::Relaxed)
}

/// The most worker threads a run starts: the count `--workers` gave, else
/// `OSKA_WORKERS` when it is a positive number, else the number of cores.
/// At 1 nothing runs in parallel.
pub fn workers() -> usize {
    let flag = WORKERS_FLAG.load(Ordering::Relaxed);
    if flag > 0 {
        return flag;
    }
    std::env::var("OSKA_WORKERS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// The scopes and tasks of one run, indexed by the numbers
/// [`Value::Scope`] and [`Value::Task`] carry. Each interpreter of the
/// run, the main one and each worker's, holds a handle to the same table.
pub struct Tasks {
    shared: Arc<Shared>,
    /// This is a worker's handle: it runs only pure tasks.
    worker: bool,
    /// This is the run's own handle: dropping it stops the workers.
    owner: bool,
}

impl std::fmt::Debug for Tasks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tasks")
            .field("worker", &self.worker)
            .finish()
    }
}

impl Default for Tasks {
    /// A table that runs every task in spawn order.
    fn default() -> Self {
        Tasks {
            shared: Arc::new(Shared::new(1)),
            worker: false,
            owner: true,
        }
    }
}

struct Shared {
    state: Mutex<State>,
    /// Signalled when a task is queued or finishes, and when the run ends.
    changed: Condvar,
    /// The most workers to start; 1 means none.
    max_workers: usize,
    /// A copy of the program for the workers, made when the first one
    /// starts.
    program: OnceLock<Arc<Program>>,
    /// The run is over: workers stop, and a task they run gives up.
    cancel: Arc<AtomicBool>,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl Shared {
    fn new(max_workers: usize) -> Self {
        Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            max_workers,
            program: OnceLock::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            handles: Mutex::new(Vec::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct State {
    scopes: Vec<ScopeState>,
    tasks: Vec<TaskState>,
    /// The pure tasks that have not started, oldest first: what a free
    /// worker takes. Oldest first is fair: every ready task starts.
    ready: VecDeque<usize>,
    /// How many worker threads have been started.
    workers: usize,
}

struct ScopeState {
    /// Whether its block is still running.
    open: bool,
    /// Every task spawned on it, in spawn order.
    members: Vec<usize>,
    /// The tasks that run in spawn order on the main thread and have not
    /// started, oldest first.
    pending: VecDeque<usize>,
    /// The seeded generator of a scope that holds a test's `Sched`: it
    /// puts each new task at a place in `members` it chooses, so the
    /// scope's order is the seed's.
    order: Option<SplitMix64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Queued,
    Running,
    Done,
}

enum Outcome {
    Value(Value),
    Panic(Panic),
    /// A Rust panic in the runtime itself, on a worker.
    Crash(String),
}

struct TaskState {
    scope: usize,
    /// The closure to run; `Unit` once it has started.
    code: Value,
    /// The `spawn` call, where a named function run as the task is
    /// called.
    span: Span,
    /// The frame that spawned it, which its call is made from.
    spawned_in: Arc<str>,
    /// Whether it may run on a worker.
    pure: bool,
    status: Status,
    /// A worker needs this task, which only the main thread may run.
    wanted: bool,
    outcome: Option<Outcome>,
}

/// A task taken to run: it is [`Status::Running`] in the table, and the
/// thread that holds this runs it.
pub(crate) struct Claim {
    task: usize,
    code: Value,
    span: Span,
    spawned_in: Arc<str>,
}

/// What a thread that needs a task finished does next.
enum Next {
    Done,
    Run(Claim),
    Wait,
    /// A task of the scope panicked before the one that would run next, so
    /// nothing after it runs.
    Failed(Panic),
}

impl State {
    fn claim(&mut self, task: usize) -> Claim {
        let t = &mut self.tasks[task];
        t.status = Status::Running;
        Claim {
            task,
            code: std::mem::replace(&mut t.code, Value::Unit),
            span: t.span,
            spawned_in: Arc::clone(&t.spawned_in),
        }
    }

    /// Take `task`, a pure one that has not started, off the ready queue.
    fn claim_ready(&mut self, task: usize) -> Claim {
        self.ready.retain(|&t| t != task);
        self.claim(task)
    }

    /// The scope whose oldest queued task a worker is waiting for.
    fn wanted_scope(&self) -> Option<usize> {
        self.scopes
            .iter()
            .position(|s| s.pending.iter().any(|&t| self.tasks[t].wanted))
    }

    /// What the thread that needs the tasks of `scope` up to `upto` (all
    /// of them, for the end of its block) finished does next.
    ///
    /// Tasks that hold a capability run in spawn order, and a panic stops
    /// the ones after it, as when every task ran in order. So such a task
    /// starts only when every task spawned before it has finished without
    /// a panic, and a join or the end of a block runs the tasks before
    /// the one it needs, oldest first, as it always has. A pure task that
    /// has not started is run by the caller, which saves it waiting for a
    /// worker. A worker never runs a task that holds a capability: it asks
    /// the main thread for it, which runs it while it waits.
    fn scan(&mut self, scope: usize, upto: Option<usize>, worker: bool, here: &[usize]) -> Next {
        if worker {
            return self.scan_worker(scope, upto);
        }
        for i in 0..self.scopes[scope].members.len() {
            let task = self.scopes[scope].members[i];
            // A task this thread is running, or that is below it on its
            // stack, is not waited for by what it runs.
            if here.contains(&task) {
                continue;
            }
            let status = self.tasks[task].status;
            match (status, &self.tasks[task].outcome) {
                (Status::Done, Some(Outcome::Panic(panic))) => return Next::Failed(panic.clone()),
                (Status::Done, _) => {}
                (Status::Running, _) => return self.wait_or_run_wanted(worker, here),
                (Status::Queued, _) if self.tasks[task].pure => {
                    return Next::Run(self.claim_ready(task));
                }
                (Status::Queued, _) if worker => {
                    self.tasks[task].wanted = true;
                    return Next::Wait;
                }
                (Status::Queued, _) => {
                    self.scopes[scope].pending.retain(|&t| t != task);
                    return Next::Run(self.claim(task));
                }
            }
            if upto == Some(task) {
                break;
            }
        }
        Next::Done
    }

    /// What a worker does next: it needs only `upto`, or, at the end of a
    /// block, the pure tasks of the scope. It never runs a task that holds
    /// a capability: it asks the main thread for it.
    fn scan_worker(&mut self, scope: usize, upto: Option<usize>) -> Next {
        let members: Vec<usize> = match upto {
            Some(task) => vec![task],
            None => self.scopes[scope].members.clone(),
        };
        for task in members {
            match (self.tasks[task].status, self.tasks[task].pure) {
                (Status::Done, _) => {}
                (Status::Running, _) => return Next::Wait,
                (Status::Queued, true) => return Next::Run(self.claim_ready(task)),
                (Status::Queued, false) => {
                    self.tasks[task].wanted = true;
                    return Next::Wait;
                }
            }
        }
        Next::Done
    }

    /// Wait, unless a worker is waiting for a task that only this thread
    /// may run: then run it, with the ones before it.
    fn wait_or_run_wanted(&mut self, worker: bool, here: &[usize]) -> Next {
        match (worker, self.wanted_scope()) {
            (false, Some(scope)) => match self.scan_wanted(scope, here) {
                Some(next) => next,
                None => Next::Wait,
            },
            _ => Next::Wait,
        }
    }

    /// The oldest task of `scope` that has not started and runs in order,
    /// when nothing before it is unfinished.
    fn scan_wanted(&mut self, scope: usize, here: &[usize]) -> Option<Next> {
        for i in 0..self.scopes[scope].members.len() {
            let task = self.scopes[scope].members[i];
            if here.contains(&task) {
                continue;
            }
            match (self.tasks[task].status, &self.tasks[task].outcome) {
                (Status::Done, Some(Outcome::Panic(panic))) => {
                    return Some(Next::Failed(panic.clone()));
                }
                (Status::Done, _) => {}
                (Status::Running, _) => return None,
                (Status::Queued, _) if self.tasks[task].pure => {
                    return Some(Next::Run(self.claim_ready(task)));
                }
                (Status::Queued, _) => {
                    self.scopes[scope].pending.retain(|&t| t != task);
                    return Some(Next::Run(self.claim(task)));
                }
            }
        }
        None
    }
}

impl Tasks {
    /// A table that runs pure tasks on up to `workers` threads.
    pub fn parallel(workers: usize) -> Self {
        Tasks {
            shared: Arc::new(Shared::new(workers)),
            worker: false,
            owner: true,
        }
    }

    /// A worker's handle to `shared`.
    fn for_worker(shared: Arc<Shared>) -> Self {
        Tasks {
            shared,
            worker: true,
            owner: false,
        }
    }

    pub(crate) fn is_worker(&self) -> bool {
        self.worker
    }

    /// The flag that tells a worker's interpreter the run is over.
    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shared.cancel)
    }

    /// Open a scope, for a `scope` block that is starting. If it holds a
    /// `Sched` with `seed`: the
    /// order of its tasks is then chosen from the seed, not spawn order, and
    /// the same seed gives the same order (ADR 0046).
    pub fn open_seeded(&mut self, seed: Option<u64>) -> usize {
        if seed.is_some() {
            SEEDED.with(|seeded| seeded.set(true));
        }
        let mut state = self.shared.lock();
        state.scopes.push(ScopeState {
            open: true,
            members: Vec::new(),
            pending: VecDeque::new(),
            order: seed.map(SplitMix64::new),
        });
        state.scopes.len() - 1
    }

    /// Close `scope`: its block has ended, so its handle is invalid. The
    /// tasks of it that never started will not start.
    pub fn close(&mut self, scope: usize) {
        let mut state = self.shared.lock();
        state.scopes[scope].open = false;
        let State { scopes, ready, .. } = &mut *state;
        let members = &scopes[scope].members;
        ready.retain(|t| !members.contains(t));
        scopes[scope].pending.clear();
    }

    /// Queue `code`, spawned by the call at `span`, on `scope`, or `None`
    /// when the scope is closed. A `pure` task may run on a worker, and
    /// `program` is what the worker runs it in.
    pub(crate) fn spawn(
        &mut self,
        scope: usize,
        code: Value,
        span: Span,
        spawned_in: Arc<str>,
        pure: bool,
        program: &Program,
    ) -> Option<usize> {
        let mut state = self.shared.lock();
        if !state.scopes[scope].open {
            return None;
        }
        let parallel = pure && self.shared.max_workers > 1;
        let task = state.tasks.len();
        state.tasks.push(TaskState {
            scope,
            code,
            span,
            spawned_in,
            pure: parallel,
            status: Status::Queued,
            wanted: false,
            outcome: None,
        });
        let scope_state = &mut state.scopes[scope];
        match &mut scope_state.order {
            Some(order) => {
                let at = (order.next() % (scope_state.members.len() as u64 + 1)) as usize;
                scope_state.members.insert(at, task);
            }
            None => scope_state.members.push(task),
        }
        if parallel {
            state.ready.push_back(task);
            self.start_worker(&mut state, program);
            self.shared.changed.notify_all();
        } else {
            state.scopes[scope].pending.push_back(task);
        }
        Some(task)
    }

    /// Start one more worker, if the run may have another.
    fn start_worker(&self, state: &mut State, program: &Program) {
        if state.workers >= self.shared.max_workers {
            return;
        }
        let program = Arc::clone(
            self.shared
                .program
                .get_or_init(|| Arc::new(program.clone())),
        );
        let shared = Arc::clone(&self.shared);
        let spawned = std::thread::Builder::new()
            .name("oska-worker".to_string())
            .stack_size(crate::STACK_SIZE)
            .spawn(move || worker_main(shared, program));
        if let Ok(handle) = spawned {
            state.workers += 1;
            self.shared
                .handles
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(handle);
        }
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        if !self.owner {
            return;
        }
        // Set under the table's lock: a worker checks the flag and then
        // waits without releasing it, so it either sees the flag or is
        // already waiting when the wake-up comes. Without the lock the
        // wake-up could fall between the two, and joining the worker
        // below would wait for ever.
        {
            let _state = self.shared.lock();
            self.shared.cancel.store(true, Ordering::Release);
        }
        self.shared.changed.notify_all();
        let handles = std::mem::take(
            &mut *self
                .shared
                .handles
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for handle in handles {
            let _ = handle.join();
        }
    }
}

/// A worker thread: take ready tasks, run them, until the run ends.
fn worker_main(shared: Arc<Shared>, program: Arc<Program>) {
    crate::interp::mark_stack_top(crate::STACK_SIZE);
    // A pure task performs no effect, so nothing asks this host for one.
    let mut host = crate::host::FakeHost::new();
    let mut interpreter = Interpreter::new(&program, &mut host);
    interpreter.become_worker(Tasks::for_worker(Arc::clone(&shared)));
    loop {
        let claim = {
            let mut state = shared.lock();
            loop {
                if shared.cancel.load(Ordering::Acquire) {
                    return;
                }
                if let Some(task) = state.ready.pop_front() {
                    break state.claim(task);
                }
                state = shared.wait(state);
            }
        };
        let task = claim.task;
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            interpreter.run_claim(claim)
        }));
        if let Err(crash) = ran {
            let text = crash
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| crash.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            let mut state = shared.lock();
            state.tasks[task].status = Status::Done;
            state.tasks[task].outcome = Some(Outcome::Crash(text));
            drop(state);
            shared.changed.notify_all();
        }
    }
}

impl Interpreter<'_, '_> {
    /// Run the tasks of `scope` that are still queued, and wait for those
    /// on other threads, before its block exits. A panic of a task is
    /// returned, the first in spawn order.
    #[expect(
        clippy::panic,
        reason = "a Rust panic on a worker is a bug in the runtime, raised again on the thread that waits"
    )]
    pub(crate) fn finish_scope(&mut self, scope: usize) -> Result<(), Panic> {
        loop {
            let shared = Arc::clone(&self.tasks.shared);
            let mut state = shared.lock();
            let next = state.scan(scope, None, self.tasks.is_worker(), &self.running);
            match next {
                Next::Run(claim) => {
                    drop(state);
                    self.run_claim(claim)?;
                }
                Next::Wait => {
                    drop(shared.wait(state));
                }
                Next::Failed(panic) => return Err(panic),
                Next::Done => break,
            }
        }
        let state = self.tasks.shared.lock();
        for &task in &state.scopes[scope].members {
            match &state.tasks[task].outcome {
                Some(Outcome::Panic(panic)) => return Err(panic.clone()),
                Some(Outcome::Crash(text)) => panic!("a task crashed: {text}"),
                _ => {}
            }
        }
        Ok(())
    }

    /// Run `claim`'s task to completion and keep its result. A panic is
    /// kept too, and returned.
    pub(crate) fn run_claim(&mut self, claim: Claim) -> Result<(), Panic> {
        let Claim {
            task,
            code,
            span,
            spawned_in,
        } = claim;
        self.call_from(FrameName::Made(Arc::clone(&spawned_in)));
        self.running.push(task);
        let result = self.call_value(&code, Vec::new(), span);
        self.running.pop();
        // A task of a prelude function makes no call to take it.
        self.clear_caller();
        let (outcome, returned) = match result {
            Ok(value) => (Outcome::Value(value), Ok(())),
            Err(panic) => (Outcome::Panic(panic.clone()), Err(panic)),
        };
        let mut state = self.tasks.shared.lock();
        state.tasks[task].status = Status::Done;
        state.tasks[task].outcome = Some(outcome);
        drop(state);
        self.tasks.shared.changed.notify_all();
        returned
    }

    /// The result of `task`, running the tasks queued before it first.
    #[expect(
        clippy::panic,
        clippy::unreachable,
        reason = "a Rust panic on a worker is a bug in the runtime, raised again on the thread that waits; a task that is done has an outcome"
    )]
    fn join(&mut self, task: usize) -> Result<Value, Panic> {
        loop {
            let shared = Arc::clone(&self.tasks.shared);
            let mut state = shared.lock();
            let scope = state.tasks[task].scope;
            let next = state.scan(scope, Some(task), self.tasks.is_worker(), &self.running);
            match next {
                Next::Run(claim) => {
                    drop(state);
                    self.run_claim(claim)?;
                }
                Next::Wait => {
                    drop(shared.wait(state));
                }
                Next::Failed(panic) => return Err(panic),
                Next::Done => {
                    return match &state.tasks[task].outcome {
                        Some(Outcome::Value(value)) => Ok(value.clone()),
                        Some(Outcome::Panic(panic)) => Err(panic.clone()),
                        Some(Outcome::Crash(text)) => panic!("a task crashed: {text}"),
                        None => unreachable!("a finished task has an outcome"),
                    };
                }
            }
        }
    }
}

/// `Scope.spawn(self, task)`: queue `task`. Panics with `P0005` when the
/// scope's block has ended.
fn scope_spawn(
    interp: &mut Interpreter<'_, '_>,
    args: &mut Args,
    span: Span,
) -> Result<Value, Panic> {
    #[expect(
        clippy::unreachable,
        reason = "the checker guarantees that a spawn's first argument is the scope handle"
    )]
    let Value::Scope(scope) = args[0] else {
        unreachable!("the checker guarantees a scope handle, found {:?}", args[0]);
    };
    let spawned_in = Arc::from(interp.current().as_str());
    let pure = match &args[1] {
        Value::Closure(closure) => !closure.code.bearing,
        _ => true,
    };
    match interp.spawn_task(scope, args[1].clone(), span, spawned_in, pure) {
        Some(task) => Ok(Value::Task(task)),
        None => Err(Panic::new(
            codes::SPAWN_ON_FINISHED_SCOPE,
            "`spawn` was called on a scope whose block has already ended",
            span,
        )),
    }
}

/// `Task.join(self)`: the task's result.
fn task_join(interp: &mut Interpreter<'_, '_>, args: &mut Args, _: Span) -> Result<Value, Panic> {
    #[expect(
        clippy::unreachable,
        reason = "the checker guarantees that `join`'s receiver is a task handle"
    )]
    let Value::Task(task) = args[0] else {
        unreachable!("the checker guarantees a task, found {:?}", args[0]);
    };
    interp.join(task)
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    //! The checker (`E0292`) keeps a handle inside its block, so no
    //! source program can spawn on a finished scope. The runtime guard is
    //! tested on a checked program built by hand, in which a handle
    //! escapes anyway.

    use oska_check::program::{
        Callee, Closure, Contracts, Expr, ExprKind, Function, Program, Stmt, Type,
    };

    use super::*;
    use crate::host::FakeHost;

    fn at(start: usize, end: usize, kind: ExprKind) -> Expr {
        Expr {
            kind,
            ty: Type::Unit,
            span: Span { start, end },
        }
    }

    /// `fn main() { let h = scope |s| { s }; h.spawn(|| ()) }`, with the
    /// `spawn` call spanning bytes 40..52.
    fn spawning_on_a_finished_scope() -> Program {
        let escaped = at(
            10,
            30,
            ExprKind::Scope(Box::new(at(
                20,
                30,
                ExprKind::Block {
                    stmts: Vec::new(),
                    value: Some(Box::new(at(22, 23, ExprKind::Local(0)))),
                },
            ))),
        );
        let task = at(
            47,
            51,
            ExprKind::Closure(std::sync::Arc::new(Closure {
                params: Vec::new(),
                captures: Vec::new(),
                captures_self: false,
                height: 1,
                bearing: false,
                body: at(50, 51, ExprKind::Unit),
            })),
        );
        let spawn = at(
            40,
            52,
            ExprKind::Call {
                callee: Callee::intrinsic("Scope.spawn"),
                type_args: vec![Type::Unit],
                args: vec![at(40, 41, ExprKind::Local(0)), task],
            },
        );
        let body = at(
            0,
            60,
            ExprKind::Block {
                stmts: vec![Stmt::Let {
                    binds: true,
                    mutable: false,
                    annotation: None,
                    span: Span::at(0),
                    ty: Type::Named {
                        name: "Scope".to_string(),
                        args: Vec::new(),
                    },
                    value: escaped,
                }],
                value: Some(Box::new(spawn)),
            },
        );
        let mut program = Program::default();
        program.functions.insert(
            "main".to_string(),
            Function {
                name: "main".to_string(),
                span: Span::at(0),
                generics: Vec::new(),
                self_ty: None,
                receiver: false,
                mutating: false,
                params: Vec::new(),
                ret: Type::Unit,
                ret_annotation: None,
                contracts: Contracts::default(),
                body,
            },
        );
        program
    }

    #[test]
    fn spawning_on_a_finished_scope_panics_with_p0005_at_the_call() {
        let program = spawning_on_a_finished_scope();
        let main = &program.functions["main"];
        let mut host = FakeHost::new();
        let panic = Interpreter::new(&program, &mut host)
            .call(main, Vec::new(), main.body.span)
            .expect_err("the scope is finished");
        assert_eq!(panic.code, codes::SPAWN_ON_FINISHED_SCOPE);
        assert_eq!(panic.span, Span { start: 40, end: 52 });
    }

    #[test]
    fn a_scope_accepts_tasks_only_while_it_is_open() {
        let mut tasks = Tasks::default();
        let scope = tasks.open_seeded(None);
        assert_eq!(
            tasks.spawn(
                scope,
                Value::Unit,
                Span { start: 0, end: 0 },
                Arc::from("main"),
                false,
                &Program::default(),
            ),
            Some(0)
        );
        tasks.close(scope);
        assert_eq!(
            tasks.spawn(
                scope,
                Value::Unit,
                Span { start: 0, end: 0 },
                Arc::from("main"),
                false,
                &Program::default(),
            ),
            None
        );
    }
}
