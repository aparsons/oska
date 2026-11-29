---------------------------- MODULE ScopedTasksNoGate ----------------------------
(* ScopedTasksSched with Gate = FALSE (ScopedTasksNoGate.cfg): a task that  *)
(* holds a capability in a scope with no Sched starts in parallel like any  *)
(* other. TLC must find two such tasks running at once, which is the        *)
(* nondeterminism ADR 0046 forbids. The formal step fails if it does not.   *)
EXTENDS ScopedTasksSched
=============================================================================
