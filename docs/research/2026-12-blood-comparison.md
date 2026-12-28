# Research: how does Oska compare with Blood, and what should Oska take from it?

- **Date:** 2026-12-28
- **Snapshot:** Oska `main` at `599df8d1`. Blood: [`anomalyco/blood`](https://github.com/anomalyco/blood) at `334b7a6` (2026-12-28), latest release `v0.0.25`.
- **Method.**
  - **Blood, read here:** the README, `AGENTS.md`, the guide cards in `docs/guide/`, `docs/blood-defaults.md`, the ownership rules, the prover README, `.github/SECURITY.md`, the agent skill and error references, the `pkg/verify` README, the latest release notes, and a few definitions in `pkg/sql` and `std`. I did not build or run Blood, and I read little of the compiler. Speed and size figures are Blood's own claims.
  - **Oska, read here:** the guides for testing, packages, maps, the threat model, what works today and the agent loop, ADRs 0021, 0041 and 0042, parts of `docs/design.md`, and a search of issue titles.
  - Blog posts about Blood were not read: this session's network refused their hosts.
  - My reasoning, as opposed to a source's statement, is marked *Inference*.
- **Question:** how does Blood compare with Oska, and which of its features would make Oska a better AI-first, secure-by-default language?

## Summary

Blood is a self-hosting language from Anomaly, the team behind OpenCode. It is pre-alpha, MIT licensed, takes no outside pull requests, and its own security policy says the ownership checker still accepts some unsafe programs. Its goal is speed of feedback: "seconds from edit to complete verdict (types, ownership, reaching tests)". Its README leads with speed and breadth, not security.

Oska is stronger on security. Blood is stronger on testing tools, on keeping agents current across releases, and on the size of its libraries. The most useful things to take:

1. Property tests with seeds, shrinking and a replay command, fed by contracts.
2. Test stand-ins that can be controlled and can fail.
3. A machine-readable API diff and rewrite rules with each release.
4. Deadlines and `race` for tasks, with virtual time in tests.

## 1. Side by side

| Topic | Blood | Oska |
| --- | --- | --- |
| Memory | Compile-time ownership and borrowing, no lifetime syntax, no collector. Known gaps. | Value semantics with reference counting, and use-once types for keys (ADR 0063; a general rule is in progress, not on `main`). |
| Authority | A signature lists the services it uses: `needs { std.sys.Fs }`. A service is reached by name, and `provide` picks the implementation. A file read takes any path string. | Authority is a value that is passed in. A directory capability is confined to its root (ADR 0008). |
| Where authority is limited | `caps` per package, only if that package's manifest sets it. It does not limit services a caller passes in. A fetched package gets nothing until granted, and each dependency chain needs its own `Grant`. | No ambient authority anywhere. An approval covers a dependency's whole subgraph (ADR 0041). |
| Untrusted data | I found no type that marks untrusted text. `sql.exec` takes any `str`; safety depends on the writer using parameters. | Trust flag on text (ADR 0006) and classification flag (ADR 0029; ADR 0083, proposed and not built, extends it to control flow). Untrusted text cannot reach a sink. |
| Secrets | `std.Redacted` hides printing. Constant time is checked in CI for the crypto library. | `Secret` types, and the checker refuses a branch or address that depends on a secret integer. |
| Foreign code | C FFI with `allow_ffi`, which is "trusted native code" and not a sandbox. | No FFI. |
| Failures | `fails { E }` in the signature, `?`, `??`, `catch`. | `Result` and `?`. |
| Arithmetic | `+ - *` are checked. Integer conversions never trap and wrap silently (-4 becomes a very large `u64`). | Checked, and `to_u8()` panics when the value does not fit. |
| Contracts | `requires`, `ensures`, refined types, all checked at run time. Predicates must be provably terminating. A verifier removes bounds and overflow checks it can prove. | `requires` and `ensures` checked at run time, a release check for vacuous ones accepted and not yet on `main` (ADR 0085). Refined types specified (#1388). |
| Testing | Seeded property tests with shrinking and replay, fuzzing, model checking (`pkg/verify`), replaceable services. | `test` blocks, fixed stand-ins on `t`, snapshots, coverage, a seeded task scheduler. |
| Concurrency | `scope`, `fork`, `all`, `race`, `with_timeout`, channels, cancellation, virtual time in tests. | `scope`, `spawn`, `join`, `par_map`. Channels and `select` are not built. |
| Code generation | `@derive` runs compile-time code. | No macros (ADR 0003). |
| Diagnostics for agents | `blood --json check` gives `diagnostics` as strings, with no separate code, span or fix. | Stable codes, spans, fixes with an applicability, and `oskac fix`. Five agent query commands. |
| Agent support | A skill and offline guide cards ship with each release, plus `api-diff.txt`, `UPGRADE.md` and `blood rewrite`. A repository rule says to test diagnostic and syntax changes on agent evals. | Agent guide, plugin, syntax card, `oskac doc`, `oskac explain`. An eval harness exists; no batch has run. |
| Libraries and platforms | Large: HTTP, gRPC, SQL, SQLite, Postgres, Redis, TLS, native UI, many formats. macOS arm64 and Linux; Windows experimental. | Small standard library. `std.sql`, `std.proc` and `std.llm` check but do not run. Five native platforms with one behaviour. |

## 2. Where Oska is ahead

*Inference* from the table:

- **Injection.** This is the largest difference. An agent in Blood can build SQL by interpolation and the checker accepts it. Oska refuses it.
- **Authority.** `needs { std.sys.Fs }` says that a function uses files, not which files. An Oska directory capability says which directory.
- **A diagnostic an agent can act on.** Codes, spans and fixes beat rendered strings.
- **No foreign code.** One `allow_ffi` in a Blood program removes the guarantees for the whole process.

## 3. What Oska should take

Ordered by value per cost. Every item is a proposal. On 2026-12-21 Adam chose to run the first eval batch before building new items from an outside list (recorded in the project's working notes, not in the repo); this note does not change that.

### 3.1 Property tests that replay

Blood: a test that takes `(seed: u64, mut t: std.Tape)` draws random input, runs seeds 0 to 7, shrinks a failure and prints a `--replay` token. `pkg/verify` separates the verdicts `Proved`, `Bounded`, `Sampled`, `Violated` and `Unknown`, and reports `Unknown` when every trial was rejected.

Oska has the parts and not the feature: contracts, refined types (specified) and a `--seed` for task order. [The AI-first note](2026-11-ai-first-secure-by-default-language.md) proposed `oskac test --check-contracts` (G-07); I found no ticket for it.

Proposal: generate inputs that meet `requires` and the refined types, check `ensures`, print the smallest failing input and the command that repeats it. Report it as a test result, not as a contract status: ADR 0045 fixes three statuses, and a random trial is not `proved`. Fail when no input was accepted. *Inference:* this is the best fit for AI-first, because an agent writes a contract once and the machine looks for the counterexample.

### 3.2 Stand-ins that can be controlled and can fail

Blood replaces any service in a test, with ready layers such as `Clock.Test`, `Stdio.BrokenPipe` and `Stdio.Full`.

Oska's `t` has a clock fixed at zero and an empty in-memory file system, and `t.net` refuses every connect. I found no way to move the clock, make a write fail or script a network reply. *Inference:* error paths are where agent code is weakest, and Oska cannot test many of them.

Proposal: add controls to the stand-ins (advance the clock, fail the next write, break `stdout`, script replies). Do not copy user-written service layers: an Oska test already passes values, and the stand-ins should stay toolchain-owned so that a fake cannot reach a real host.

### 3.3 Release-to-release migration data

A model learns a language from old text, and a pre-alpha language changes often. Blood ships `api-diff.txt`, `UPGRADE.md` and versioned rewrite rules (`blood rewrite --to X.Y.Z`) with each release.

Oska has a changelog, editions for the prelude, `oskac fix` and `oskac doc --format=json`. Proposal: publish an API diff of two releases from `oskac doc`, and have `oskac fix` carry rules for renamed and removed items. The diff is small work; the rules can follow.

### 3.4 Deadlines and `race`, with virtual time

Blood has `race`, `race_ok`, `all` and `with_timeout`; each cancels and joins the others before it returns, and tests run them on a virtual clock. Oska has `--timeout` for a whole run, a step limit, and fixed timeouts on network calls. A program cannot set a deadline of its own or take the first of two results. *Inference:* a tool-calling agent program and a server both need that. It needs its own design: both backends must behave the same (ADR 0007, ADR 0014), so a wall-clock deadline has to come from a capability, and tests need the seeded scheduler and virtual time.

### 3.5 Smaller items

- **Skip tests that cannot have changed.** Blood's `test` reuses results per definition. Oska's build cache reuses whole results. Worth measuring when test time hurts.
- **Per-function budgets.** `@budget(max_steps, max_heap_allocs)` bounds one function. Oska bounds a whole run.
- **A mutation gate.** `verify.breaks` requires that a broken version fails. This matches the weak-contract check in [the Rattle note](2026-12-rattle-comparison.md). ADR 0078 and ADR 0085 leave mutation testing undecided.

## 4. What not to take

- **A randomly keyed map.** Blood's default maps are unseeded, and it offers `std.SecureMap` with a random key. ADR 0028 rejects a seeded or random hash, "now and later", because it breaks the same-output rule. The cost stays: chosen keys can end in the panic `P0045`, so use a `SortedMap` for hostile keys.
- **Services reached by name.** It is shorter to write and weaker than capability values.
- **C FFI**, **compile-time derive code**, **wrapping integer conversions** and **string SQL**. Each undoes a decision Oska made for security.
- **A grant per dependency chain.** It is stricter than Oska's approval, but ADR 0041 chose subgraph approval on purpose, and `oskac audit` lists each package.
- **Breadth first.** A large unaudited library set, TLS included, is a large trust surface.

## 5. Open questions

- I did not test any Blood claim, including what its checker refuses.
- I did not check how Blood enforces `needs` through closures, traits and stored functions.
- I did not check whether `blood` has a lint or library for untrusted data outside the files listed above.
