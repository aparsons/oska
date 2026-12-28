# Research: does Rattle ship without unit tests because it has proofs, and could Oska use proofs to need fewer tests?

- **Date:** 2026-12-28 (date of access for every link)
- **Snapshot:** Rattle [`3237c14`](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56), its only commit. Oska `main` at `599df8d1`.
- **Method:** a shallow clone of Rattle, read and searched, not built or run. Counts are `grep` and `wc` over source text. This note follows [the earlier Rattle comparison](2026-12-rattle-comparison.md), which did not open Rattle's tests.

## Short answer

*Inference* from the evidence below. No. Rattle has proofs **and** many tests. What is true is narrower: Rattle's tests are not part of the executable it ships, and its proofs cover every input, so a test is not how it shows that a contract holds. Oska can use proofs to replace some tests of Oska programs once it has a prover, which it does not. For the tests of `oskac` itself, few could be replaced.

## What Rattle does

- It has `#[test]` functions, `#[should_panic]`, `#[ignore]` and test-only dependencies ([test runner README](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/runner/README.md)).
- Tests "don't ship": an ordinary build reads a crate with its tests erased (same page). This is the likely source of the claim. *Inference.*
- Tests are proved like other functions, so one with undefined behaviour fails the build. A false `assert!` still fails only when the test runs (same page).
- The repository has a [testing section](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#testing): `bazel test //...` runs the tests and the proofs, and the README gives about 90 and 45 minutes on 12 cores for its two commands.
- Counts: about 930 `program_test` and 300 `theorem_test` declarations in Bazel files; 1,052 `#[test]` attributes in `rattle/compiler/` and 9,610 in `antt/`, the proof assistant (counted over [the snapshot](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56)).
- The standard library's sources have no `#[test]` attribute. Its tests are separate programs under `rattle/library/*/tests/` ([library](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/library)).
- The [threat model](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#testing) relies on testing where proofs stop: the machine model is tested, not proved, the front end was compared with another compiler, and the backend was fuzzed. Its details page warns that contracts can [say less than they appear to](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL_DETAILS.md).

## What the proofs cost

Raw line counts, comments included, over [the examples](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/examples):

| Rattle example | Code (`.rt`) | Specs and proofs (`.antt` under `specs/` and `proofs/`) |
|---|---|---|
| `examples/zlib` | 7,493 | 19,976 |
| `examples/ray_tracer` | 6,443 | 28,358 |

*Inference:* proofs trade test lines for more proof lines. That trade is cheaper when an agent writes them, but someone must still read the specs.

## Oska today

- The Rust workspace behind `oskac` (all of [`crates/`](../../crates)) has about 6,200 `#[test]` functions; below, `oskac` means that whole toolchain. About 5,700 are in `tests/` folders and check behaviour from outside: diagnostic codes, fixes, authority reports, and agreement between the interpreter and native code. About 500 are inline in source files.
- Oska already has proofs, in the Lean model of Oska Core (ADR [0018](../adr/0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md)) and model checking in TLA+ (ADR [0019](../adr/0019-concurrency-is-model-checked-in-tla-before-it-is-built.md)). The Lean reference runs again the runtime tests whose programs are in Oska Core ([`docs/agents/formal.md`](../agents/formal.md)). The proofs are about the model, not the Rust code, and `docs/agents/formal.md` asks for no test to be removed.
- Oska programs have `test` blocks ([testing guide](../guide/testing.md)) and `requires`/`ensures` contracts. Every contract is checked at run time; `proved` is reserved (ADR [0045](../adr/0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md)). *Inference:* a run-time contract needs a test or a real run to exercise it.

## Could Oska need fewer tests?

*Inference* throughout.

1. **Oska programs: yes, later, for one kind of test.** A prover could make tests redundant when they sample a property for many inputs: no panic, index in range, a result within bounds. Tests of examples ("this input gives this output"), of IO and of intent stay, unless the contract states the whole behaviour. ADR 0045 already gates a prover spec on an eval batch that measures whether contracts help agents. A `proved` contract still runs in `--release` unless the user passes an explicit flag (ADR 0045).
2. **`oskac`: very little.** Most tests pin a message, a code or behaviour on a real platform. A proof of "the checker is sound" would not say which diagnostic an agent sees. `oskac` is Rust, so proving its code would need a Rust verifier, a new tool and a new trusted base. Candidates would be small pure functions such as instruction encoders. No such tool was evaluated here.
3. **If the aim is less test upkeep**, proofs are an expensive route. Table-driven and generated tests (the interpreter could serve as the oracle for differential fuzzing, which Oska does not have yet) cut hand-written cases sooner. This note did not measure upkeep cost or duplication among the 6,200 tests, which is the first thing to measure.

## Open

- Rattle was not built, so no claim here says its tests or proofs pass.
- The counts include every match of the pattern; they are sizes, not coverage.

## Sources

- Rattle at [`3237c14`](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56): the README, test runner README and threat model linked above.
- Oska at `599df8d1`: `crates/`, `docs/guide/testing.md`, `docs/agents/formal.md`, ADRs 0018, 0019 and 0045.
