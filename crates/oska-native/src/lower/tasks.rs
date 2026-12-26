// SPDX-License-Identifier: Apache-2.0
//! Scopes and tasks, in the interpreter's one-at-a-time order
//! (`oska-run`'s `tasks.rs` is the model). A program built for threads
//! also runs tasks on the worker pool (see `std.rt`, "Scopes and tasks":
//! the task's state is claimed by compare-and-swap, and a scope counts
//! its unfinished tasks in `pending`).
//!
//! # Representation
//!
//! A scope is an object `[count][closed][head][tail][pending]` (`layout.rs`): the
//! queue of the tasks spawned and not yet started, oldest first. A task is
//! `[count][scope][runner][code][result][state][next]`: the scope it was
//! spawned on (a reference), the address of its runner, the function value
//! to call (0 once it has run), its result and whether it has run. A queued
//! task holds one reference to itself, for the queue.
//!
//! The **runner** ([`Instance::TaskRunner`]) is generated for each `spawn`
//! call: it calls the function value as the interpreter's `call_value`
//! does, counting its depth and panicking at the `spawn` call's span, keeps
//! the result, lets go of the function value and of the queue's reference.
//! **Running tasks** ([`Instance::RunTasks`]) takes tasks off a scope's
//! queue, oldest first, and calls their runners, until the task it is told
//! of has run (`join`) or the queue is empty (the end of the block).
//!
//! # Where tasks run
//!
//! - `spawn` queues, and panics with `P0005` on a closed scope.
//! - `join` runs the queue up to the joined task, then returns its result.
//! - The end of the block, and every way out of it (`return`, `?`, `break`
//!   and `continue` out of a loop around it: the handle is a [`Held`] value)
//!   runs the rest of the queue, then closes the scope.
//!
//! A task's result, and the scope, are counted values: a task handle may
//! outlive its scope.

use oska_check::program::{Expr, ExprKind, Type};
use oska_syntax::{Diagnostic, Span};

use super::{panics, Body, Held, Instance, Slot};
use crate::ir::{Cond, Inst, Temp};
use crate::layout;
use crate::NOWHERE;

/// The type of a scope handle.
fn scope_type() -> Type {
    Type::Named {
        name: layout::SCOPE.to_string(),
        args: Vec::new(),
    }
}

/// The type of the function value a task of result type `result` runs.
fn code_type(result: &Type) -> Type {
    Type::Fn {
        cap: true,
        params: Vec::new(),
        ret: Box::new(result.clone()),
    }
}

impl Body<'_, '_> {
    /// `scope |s| body`: the value of `body`, which spawns tasks on the
    /// handle `s`, in the slot after the ones in scope.
    pub(super) fn scope_block(&mut self, body: &Expr) -> Result<Temp, Diagnostic> {
        let scope = self.call_runtime("scope_new", Vec::new(), NOWHERE)?;
        let ty = scope_type();
        let height = self.slots.len();
        // The block owns the handle; the slot only borrows it.
        self.slots.push(Slot {
            temp: scope,
            release: false,
            ty: ty.clone(),
        });
        self.held.push(Held {
            temp: scope,
            ty: ty.clone(),
            loops: self.loops.len(),
            scope: true,
        });
        let value = self.expr(body)?;
        self.held.pop();
        self.finish_scope(scope)?;
        self.release(scope, &ty)?;
        self.slots.truncate(height);
        Ok(value)
    }

    /// Run the tasks still queued on `scope`, then close it: its block has
    /// ended.
    pub(super) fn finish_scope(&mut self, scope: Temp) -> Result<(), Diagnostic> {
        let all = self.constant(0);
        self.run_tasks(scope, all)?;
        if self.lowering.threads {
            // A task that panicked on a worker: raise the first, in spawn
            // order.
            self.call_runtime("scope_check", vec![scope], NOWHERE)?;
        }
        let closed = self.constant(1);
        self.store(scope, layout::SCOPE_CLOSED, closed);
        Ok(())
    }

    /// Run the queued tasks of `scope` until the task `until` has run, or
    /// all of them when `until` is 0.
    fn run_tasks(&mut self, scope: Temp, until: Temp) -> Result<(), Diagnostic> {
        let origin = self.origin.unwrap_or(NOWHERE);
        let id = self.lowering.request(Instance::RunTasks, origin);
        self.call_id(id, vec![scope, until], NOWHERE)?;
        Ok(())
    }

