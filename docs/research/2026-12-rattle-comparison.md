# Research: how does Oska compare with Anthropic's Rattle, and what would make Oska a better AI-first, secure-by-default language?

- **Date:** 2026-12-20
- **Snapshot:** Oska `main` at `4ba4d26` (merge of PR #1381). Rattle: the `anthropics/rattle` repository as served on 2026-12-20 (one commit, per its page).
- **Method.**
  - **Rattle, read here:** the repository README, `rattle/docs/THREAT_MODEL.md`, `rattle/docs/GUIDE.md` and `skills/rattle/SKILL.md`, fetched over HTTPS. I did not clone Rattle, build it, run any demo, or open `antt/`, `x86-model/`, the second skill (`skills/antt`) or the tests. This session has no GitHub API access to that repository.
  - **Oska, read here:** `docs/guide/threat-model.md`, ADR 0045 and the headings of ADRs 0018, 0019, 0023, 0063 and 0078 to 0080, and the 2026-11-30 and 2026-12-03 sections of [the AI-first note](2026-11-ai-first-secure-by-default-language.md). I did not build or run `oskac`.
  - Claims that are my reasoning and not a source's are marked *Inference*.
- **Question (Adam's):** compare and contrast Oska with Rattle. What functionality would help Oska be a better AI-first, secure-by-default language? What important features is Oska missing?

## Summary

Rattle and Oska both say that AI writes most code and that the language must make the result checkable. They check different things.

- **Rattle proves the program correct.** It is a Rust-like language with dependent types. A function carries `requires` and `ensures` clauses, and the build fails unless every proof obligation is discharged. The proofs run down to the x86 bytes of the executable. Its README calls it a research preview that is not maintained, not security audited, and not for verifying untrusted or malicious code.
- **Oska constrains what a program may touch.** Authority is a capability in a signature, text carries trust and classification flags, and the checker prints the authority of every function. Contracts exist, but each one is a run-time check (ADR 0045: `proved` is reserved and nothing produces it).

The two answer different questions. Rattle answers "is this code correct, for every input?". Oska answers "what could this code do if it were wrong or hostile, and who approved that?". *Inference:* an AI-written program needs both, and neither project has both. Rattle's guide says total code can do no IO and unconfined code can do any IO, which is one bit of authority. Oska has no static proof that a function never panics, never overflows, or never indexes out of range.

The most useful things to take from Rattle are not dependent types. They are listed in part 3, and the first two are cheap and the third is the most valuable but needs its own spec:

1. A per-function **obligation list** for panics, overflow, division and indexing, shown in the check report (the shape of Rattle's proof goals, without a proof assistant).
2. A written **trusted base and machine assumptions** list, in the style of Rattle's threat model.
3. **Fuzzing and an AI-driven audit** of the checker and native backend, which Rattle did. Oska has a seeded fuzzer for the store (`crates/oska-run/tests/store_hardening_fuzz.rs`) and no fuzzer for the checker, parser or backend.

## 1. Side by side

| Topic | Rattle (from its README, guide and threat model) | Oska (from the repo) |
|---|---|---|
| Aim | End-to-end verified programs, memory safe by default, fast builds (target: edit to binary in under 100 ms incremental), O3-class verified backend. | AI generates, Oska verifies, humans authorize. Capability authority, trust and classification flags, a signed authority policy (ADR 0078). |
| Surface | Rust-like: ownership, borrows, traits, closures, `async`. | Own syntax, value semantics with reference counting (ADR 0001), no user macros (ADR 0003), no async by design. |
| Safety model | Borrow checker plus proofs. Anything the type system cannot show safe needs a proof. `unsafe` needs handwritten separation-logic proofs. | Memory safe by construction (refcounted values, no raw pointers in user code). The only Rust `unsafe` is in `oska-sys` (ADR 0009). |
| Contracts | `requires` and `ensures` written in AnTT, a Lean-like proof language. They never run. Every one must be proved. | `requires` and `ensures` in the signature. All checked at run time and kept under `--release`. Statuses `proved` and `counterexample` reserved (ADR 0045). |
| Effects and authority | `#[total]` (no IO, terminates), `#[never_panics]`, `#[unconfined]` (any IO). IO contracts describe system calls. | Capabilities are the effect system (ADR 0002). `oskac check` prints per-function authority. Baseline diff, exit 3 on widening, unused authority is a release error (ADR 0016). |
| Untrusted data | Not described in what I read. | Trust flag on text (ADR 0006), classification flag with sink ceilings (ADR 0029, building). |
| Arithmetic and indexing | Overflow, division by zero, shifts, indexing, string slicing, narrowing casts and NaN each become a proof obligation. | Checked at run time (panic codes). Not reported as obligations. |
| Resource limits | Not guaranteed: a program may abort by exhausting stack, heap or threads. Listed as an open question. | Deterministic step limit on every backend (ADR 0021) and `--max-memory`. |
| Backend | Verified x86-64 Linux backend, proved to preserve MIR semantics. Front end (source to MIR) is trusted. | Own aarch64 and x86_64 codegen for Linux, macOS and Windows, plus WASM (ADR 0011, 0014, 0047). Backend correctness by differential suite against the interpreter, with a Lean reference for Oska Core (ADR 0018). |
| Concurrency | Threads inside the proof model; "no thread is starved" is a termination premise. | TLA+ models gate each slice (ADR 0019); parallel tasks in the interpreter, native threads on Linux, macOS and Windows still open (ADR 0046). |
| Foreign code | Each foreign contract is an axiom; one false axiom voids every guarantee. Axioms print to `NAME.verdict.axioms`. | No FFI (deliberate). WASM component imports and host bindings are planned. |
| Trusted base | Written out in full (AnTT kernel and elaborator, front end, MIR semantics, x86 and Linux models, driver, the `rattle` binary, Bazel and caches). | `docs/guide/threat-model.md` lists where guarantees stop (checker, `oska-sys`, `std.rt`, two backends). Shorter, and no list of machine assumptions. |
| Supply chain | Bazel monorepo, no registry. README warns not to share caches with untrusted parties. | Git-URL packages, lockfile, approvals (ADR 0010, 0041, 0042); signed releases and provenance attestation; fetch not built. |
| Agent interface | Two skills in Agent Skills format. Open proof goals print with the facts each may use, so they act as holes. | Stable diagnostic codes with spans and fixes, JSON check report, MCP and hook integration, `--guard` and agent profile specified (ADR 0078 to 0080). |
| Maturity | One commit, "not maintained", "not accepting contributions". Demos: verified zlib, ray tracer, an x86 model that boots Linux. | Pre-alpha, v0.6.0 is the latest tag; v0.7.0 is planned (see [the 0.7.0 timing note](2026-12-release-0-7-0-timing.md)). Very active. |

## 2. Where Oska is already ahead or different

*Inference* in each case, from the table.

- **Authority is a first-class, diffable artifact.** Rattle has one bit (total versus unconfined). Oska's per-function authority, baseline, and the signed policy with a human-only key (ADR 0078) address the threat Rattle's README leaves out: an agent that widens its own permissions. Rattle's skill says "never get a pass by weakening a contract" as prose; Oska's `--guard` makes the same rule a check that does not depend on the agent obeying.
- **Data flow.** Trust and classification flags have no Rattle counterpart in what I read. Prompt injection and exfiltration are the failure modes of agent-written programs, and neither is a memory-safety or functional-correctness property.
- **Portability.** Rattle targets x86-64 Linux 6.18 with x86-64-v3 and no glibc. Oska builds and runs natively on five platforms and holds them to one behaviour (ADR 0014).
- **Cost to adopt.** A Rattle program needs a proof for every obligation, and the guide calls pointer code "much more work". Oska's checks need no proof, so an agent gets a verdict in one check run.
- **Honest scope.** Both projects state limits. Oska's `where the guarantees stop` list does the same job as Rattle's trusted base, with less detail.

## 3. What Oska should take from Rattle

Ordered by value per cost. Every item is a proposal; none is decided.

1. **Obligation list in the check report.** Rattle turns each overflow, division, shift, index and cast into an open goal. Oska could list the same sites per function in `oskac check --format=json`, next to `contracts` (ADR 0045), with a status: `runtime-checked` today, `proved` later. An agent then sees "this function can panic at these four places" before it runs. A `#[never_panics]`-style marker could fail the check when a site is not discharged by a contract or a literal bound. *Inference:* this is the cheapest step toward a prover, and it reuses the three statuses already reserved. I did not check whether Oska already reports panic sites; the docs I read do not mention it.
2. **A written trusted base and machine assumptions.** Rattle lists what it assumes and says none of it is checked at run time (no debugger, no `/proc` writes, resource limits, no seccomp filter, expected signals only). `docs/guide/threat-model.md` has the first half (where the guarantees stop); it does not mention `--harden` or fuzzing. Add the second: the same list for `oskac` and for a compiled program, including what `--harden` (ADR 0023) does and does not defend against, and what the build cache trusts. Cheap and read by agents.
3. **Fuzz and AI-audit the checker and the backend.** Rattle fuzzed its backend against the MIR interpreter and ran AI-driven audits that found many front-end bugs and no backend miscompilations (their words). The 2026-12-03 note lists fuzzing as not found for Oska. Oska already has the oracle: the interpreter. Differential fuzzing of generated programs on both backends, plus a checker fuzzer aimed at accepting what it should refuse, would test the two places the threat model names as the gate. This matters more than any new feature, because the whole security argument rests on the checker.
4. **Contract-weakness checks.** The Rattle skill tells the agent to break the body on purpose and confirm the build refuses it. The 2026-12-10 grill chose no mutation testing yet (ADR 0078). A narrow version is cheap: one mutation per function, run the contract tests, report contracts that survive as `weak`. Rattle's threat model also names a misleading-contract trap (a pattern binding a fresh variable instead of matching a constant). Oska's planned contract lints (G-06) should include that class.
5. **Print the trusted-binding list.** Rattle prints every foreign axiom. When Oska adds host bindings or WASM imports, the security manifest (ADR 0080) should list each one as "assumed, not checked", in the same report as authority.
6. **Open goals as holes.** Rattle prints, per open goal, the facts that hold at that point. Oska's diagnostics carry spans and fixes. *Inference:* when a prover arrives, copy this shape: one JSON record per unproved obligation with the known facts, so an agent fills or strengthens rather than guesses.
7. **Incremental and watch modes.** Rattle's goal is a sub-100 ms edit loop with `--incremental` and `--watch`. I did not find a watch mode in the Oska CLI docs I searched. The language server is built; an `oskac check --watch` that prints only changed diagnostics would help agents with no editor.
8. **Distrust caches in the threat model.** Rattle documents stale and forged caches that accepted false statements. Oska has a build cache (#279). State what a cache hit trusts, and require entries to be keyed by content and checker version.

Not worth taking now:

- **Dependent types and a full proof assistant.** The proofs are the cost: Rattle's own guide lists loop invariants, termination measures and induction lemmas by hand. ADR 0045 already chose to measure first and require the eval batch before a prover spec.
- **A verified backend.** ADR 0018 deferred this, and the differential suite plus fuzzing (item 3) may cover much of the benefit at lower cost (*Inference*).
- **Bazel.** Oska's single-binary, git-URL packages fit the offline, signed story better.

## 4. What important features Oska is missing

Everything here also appears in the earlier notes; this list ranks it against the Rattle comparison. Status was checked against the repo and the issue tracker on 2026-12-20, except where marked.

| Feature | Status | Why it matters for AI-first, secure-by-default |
|---|---|---|
| First eval batch (G-10, #217) | Not run; Adam runs it | Every claim that Oska helps agents rests on it. Rattle has demos, not an agent measurement either. |
| Signed policy and `--guard` | Building (#1307 and children) | Closes the hole where an agent widens its own authority. Rattle has no equivalent. |
| Static proof of contracts and panic-freedom | None; statuses reserved | The one area where Rattle is far ahead. Start with item 1 above. |
| Fuzzing of the checker, parser and backend | None (only a store file fuzzer) | Underwrites the checker-is-the-gate argument. |
| Termination and resource bounds | Step limit and `--max-memory` at run time; no static bound, no stack-depth guarantee found | Rattle lists the same gap as open. A run-time limit stops a runaway agent program, but a static bound lets a reviewer approve it. |
| Debugger, REPL | LSP built (#275 closed, `oskac lsp`); debugger and REPL none | Agents loop faster on live diagnostics. |
| Package fetch with authority diff | Offline lockfile done; fetch not built | Supply chain is the main route for a hostile dependency. |
| Runnable `std.proc` and `std.sql` | Specified (#661), not runnable | Four eval task classes cannot run for real without them. |
| FFI and host bindings | None, deliberate | Needed for real programs; Rattle's axiom list is the model for doing it safely. |
| Side channels | `constant_time_eq` on secrets only | Rattle lists constant-time properties as open too. |
| OS sandbox for the agent profile | Decided against for now (ADR 0080) | A checker bug then has no second layer. Revisit after fuzzing results. |
| Native threads | Linux done (#970 closed); macOS and Windows open (#971) | Speed, not security. Lower rank. |

## 5. Open questions and disclosures

- I read only part of Rattle: README, threat model, guide and one skill. I did not verify the performance claims (verified zlib about 1.5x libdeflate, 10x faster debug builds than Rust), the Mathlib or Riemann hypothesis claims, or whether the proofs hold. Treat them as the authors' statements.
- The README says the repository is not maintained and not accepting contributions. *Inference:* Rattle is a reference, not a dependency or a competitor.
- A search of `crates/` and `docs/guide/` found no panic-site report, no `--watch` flag and no checker or backend fuzzer. I did not search open issues for tickets on them.
- Which of the proposals deserve an ADR or spec is open. Item 1 would touch ADR 0045 (additive) and is the best first candidate; item 3 needs a spec of its own.
- The pages I fetched contained no instructions directed at me.

## Sources

- Rattle README: https://github.com/anthropics/rattle
- Rattle threat model: https://raw.githubusercontent.com/anthropics/rattle/main/rattle/docs/THREAT_MODEL.md
- Rattle language guide: https://raw.githubusercontent.com/anthropics/rattle/main/rattle/docs/GUIDE.md
- Rattle skill: https://raw.githubusercontent.com/anthropics/rattle/main/skills/rattle/SKILL.md
- Oska: `docs/guide/threat-model.md`, `docs/adr/0045-*.md`, `docs/adr/0018-*.md`, `docs/adr/0019-*.md`, `docs/adr/0078-*.md` to `0080-*.md`, [2026-11-ai-first-secure-by-default-language.md](2026-11-ai-first-secure-by-default-language.md).
