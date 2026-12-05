--------------------------- MODULE ScopedTasksSched ---------------------------
(* The Sched-gated parallel rule (ADR 0046, issue #965) on top of          *)
(* ScopedTasks. A spawned task holds a capability or it does not, and a    *)
(* scope holds Sched or it does not (both chosen freely, so every program  *)
(* up to the bound is in the state space). A task is ORDERED when it holds *)
(* a capability and its scope holds no Sched. Ordered tasks run in spawn   *)
(* order and never two at once, which is how today's sequential tasks      *)
(* behave, so effects cannot interleave. Every other task starts as        *)
(* ScopedTasks says: any free worker may take it.                          *)
(*                                                                         *)
(* The gate is only on starting a task, and on starting it again after it  *)
(* parked. A parked ordered task gives up its turn, so an ordered task     *)
(* that joins a later ordered task cannot deadlock the scope: the turn     *)
(* passes on while it waits. Gate = FALSE turns the rule off (see          *)
(* ScopedTasksNoGate): TLC must then find two ordered tasks running at     *)
(* once. parallel-tasks.md has the design.                                 *)
EXTENDS Naturals, FiniteSets

CONSTANTS MaxTasks, MaxScopes, Workers, ConfineScopes, Gate

VARIABLES st, home, knows, scopes, stack, waits, sst, owner, around,
          caps,     \* caps[t]: t captured a capability (main: no)
          holds,    \* holds[s]: scope s holds Sched
          begun     \* begun[t]: t has started at least once

Base == INSTANCE ScopedTasks

TaskIds == Base!TaskIds
ScopeIds == Base!ScopeIds
Main == Base!Main
None == Base!None

baseVars == <<st, home, knows, scopes, stack, waits, sst, owner, around>>
vars == <<st, home, knows, scopes, stack, waits, sst, owner, around, caps, holds, begun>>

Ordered(t) == t # Main /\ caps[t] /\ home[t] # None /\ ~holds[home[t]]
Active(t) == st[t] = "running"

TypeOK ==
  /\ Base!TypeOK
  /\ caps \in [TaskIds -> BOOLEAN]
  /\ holds \in [ScopeIds -> BOOLEAN]
  /\ begun \in [TaskIds -> BOOLEAN]

Init ==
  /\ Base!Init
  /\ caps = [t \in TaskIds |-> FALSE]
  /\ holds = [s \in ScopeIds |-> FALSE]
  /\ begun = [t \in TaskIds |-> FALSE]

\* An ordered task takes its turn only when no other ordered task runs and
\* every earlier ordered task of its scope has started.
MayStart(t) ==
  \/ ~Gate
  \/ ~Ordered(t)
  \/ /\ \A u \in TaskIds : Ordered(u) /\ u # t => ~Active(u)
     /\ \A u \in TaskIds : (Ordered(u) /\ home[u] = home[t] /\ u < t) => begun[u]

Schedule(t) ==
  /\ MayStart(t)
  /\ Base!Schedule(t)
  /\ begun' = [begun EXCEPT ![t] = TRUE]
  /\ UNCHANGED <<caps, holds>>

\* The other base steps. A spawn sets the new task's capability bit, and a
\* scope that opens gets its Sched bit; both are free choices.
Choose ==
  /\ \E c \in BOOLEAN, h \in BOOLEAN :
       /\ caps' = [u \in TaskIds |->
            IF st[u] = "unused" /\ st'[u] = "ready" THEN c ELSE caps[u]]
       /\ holds' = [s \in ScopeIds |->
            IF sst[s] = "unused" /\ sst'[s] = "open" THEN h ELSE holds[s]]
  /\ UNCHANGED begun

WakeJoin(t) == Base!WakeJoin(t) /\ Choose
WakeClose(t) == Base!WakeClose(t) /\ Choose
TaskStep(t) == Base!TaskStep(t) /\ Choose

Next ==
  \/ \E t \in TaskIds : Schedule(t)
  \/ \E t \in TaskIds : WakeJoin(t) \/ WakeClose(t) \/ TaskStep(t)
  \/ Base!Ended /\ UNCHANGED <<caps, holds, begun>>

Fairness ==
  \A t \in TaskIds :
    /\ WF_vars(TaskStep(t))
    /\ WF_vars(WakeJoin(t))
    /\ WF_vars(WakeClose(t))
    /\ SF_vars(Schedule(t))

Spec == Init /\ [][Next]_vars /\ Fairness

\* --- properties --------------------------------------------------------------

\* Effects do not interleave: at most one ordered task runs at a time.
NoParallelEffects ==
  \A t, u \in TaskIds : (t # u /\ Ordered(t) /\ Ordered(u)) => ~(Active(t) /\ Active(u))

\* Ordered tasks of a scope start in spawn order.
OrderedStartInSpawnOrder ==
  \A t, u \in TaskIds :
    (Ordered(t) /\ Ordered(u) /\ home[t] = home[u] /\ u < t /\ begun[t]) => begun[u]

\* Every program still ends: the gate cannot starve a task or deadlock a
\* scope. With TLC's deadlock check this is the liveness side of the rule.
ProgramEnds == <>(st[Main] = "done")
=============================================================================
