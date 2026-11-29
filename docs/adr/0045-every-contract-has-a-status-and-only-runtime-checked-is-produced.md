# Every contract has a status in the check report, and only `runtime-checked` is produced

- **Status:** Accepted (2026-11-29), for the contract status report and eval gate spec (#955). The note behind it is [docs/research/2026-11-language-feature-comparison.md](../research/2026-11-language-feature-comparison.md). It builds on [ADR 0018](0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md) and [ADR 0019](0019-concurrency-is-model-checked-in-tla-before-it-is-built.md), which hold the earlier verification plan.

`docs/design.md` promises that the compiler will one day prove some contracts and report which ones. Today every `requires` and `ensures` is checked at run time, and stays on under `--release`. A reader of the check report cannot tell what the checker knows about a contract, and nothing measures whether contracts help the agents that write the code. This record fixes the vocabulary now, so a prover added later is not a breaking change, and it builds no prover.

## Decisions

1. **Three statuses.** Each contract has one **contract status**:
   - `runtime-checked`: the contract is evaluated each time the function runs, and a false result panics.
   - `proved`: the checker showed the contract holds for every input that meets the `requires` clauses.
   - `counterexample`: the checker found an input that breaks the contract.

   The values are spelled in lower case with a hyphen, as written above. `proved` and `counterexample` are reserved: no checker produces them yet. A report consumer must accept all three.
2. **Only `runtime-checked` is produced** until a separate spec, and its own ADR, accepts a prover. That spec must also define the payload of a `counterexample`.
3. **A prover never removes a run-time check** unless the user passes an explicit flag. A `proved` contract still runs in `--release`. This keeps "check, don't trust" intact if the prover has a bug.
4. **Position in the report.** `oskac check --format=json` gets two new top-level keys, after `attenuations` and before `verdict` and `authority_diff`:
   - `contracts`: one entry per `requires` or `ensures` clause, in source order (file by file, as the other arrays). Each has `function` (the function or trait method, named as in `functions`), `kind` (`"requires"` or `"ensures"`), `path`, `span` (byte offsets of the clause) and `status`.
   - `contract_counts`: an object with the three status names as keys and the number of contracts with each status as values, such as `{"runtime-checked":3,"proved":0,"counterexample":0}`. All three keys are always present.

   The array and the object are present when there are no contracts (`[]`, and zeros).
5. **Trait contracts are reported once, on the trait method.** The design binds every impl to them, so they are not repeated per impl. A contract that uses `old()` is an ordinary entry; it needs no special case.
6. **Schema version.** The check report carries no schema version today, and this record does not add one. The change is additive: two new keys, and a consumer that ignores unknown keys keeps working. The documented shape in `docs/checker.md` is the schema; a test pins the three status values and rejects any other.
7. **An eval gate decides whether a prover spec is written.** The eval harness gets a contract task class and a baseline run with run-time checking only. The user sets the pass threshold after seeing the baseline, and no number is chosen before it.

## Options considered

- **Build the prover first.** Rejected: it adds a large piece of trusted code and a compile-time cost on a guess, before any measurement says contracts help agents.
- **Report only `runtime-checked` and add the other values later.** Rejected: a consumer written against two values would break when a third appears.
- **A boolean `proved` field.** Rejected: it has no place for `counterexample`, and a boolean cannot grow.
- **List trait contracts on every impl.** Rejected: the report would repeat one contract per impl and a count would overstate the contracts.
- **Add a `schema` version number now.** Rejected: no other part of the report has one, and an additive change needs none.

## Consequences

- The report summary lets a CI job diff contract counts by status. Once a prover exists, a drop in `proved` shows as a diff.
- Tool authors can write the parser once.
- A prover spec starts from this record and the baseline number, not from a guess.
- This record is a one-way door: the status names are public once released.