    /// `Scope.spawn` and `Task.join`, with `values` evaluated, for `expr`.
    /// `None` for any other intrinsic.
    pub(super) fn task_intrinsic(
        &mut self,
        name: &str,
        values: &[Temp],
        expr: &Expr,
    ) -> Result<Option<Temp>, Diagnostic> {
        match (name, values) {
            ("Scope.spawn", &[scope, code]) => {
                let closed = self.load(scope, layout::SCOPE_CLOSED);
                let finished = self.panic_static(
                    panics::SPAWN_ON_FINISHED_SCOPE,
                    panics::FINISHED_SCOPE,
                    expr.span,
                )?;
                let none = self.constant(0);
                self.push(Inst::Branch {
                    cond: Cond::Ne,
                    lhs: closed,
                    rhs: none,
                    target: finished,
                });
                let Type::Named { args, .. } = self.ty(&expr.ty) else {
                    return Err(self.refuse(expr.span, "a `spawn` that gives no task"));
                };
                let result = args.into_iter().next().unwrap_or(Type::Unit);
                let origin = self.origin.unwrap_or(expr.span);
                let runner = self.lowering.request(
                    Instance::TaskRunner {
                        result,
                        start: expr.span.start,
                        end: expr.span.end,
                    },
                    origin,
                );
                let runner = self.function_address(runner);
                let task = self.call_runtime("task_new", vec![scope, runner, code], NOWHERE)?;
                if self.lowering.threads && self.may_run_in_parallel(expr) {
                    self.call_runtime("task_dispatch", vec![task, runner], NOWHERE)?;
                }
                // The task takes over the function value's reference.
                self.owned.remove(&code);
                self.consume(scope)?;
                self.own(task, &expr.ty);
                Ok(Some(task))
            }
            ("Task.join", &[task]) => {
                let scope = self.load(task, layout::TASK_SCOPE);
                self.run_tasks(scope, task)?;
                if self.lowering.threads {
                    // The joined task panicked on a worker: raise it.
                    self.call_runtime("task_check", vec![task], NOWHERE)?;
                }
                let result = self.load(task, layout::TASK_RESULT);
                // The task keeps its own reference to the result.
                if self.counted(&expr.ty) {
                    self.retain(result);
                }
                self.consume(task)?;
                self.own(result, &expr.ty);
                Ok(Some(result))
            }
            _ => Ok(None),
        }
    }

    /// Whether the task that the `spawn` call `expr` makes may go to the
    /// worker pool (ADR 0046): its closure captures no capability (the
    /// interpreter's `pure`), and the run is under no limit (`--max-steps`,
    /// `--max-memory`, `--timeout` and `--max-output` hold for the whole
    /// program, so such a run uses one thread).
    fn may_run_in_parallel(&self, expr: &Expr) -> bool {
        if !self.lowering.limits.is_empty() {
            return false;
        }
        let ExprKind::Call { args, .. } = &expr.kind else {
            return false;
        };
        match args.get(1).map(|code| self.ty(&code.ty)) {
            Some(Type::Fn { cap, .. }) => !cap,
            // An unknown closure is treated as one that holds a capability,
            // as the interpreter does.
            _ => false,
        }
    }

    /// The body of [`Instance::TaskRunner`] for a task that gives `result`,
    /// spawned by the call at `span`. Its parameter is the task, which the
    /// queue's reference keeps alive until the end.
    pub(super) fn task_runner(&mut self, result: &Type, span: Span) -> Result<(), Diagnostic> {
        let task = self.temp();
        let ty = Type::Named {
            name: layout::TASK.to_string(),
            args: vec![result.clone()],
        };
        let nothing = self.constant(0);
        let threads = self.lowering.threads;
        let lost = self.label();
        if threads {
            // Whoever claims the task first runs it; the other lets go of
            // the reference it was called with.
            let claimed = self.call_runtime("task_claim", vec![task], NOWHERE)?;
            self.push(Inst::JumpIfZero {
                cond: claimed,
                target: lost,
            });
        }
        let code = self.load(task, layout::TASK_CODE);
        let value = self.invoke(code, &[], span)?;
        self.store(task, layout::TASK_RESULT, value);
        if threads {
            self.store(task, layout::TASK_CODE, nothing);
            self.release(code, &code_type(result))?;
            self.call_runtime("task_finish", vec![task], NOWHERE)?;
        } else {
            let done = self.constant(1);
            self.store(task, layout::TASK_STATE, done);
            self.store(task, layout::TASK_CODE, nothing);
            self.release(code, &code_type(result))?;
        }
        self.release(task, &ty)?;
        self.push(Inst::Return(nothing));
        if threads {
            self.push(Inst::Label(lost));
            self.release(task, &ty)?;
            self.push(Inst::Return(nothing));
        }
        Ok(())
    }

