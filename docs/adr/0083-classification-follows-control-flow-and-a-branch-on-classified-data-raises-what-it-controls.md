# Classification follows control flow, and a branch on classified data raises what it controls

- **Status:** Proposed (2026-12-21). The user settled each decision below in a grilling session on 2026-12-20. The note behind it is [docs/research/2026-12-ai-first-design-recommendations-review.md](../research/2026-12-ai-first-design-recommendations-review.md). It amends [ADR 0029](0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md), which left implicit flows open.

## Decision

- **Control classification.** Each point in a function has a **control classification**: the highest classification of the conditions that decide whether the point runs. A `Bool` or `Int` that is computed from classified text or bytes carries that classification. A value written, and a sink called, at a point takes at least the control classification of that point. So `if name.contains("x") { log("yes") }` is an error when `name` is above the ceiling of `log`.
- **Reach.** The rule covers `if`, `match`, `while` and `for`, and every exit whose use depends on classified data: early `return`, `?`, `break` and `continue`. After such an exit, the rest of the function has the control classification of the exit condition.
- **Results of inspecting classified data.** A `Bool` or `Int` that depends on classified text or bytes is classified, so the exception for non-text results in ADR 0029 is removed. Classification still erases after checking; no run-time flag is added.
- **Lowering stays as before.** Only a `Declassify` capability lowers a classification (ADR 0029), and every use is an audit site. A length or equality check that is safe to reveal is written with `Declassify`.
- **Out of scope.** Timing, termination and memory channels. The documentation says so.

## Why

The grill asked whether to keep sink ceilings alone or to track the flow of decisions. The user chose the widest of the three options offered, so a program cannot leak a secret one bit at a time through a branch or a loop exit. Branch taint is the standard model for this (a program-counter label), and the Lean model can state and prove it as the noninterference result that ADR 0029 deferred.

## Considered options

- **Keep ADR 0029 as it is.** Rejected by the user: the bit-by-bit leak stays open.
- **Extend only to `Int` and `Bool` results, with no control flow.** Not chosen.
- **Branch taint only, without loops and early exits.** Rejected by the user: an early `return` or `?` that depends on a secret leaks through whether a later sink runs.
- **A sink-only check on branches.** Not chosen: fewer errors, but it needs the effects of the whole branch and is harder to prove.

## Consequences

- More programs are refused. A `Public` sink after a classified branch needs a restructure or `Declassify`. The spec must measure the rate on `examples/` and `site/` and may add a diagnostic that names the branch.
- The checker, the interpreter and every native backend keep one behaviour (ADR 0014). The rule is a compile-time check, so no run-time cost is expected; the spec confirms it.
- The Lean model changes in the same PR as the checker rule (`docs/agents/formal.md`). Follow-up #779, the noninterference proof, now covers this rule and moves up in priority.
- Spec #770 is built. This needs a new spec, and it changes the documented "implicit flows are open" caveat in the classification guide and the compliance wording.
- This record is a one-way door: programs that checked before may stop checking.
