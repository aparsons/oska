# What is weak in the Assurance Conservation spec, and how should Oska build it?

- **Date:** 2027-01-01 (date of access for every link)
- **Snapshot:** Oska `main` at `e7774c1b`.
- **Input:** "Spec: Fast, high-assurance development through Assurance Conservation", a proposal Adam uploaded. It is not in the repository. Section numbers below (§) are its own.
- **Method:** the spec read in full against the code, the decision records and earlier notes; timings taken on a scratch copy (4 cores, x86_64 Linux); the logs of one green CI run on `main` ([53070124257](https://github.com/aparsons/oska/actions/runs/53070124257), at `26fde776`, shortly before the snapshot). Conclusions that no source states are marked *Inference*.

## Short answer

The spec is honest and careful, and its safety rules are right. Its order is wrong. It spends most of its text on a system for carrying proof from one revision to the next, and one short phase on the repeated work that fills the test suite today.

- **Most important:** Phase 1, remove repeated computation. One cause was found while writing this note: every native build parses and checks the runtime, `std.rt`, again. Checking it once per process made six sampled test files 9 to 19 times faster, with every test still run. The gain over all of `oska-run` is smaller, about a quarter (estimate below).
- **Second:** a way to measure whether the tests catch bugs (§8 Phase 0, the defect set), and a fuzzer that compares the interpreter with the native backend. The spec mentions fuzzing only as a possible extra (§9).
- **Least important:** `oska-assure` with its four commands, the evidence graph and the change manifest (§6.2, §6.4, Phase 4). Defer them until something cheaper has failed.

## What the measurements say

### One function is most of the time of a native build

`oska_native::compile` calls `oska_check::check_toolchain_rt()` on every build ([`crates/oska-native/src/lib.rs`](../../crates/oska-native/src/lib.rs)). That parses and checks `std.rt`, 13,484 lines, and the `std` modules it imports. The input is a constant of the toolchain, so the answer never changes within one `oskac`.

The shared test helper builds each program for the host and then for the four other targets ([`crates/oska-run/tests/common/native.rs`](../../crates/oska-run/tests/common/native.rs)). So one test program checks the runtime five times.

Time inside the helper, over 220 native comparisons in 11 test files:

| Step | Share |
|---|---|
| Compile for the four targets this machine cannot run | 71% |
| Compile for the host | 18% |
| Check the program and run it on the interpreter | 7% |
| Check the same program a second time, for the native build | 4% |
| Run the native executable | under 1% |

The 11 files are not a random sample: seven were picked as slow ones. In an instruction profile of one test that only builds and runs small programs, `check_toolchain_rt` was 95% of all instructions.

A scratch change of three lines keeps the checked runtime in a `OnceLock`. Wall time of whole test files, same machine, same tests, all passing:

| Test file | Before | After |
|---|---|---|
| `budget` (3 paired runs, median) | 10.1 s | 0.9 s |
| `base64url` (3 paired runs, median) | 10.4 s | 1.2 s |
| `native_arrays` (1 run, then 3) | 28.2 s | 1.5 s |
| `bytes_ops` (1 run, then 3) | 24.0 s | 1.4 s |
| `scopes` (1 run each) | 51.7 s | 2.9 s |
| `text_toolkit` (1 run each) | 37.2 s | 2.5 s |
| `store_schema` (1 run, then 3) | 29.9 s | 24.8 s |

**Over the whole crate the gain is about a quarter.** I ran 189 of the 216 `oska-run` test files with the fix and compared them with the same files in the CI log, adjusting for this machine being about 1.25 to 1.3 times faster. Two site files failed in the scratch copy because it was not a git repository; they are left out.

| Files | CI time, x86_64 | Estimated saving |
|---|---|---|
| Ordinary tests (98) | 1,005 s | about 70% |
| Site (9) | 214 s | about 30% |
| ACME and signing (8) | 607 s | about 5% |
| `std.store` (72) | 2,643 s | about 10% (from six files run both ways: 198 s to 179 s) |

*Inference:* together that is roughly 24% of these files' time.

### The store tests need a second fix

The store tests are the largest group: about 49 of 153 minutes of test time on x86_64 and 155 of 224 on musl. In profiles of two tests of `store_restore`, about 80% of the instructions checked Oska source, and only some 18% interpreted it. (Both profiles were cut off at a time limit, so the shares are rough.) Each test program imports `std.store`, and the checker reads that module and everything it imports again for each one.

A compiler setting helps while that is fixed. The root [`Cargo.toml`](../../Cargo.toml) builds five crates with some optimisation for tests, most at level 1, and leaves out `oska-syntax`, which holds the lexer and parser. With level 3 for `oska-run`, `oska-check`, `oska-native` and `oska-syntax`, on top of the first fix (one run each):

| Test file | Level 1 | Level 3 |
|---|---|---|
| `store_restore` | 45.7 s | 28.3 s |
| `store_hardening_checkpoint` | 55.3 s | 30.4 s |
| `acme_eab` | 20.6 s | 16.0 s |

The extra build time was not compared. Every CI shard compiles the workspace, so that must be measured before changing it.

**Limits.** This is a prototype, not a reviewed change. It does nothing for tests that start `oskac` as a new process for each build, and the tests of `oskac` were not timed. CI runners were not measured with it. The saving over the whole crate is an estimate across two machines, not a paired run.

### What CI costs now

The run above used 632 runner minutes over its 35 successful jobs and took 45 minutes. Test binaries alone ran for 9,184 s on x86_64, 8,879 s on arm64 and 13,469 s on musl, about 8.8 hours in total. The spec's figure of 96 minutes (§2) is one group of shards, averaged over two processors, so the whole costs over five times as much.

### How much could evidence be inherited by unchanged inputs?

Of the 669 non-merge commits since 2026-12-01, 229 (34%) changed the source of `oska-syntax` or `oska-check`. Every other crate that runs Oska programs depends on those two. 206 touched no crate file, 148 only files outside crate sources, mostly tests, and 86 only the source of other crates.

*Inference:* the sound rule that is easy (§6.5, rule 1: nothing it depends on changed) fails for the third of commits that matter most, unless dependencies are tracked inside a crate. The [CI review](2026-12-ci-review.md) reached the same view of a crate-level test selector.

## Shortcomings

Ranked by how much they would hurt.

1. **The central rule assumes the hard part.** §6.3 says `P(S0) AND Preserves(P, S0, S1, Δ) => P(S1)`. All the difficulty is in `Preserves`, and the spec names no property for which Oska could decide it cheaply. §11 admits such proofs can be as hard as full verification. Phase 4 then asks for "at least one supported property class" and does not pick it.
2. **The likely gain is in the wrong phase.** Phase 1 is a generic list ("measure duplicate parsing"). The measurement above took under an hour and points at one call. The spec's cure, a cache with identity-bound keys (ticket 2), is heavier than needed here: a constant computed once per process has no key to get wrong.
3. **It does not say how little running the tests costs.** The spec lists cross-target compilation as repeated work, without its share. In the sampled helper, 89% of the time compiles and under 1% runs the native executable. Inheriting the result of a native run would save almost nothing.
4. **The first proof pilot is a hard target.** Phase 2 picks capability attenuation in the implementation. Its fallback, arithmetic or instruction operands, is the better first choice.
   - Lean already proves `attenuation_never_widens` for the model ([`Authority.lean`](../../formal/lean/OskaFormal/Core/Authority.lean)).
   - The implementation is not one Rust function. It is spread over method signatures in `prelude.osk`, a table in [`attenuation.rs`](../../crates/oska-check/src/body/attenuation.rs), the interpreter's [`intrinsics.rs`](../../crates/oska-run/src/intrinsics.rs) and [`net.rs`](../../crates/oska-run/src/net.rs), system calls in `oska-sys`, and, for native programs, `std.rt`. The prelude and `std.rt` are written in Oska, which neither Kani nor Verus reads. A Rust proof could cover the interpreter's part only.
   - Kani lists data races as unsupported and many type features as partial ([feature support](https://raw.githubusercontent.com/model-checking/kani/main/docs/src/rust-feature-support.md)). It needs bounds on loops, and its tutorial warns that a proof up to size 10 says nothing about size 11 ([loop unwinding](https://raw.githubusercontent.com/model-checking/kani/main/docs/src/tutorial-loop-unwinding.md)).
   - Kani builds with its own beta toolchain ([pin](https://raw.githubusercontent.com/model-checking/kani/main/rust-toolchain.toml)) and Verus with 1.100.1 ([pin](https://raw.githubusercontent.com/verus-lang/verus/main/rust-toolchain.toml)). Oska pins 1.100.0. Verus says features "may be broken and/or missing" ([README](https://raw.githubusercontent.com/verus-lang/verus/main/README.md)).
5. **It overlooks what Oska already does.**
   - A checker of the compiler's own output runs in every build: [`constant_time.rs`](../../crates/oska-native/src/constant_time.rs) refuses code whose branches or addresses depend on a secret, within limits it states (a secret stored to memory and loaded back is not followed unless marked again). That is the spec's "certifying" pattern (§5.3), already in place.
   - The `cross-build` job hashes each corpus executable and compares the hashes between hosts ([`manifest.sh`](../../scripts/cross-build/manifest.sh)).
   - The [weakening guard](../adr/0078-authority-policy-is-signed-by-a-human-key-and-a-guard-reports-weakening.md) and its signed policy solve "an agent must not approve its own widening" for Oska programs. §6.4 invents a second mechanism.
   - Contracts have a [status vocabulary](../adr/0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md) (`proved`, `counterexample`, `runtime-checked`). §6.6 adds five more words for a similar idea.
6. **Fuzzing is an afterthought.** §9 allows extra fuzzing sweeps, and no phase or ticket builds one. §7 lists differential tests as leftover evidence. Nothing generates new programs, though the interpreter is a ready oracle. [The Rattle note](2026-12-rattle-comparison.md) found a fuzzer for the store only, and called fuzzing the checker and backend more important than any new feature.
7. **Upkeep is named as a risk and not budgeted.** Every claim, manifest and graph edge must be kept true by someone. A survey of verified software reports the seL4 reviewers' finding that verification "creates a powerful disincentive to changing the kernel" ([QED at Large, §7.2](https://arxiv.org/pdf/2003.06458)). Oska had 669 non-merge commits in a month. The spec says to reject unproductive pilots, but gives no number for "unproductive".
8. **The targets have no basis.** Under 5 minutes for a typical pull request (§9) compares with 45 minutes for the run above. The table does not say what must be true to reach it.
9. **The gate is undefined where it matters.** A claim registry can only block on claims someone wrote down. The spec does not say who decides that the list is complete, so a green report may hide a missing claim.
10. **Words clash.** In the [glossary](../../GLOSSARY.md) a capability is an unforgeable value that grants an effect. A "change capability" is a file that describes a diff. "Change scope" would do.

Smaller points: the test rule it wants to change ("test through the highest seam") lives in [`CODING_STANDARDS.md`](../../CODING_STANDARDS.md), and [merge policy](../agents/merge-policy.md) already sends any change that weakens a test to a human, so Phase 5 mostly restates existing rules. The idea of updating only affected evidence has prior work the spec does not cite: change impact on safety cases ([Jaradat et al.](https://arxiv.org/abs/1404.6846)) and the Evidential Tool Bus, which re-runs directly affected goals first and others only if their inputs changed ([Sorokin et al., §3.6](https://arxiv.org/pdf/2403.01918)). That paper also says its workflows must be written and validated by hand.

## What is good and should stay

- "Unresolved" blocks, and a timeout is not a pass (§5.2, §6.6).
- A past test supports only the case it ran (§6.3).
- No test is removed to meet a time budget (§1), and no row of §7 allows it.
- Evidence types are never added up into a score (§6.2).
- New checks run in shadow mode first (Phase 4).

## How to improve it

*Inference* throughout.

1. **Split it.** Make Phases 0 and 1 a small spec that can start now. Keep the rest as a research note until Phase 1 is done.
2. **Pick one preservation rule that is decidable: same bytes.** The backend's output depends only on the program and the target. If a pull request leaves every corpus executable identical, its effect on generated code for that corpus is nil, and a tool can show it. If three change, a reviewer sees which three. This extends `manifest.sh`, needs no claim registry, and helps review even if no test is ever skipped. It says nothing about programs outside the corpus or about the checker.
3. **Put the register allocation checker first.** The spec names it as one option for Phase 3 (§5.3); it should come before any proof pilot. [`regalloc.rs`](../../crates/oska-native/src/regalloc.rs) is 268 lines. A separate pass can recompute which values are live and refuse a build where two live values share a place. It uses no new tool, runs on every program users build, and fits beside `constant_time.rs`. It proves that allocation is sound, not that the program is right.
4. **Add a program fuzzer** that compares the interpreter, the native backend and, inside Oska Core, the Lean reference. Seeded and time-boxed at night; each failure becomes a fixed test.
5. **Make the defect set the first gate.** Inject bugs into the checker and backend and record which tests notice. Without it, no later claim that a cheaper check is as good can be tested. [cargo-mutants](https://raw.githubusercontent.com/sourcefrog/cargo-mutants/main/README.md) does this for Rust; try it as an outside tool on one crate.
6. **Reuse the words and controls Oska has:** contract status, weakening guard, signed policy, merge gate.
7. **Write a stop rule for each pilot,** such as: dropped if it costs more agent time in a month than the runner time it saves.

## How to build it

| Order | Work | Why now | Done when |
|---|---|---|---|
| 1 | Check `std.rt` once per process | Large measured gain, tiny change | Same test list and results; CI times before and after on all three Linux groups |
| 2 | Try optimisation level 3 and stop re-checking `std` modules for each test program | Aims at the store tests, the largest group | The ten slowest test files each have a named cause; build time is counted too |
| 3 | Cross-compile each test program on one CI job, not on x86_64, arm64 and musl | The result does not depend on the host, which `cross-build` checks daily | Only if step 1 leaves it costly. It weakens "a refusal fails on every host", so a person decides |
| 4 | Defect set for the checker and backend | Needed to judge everything after it | A table of defects and the tests that catch each |
| 5 | Register allocation checker | Real assurance in every build | A broken allocator is refused |
| 6 | Differential program fuzzer, nightly | Finds what nobody wrote a test for | It runs for two weeks and its finds are fixed or filed |
| 7 | "Which generated code changed" report on pull requests | The cheap form of Assurance Conservation | Reviewers use it |
| 8 | Decide whether a claim registry is still wanted | By then there is evidence | A yes or no, recorded in an ADR |

Steps 1 and 2 need no new policy, tool or file format. Step 3 and any workflow change need a human merge.

## Most and least important parts of the spec

| Part | Rank | Reason |
|---|---|---|
| Phase 1, redundant computation | **Highest** | Measured, large, and changes no assertion |
| §10 fail closed, §6.6 unresolved blocks | **Highest** | Stops speed work from eroding safety |
| Phase 0, defect set | High | The only honest test of "equal evidence" |
| Phase 3, certifying checks | High | Fits the backend; the pattern already exists |
| Phase 0, 10 paired repetitions | Medium | Right for small gains, needless for a tenfold one |
| Phase 2, Kani or Verus | Medium to low | Worth one time-boxed try on pure code, such as instruction encoders |
| §7 component table | Low | True but general; no row leads to a ticket |
| §9 latency targets | Low | Guesses until Phase 1 lands |
| §6.2 evidence records, §6.4 change manifest | Low | High upkeep, overlaps the guard and signed policy |
| Phase 4, `oska-assure` and its four commands | **Lowest** | Builds the frame before there is anything to put in it |

## Open

- The fixes were not run on CI, on arm64, on musl, or on the tests of `oskac`.
- The pages the spec cites for regression verification, certifying algorithms, CompCert and seL4 could not be opened from this environment, so its use of them is unchecked. The NIST page was not tried.
- Whether Kani or Verus accepts any Oska crate was not tested.
- How much agent time the Lean and TLA+ models take today is not recorded anywhere found. It would be the best predictor of what §6 costs.

## Sources

- Oska at `e7774c1b`: the files and records linked above. The logs of CI run 53070124257, at `26fde776`.
- Kani: [feature support](https://raw.githubusercontent.com/model-checking/kani/main/docs/src/rust-feature-support.md), [loop unwinding](https://raw.githubusercontent.com/model-checking/kani/main/docs/src/tutorial-loop-unwinding.md), [toolchain pin](https://raw.githubusercontent.com/model-checking/kani/main/rust-toolchain.toml).
- Verus: [README](https://raw.githubusercontent.com/verus-lang/verus/main/README.md), [toolchain pin](https://raw.githubusercontent.com/verus-lang/verus/main/rust-toolchain.toml).
- Ringer et al., [QED at Large](https://arxiv.org/pdf/2003.06458), section 7.2.
- Jaradat, Graydon and Bate, [An Approach to Maintaining Safety Case Evidence After A System Change](https://arxiv.org/abs/1404.6846) (abstract only).
- Sorokin et al., [Towards Continuous Assurance Case Creation for ADS with the Evidential Tool Bus](https://arxiv.org/pdf/2403.01918), sections 3.6 and 4.
- [cargo-mutants README](https://raw.githubusercontent.com/sourcefrog/cargo-mutants/main/README.md).
