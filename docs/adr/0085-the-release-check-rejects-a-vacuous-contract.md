# The release check rejects a vacuous contract

- **Status:** Accepted (2026-12-25). The user settled each decision in a grilling session. The note behind it is [docs/research/2026-11-ai-first-secure-by-default-language.md](../research/2026-11-ai-first-secure-by-default-language.md). It builds on [ADR 0045](0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md) and [ADR 0084](0084-a-refined-type-names-a-checked-constraint-and-a-guard-on-the-same-condition-skips-its-check.md).

`ensures |r| true`, `ensures |r| r == r` and a pair such as `requires x > 0` with `requires x < 0` all pass `oskac check --release` today, so a contract can look like a promise and say nothing. A **vacuous contract** is a release check error. There are four kinds:

1. A clause that is constant `true` or constant `false`.
2. A clause that compares a value with itself, on any type but `Float`, where `r == r` is false for NaN.
3. An `ensures` clause that never uses the result.
4. `requires` clauses of one function that contradict each other in comparisons of `Int` values with constants.

No solver is used. An ordinary check accepts these, as it accepts `todo()`, so a program can still run while its contracts are unfinished.

## Options considered

- **An error on every check.** Rejected: it blocks half-written programs and rewards deleting the contract.
- **A warning level.** Rejected: Oska has no warnings, and this is not a reason to add them.
- **Constant clauses only.** Rejected: `r == r` gets around it.
- **Mutation testing of contracts.** Not decided here. It is the way to find a weak but true contract, and it needs more machinery.

## Consequences

- A program that passed the release check can now fail it. This record is a one-way door once released.
- The rule is syntactic. A contract can pass it and still be too weak.
- The contradiction test must never refuse a set of clauses that some input satisfies.
- The contract status in the report does not change (ADR 0045).
