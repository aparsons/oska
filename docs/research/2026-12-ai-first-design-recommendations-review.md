# Review of an outside list of eleven AI-first design recommendations

Accessed 2026-12-20. Adam pasted the list ("High-Impact Design Recommendations"). Nothing here is measured on Oska. Statements marked "Inference" are my reasoning. All facts about Oska come from the repository at `main` (4ba4d26).

## Summary

The list is mostly settled work. Most items are already decided in an ADR or spec, and the earlier roadmap review (ADRs 0078 to 0080, specs #1307 to #1309) took the same sources apart on 2026-12-10. Five points are new or conflict with a past decision.

1. **Typed approvals (item 5).** ADR 0079 deferred `Approval<Action>` and standing approvals. The list asks for `Proposal`, `Validated` and `Approved` states bound to one exact action, single use. This is the one new security idea with real weight.
2. **Refinement types (item 7).** No ADR, spec or design.md text mentions them. `Percentage = Int where ...` would be a new checker feature. Inference: the cheapest honest version is a type alias with a checked constructor and a runtime check, reported as `runtime-checked` (ADR 0045). A prover stays out.
3. **Information flow wider than text (item 4).** ADR 0029 flags text and bytes only. It also decided that `Int` and `Bool` results of inspecting classified text stay unclassified, and that implicit flows are out of scope. The list asks for the opposite on both. Reopening that is a decision, not a build task.
4. **A general affine rule (item 8).** ADR 0063 makes `Key` unique, and ADR 0082 says a Key is moved, never copied. The list wants the same rule for approvals, transactions and spending reservations. Inference: build it once for `Key`, then offer it as a user-visible `Unique` marker when a second use case (approvals) is real.
5. **Cross-language benchmarks (item 11).** The harness (`eval/`, `oska-eval`) runs Oska tasks only. Nothing runs the same tasks in Python, TypeScript, Go or Rust. That needs a task port, a grader per language, and Adam's own agent login (the 2026-11-30 decision stands: he runs the first batch).

## Item by item

| # | Recommendation | State in the repo |
|---|---|---|
| 1 | Deny by default | Done in design. `main` is the root of authority (ADR 0002), the signed policy and human-only key are decided (ADR 0078, spec #1307), and `--profile=agent` fails closed with default limits (ADR 0080, spec #1309). |
| 2 | Resource-aware capabilities | Done in design. File access is confined to a root (ADR 0008). Network access narrows to one host and port (`HostConnect`, ADR 0025). A broader kind in place of a narrower one is a widening and needs approval (GLOSSARY, Widening). Inference: path or host scope in an authority diff depends on what the report prints per grant. Verify before claiming it. |
| 3 | Safe types | Mostly decided. `std.validate` and the rule that a new `assume_trusted` is a widening are in ADR 0079 (spec #1308). The named types in the list (`EmailAddress`, `RelativePath`, `HtmlText`, `SqlIdentifier`, `HostName`, `CommandArgument`) are a good first list for that library. Check the list against spec #1308 before adding any. |
| 4 | Information flow | Partly decided, partly in conflict. See point 3 above. Sink ceilings, `Declassify` and the `std.llm` ceiling are in ADR 0029 (spec #770). |
| 5 | Proposal, Validated, Approved | New. See point 1. The trusted approver channel and per-action single-use approvals are the part of ADR 0079 that exists. |
| 6 | Compiler-assisted development | Partly. `oskac` has structured diagnostics with fixes, `todo()` (E0293) and a guarded `fix`. The language server is #275, the MCP tool server is G-15 in the 2026-11 note. New: the five `--json` queries (`context`, `obligations`, `effects`, `explain-type`, `verify`) and a "hole" diagnostic that lists the types and capabilities in scope. Inference: `effects` is the authority report under another name, and `verify` is `check --release` plus the guard. Only `context`, `obligations` and the hole diagnostic add information. |
| 7 | Verification | Contract ladder decided (ADR 0045, F-6 of the 2026-11 note: lints, property tests from contracts, mutation score, no prover). `old()` is #92. Refinement types are new. See point 2. |
| 8 | Affine types | See point 4. |
| 9 | Hardened execution | Decided to defer. ADR 0080 defers OS sandboxing and WASM as an isolated backend. The WASM backend exists with a refused capability set (ADR 0047). Core IR and the Lean model cover a small core (ADR 0018). A "unified verifiable typed IR" for every backend would be a new large item. |
| 10 | Record and replay | Decided (ADR 0080, spec #1309): encrypted traces above Public, per-task logs, interpreter first. New: `oskac test --from-trace`, which turns a trace into a regression test. Cheap once replay exists. |
| 11 | Evidence | The harness exists (#207). The first batch is Adam's step. The list's metrics (first-attempt compile, repair rounds, tokens, excess authority, policy violations, review time, cost) map to what the harness records, except human review time and cost per success. See point 5. |

## What I would do, in order

1. Run the first eval batch (G-10). Everything after it is ranked by results. This is the list's own "Immediate" item and Adam's 2026-11-30 choice.
2. Build the already-specced chain in order: #1307, #1308, #1309. They cover items 1, 2, 3 and 10.
3. Write one short ADR on typed approvals (item 5) after #1308 lands, so the approver channel exists first.
4. Spike the `context` and `obligations` queries (item 6) with the hole diagnostic, and measure repair rounds in the harness.
5. Leave refinement types, wider information flow and a general affine rule until the batch says contracts and flow checks help agents.

## Open questions for Adam

- Should typed approvals (item 5) get an ADR now, or wait for #1308?
- Is `Int` and `Bool` derived from classified text still unclassified (ADR 0029), or does the list's "propagate through calculations" win?
- Do you want a cross-language benchmark, and who runs it?