    /// The body of [`Instance::RunTasks`]: its parameters are a scope and
    /// a task of it (or 0).
    pub(super) fn run_tasks_function(&mut self) -> Result<(), Diagnostic> {
        let scope = self.temp();
        let until = self.temp();
        if self.lowering.threads {
            return self.run_tasks_threaded(scope, until);
        }
        let (next, pop, done) = (self.label(), self.label(), self.label());
        self.push(Inst::Label(next));
        self.push(Inst::JumpIfZero {
            cond: until,
            target: pop,
        });
        let state = self.load(until, layout::TASK_STATE);
        let none = self.constant(0);
        self.push(Inst::Branch {
            cond: Cond::Ne,
            lhs: state,
            rhs: none,
            target: done,
        });
        self.push(Inst::Label(pop));
        let task = self.call_runtime("scope_pop", vec![scope], NOWHERE)?;
        self.push(Inst::JumpIfZero {
            cond: task,
            target: done,
        });
        let runner = self.load(task, layout::TASK_RUNNER);
        let dst = self.temp();
        self.push(Inst::CallIndirect {
            dst,
            target: runner,
            args: vec![task],
        });
        self.push(Inst::Jump(next));
        self.push(Inst::Label(done));
        let unit = self.constant(0);
        self.push(Inst::Return(unit));
        Ok(())
    }

    /// [`Self::run_tasks_function`] in a program built for threads. A join
    /// (`until` is a task) runs the joined task itself if nobody has
    /// claimed it, and no other (ADR 0046), then sleeps until it has
    /// finished. The end of a block (`until` is 0) runs the queued tasks,
    /// then sleeps until every task of the scope has finished.
    fn run_tasks_threaded(&mut self, scope: Temp, until: Temp) -> Result<(), Diagnostic> {
        let (next, sleep, done, drain) = (self.label(), self.label(), self.label(), self.label());
        self.push(Inst::Label(next));
        self.push(Inst::JumpIfZero {
            cond: until,
            target: drain,
        });
        let seen = self.call_runtime("task_status", vec![scope, until], NOWHERE)?;
        self.push(Inst::JumpIfZero {
            cond: seen,
            target: done,
        });
        // Nothing runs after a panic of an earlier task.
        self.call_runtime("task_check", vec![until], NOWHERE)?;
        // The queue still holds its own reference to the task, so the
        // runner gets one of its own to let go of.
        self.call_runtime("task_retain", vec![until], NOWHERE)?;
        let runner = self.load(until, layout::TASK_RUNNER);
        let dst = self.temp();
        self.push(Inst::CallIndirect {
            dst,
            target: runner,
            args: vec![until],
        });
        self.push(Inst::Jump(sleep));
        // The end of a block empties the queue first, also of the tasks
        // that have finished (a worker, or a join, ran them), whose
        // entries hold references.
        self.push(Inst::Label(drain));
        self.call_runtime("scope_quiet", vec![scope], NOWHERE)?;
        let task = self.call_runtime("scope_pop", vec![scope], NOWHERE)?;
        self.push(Inst::JumpIfZero {
            cond: task,
            target: sleep,
        });
        let runner = self.load(task, layout::TASK_RUNNER);
        let dst = self.temp();
        self.push(Inst::CallIndirect {
            dst,
            target: runner,
            args: vec![task],
        });
        self.push(Inst::Jump(drain));
        self.push(Inst::Label(sleep));
        let seen = self.call_runtime("task_status", vec![scope, until], NOWHERE)?;
        self.push(Inst::JumpIfZero {
            cond: seen,
            target: done,
        });
        self.call_runtime("task_sleep", vec![scope, until, seen], NOWHERE)?;
        self.push(Inst::Jump(next));
        self.push(Inst::Label(done));
        let unit = self.constant(0);
        self.push(Inst::Return(unit));
        Ok(())
    }

    /// The body of [`Instance::Drop`] for the task type `ty`, before the
    /// object is freed: let go of its scope, its function value if it has
    /// not run, its result if it has.
    pub(super) fn task_drop(&mut self, object: Temp, ty: &Type) -> Result<(), Diagnostic> {
        let Type::Named { args, .. } = ty else {
            return Ok(());
        };
        let result = args.first().cloned().unwrap_or(Type::Unit);
        let scope = self.load(object, layout::TASK_SCOPE);
        self.release(scope, &scope_type())?;
        let code = self.load(object, layout::TASK_CODE);
        let ran = self.label();
        self.push(Inst::JumpIfZero {
            cond: code,
            target: ran,
        });
        self.release(code, &code_type(&result))?;
        self.push(Inst::Label(ran));
        if self.counted(&result) {
            let state = self.load(object, layout::TASK_STATE);
            let skip = self.label();
            self.push(Inst::JumpIfZero {
                cond: state,
                target: skip,
            });
            let value = self.load(object, layout::TASK_RESULT);
            self.release(value, &result)?;
            self.push(Inst::Label(skip));
        }
        Ok(())
    }
}
