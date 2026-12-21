# A refined type names a checked constraint, and a guard on the same condition skips its run-time check

- **Status:** Proposed (2026-12-21). The user settled each decision below in a grilling session on 2026-12-20. The note behind it is [docs/research/2026-12-ai-first-design-recommendations-review.md](../research/2026-12-ai-first-design-recommendations-review.md). It amends [ADR 0045](0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md) on one point: a run-time check is skipped for a refined type when a guard already states the same condition.

## Decision

- **Refined type.** A type can be declared as a base type with a condition, for example `type Percentage = Int where self >= 0 && self <= 100`. The spec fixes the syntax. The only way to make a value is a checked constructor that returns `Result`; it tests the condition at run time.
- **Where the check can be skipped.** The checker skips the run-time check, and reports the construction as `statically checked`, in three cases only: the value is a literal that meets the condition; the value already has the refined type, or a type that implies it; or a guard on the same `Int` comparisons dominates the construction, as in `if x >= 0 && x <= 100 { Percentage(x) }`. The comparisons are on `Int` values and constants, joined by `&&`, `||` and `!`. No solver is used and no other reasoning is added.
- **Report.** Each construction has a status, using the vocabulary of ADR 0045: `runtime-checked`, or `statically checked` for the three cases above. `proved` stays reserved and is never reported for a refined type.
- **Soundness rule.** A skip is correct only if the guard and the condition are the same condition after normalisation. The checker is trusted code here, so each skip rule needs a Lean statement of its soundness before it ships (ADR 0018).

## Why

The list asked for simple refinement types. The user chose a checked constructor plus branch narrowing, which removes the redundant checks in the guarded code that agents write, without a solver. ADR 0045 declined a prover because it adds trusted code on a guess. This record keeps that line: no solver and no arithmetic reasoning, only a match between a guard and a condition.

## Considered options

- **A checked constructor only.** Not chosen: every guarded construction would pay for a second check.
- **A solver with a re-checkable certificate.** Rejected: it adds a heavy dependency and compile time, and ADR 0045 listed it as rejected.
- **No refined types; use contracts and `std.validate`.** Rejected by the user: a contract does not follow a value, so the constraint is repeated at each use.

## Consequences

- ADR 0045 decision 3 says a prover never removes a run-time check unless the user passes an explicit flag. A guard match is not a prover: the guard is the same check the user wrote. The spec must make that argument precise, and must say whether the skip needs a flag under `--release`. This is an open point for the spec and for review.
- Refined types are a new language feature and need a glossary entry, a Lean model change, and the same behaviour on both backends (ADR 0014).
- The report gets a `refinements` entry per construction, or the existing `contracts` array is extended; the spec decides, and a consumer must accept new statuses (ADR 0045).
- This record is a one-way door: the status name and the syntax become public once released.
