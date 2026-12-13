# Unhobbling agent harnesses, and what it means for Oska

Accessed 2026-12-13. Statements marked "Inference" are my reasoning, not a source's.

## Source limits

The requested page, `https://claude.dev/blog/unhobbling-agent-harnesses/`, could not be read. `claude.dev` does not resolve from the research session (host not allowed), and `claude.com/blog/unhobbling-agent-harnesses` returns 404. A search found only a secondary write-up, "Unhobbling Claude" on startuphub.ai, which also could not be fetched. So this note uses two Anthropic engineering posts that make the same argument, and it does not summarise the requested article. Read the article itself before treating this note as a reply to it.

- [Scaling Managed Agents: Decoupling the brain from the hands](https://www.anthropic.com/engineering/managed-agents) (2026-04-08).
- [Harness design for long-running application development](https://www.anthropic.com/engineering/harness-design-long-running-apps) (2026-03-24, Prithvi Rajasekaran).

## What the sources say

- A harness encodes assumptions about what the model cannot do alone. Those assumptions go stale as models improve, so test them again at each model release.
- Example: Sonnet 4.5 wrapped up early as its context filled ("context anxiety"). Both posts added context resets. On Opus 4.5 the behaviour was gone and the resets were dead weight.
- With Opus 4.6 the author removed the sprint construct, kept the planner (without it the generator under-scoped), and moved the evaluator to one pass at the end. The evaluator pays for itself only on work at the edge of what the model does reliably.
- The method: read traces, then remove components one at a time and see which are load-bearing.
- A separate evaluator, tuned to be strict, beats self-review. Models praise their own work.
- Keep state in a durable log outside the harness, keep interfaces stable so parts can be swapped, keep credentials out of the sandbox where generated code runs.
- Cost is real: one run went from $9 and 20 minutes alone to $200 and 6 hours with the full harness.

## How it applies to Oska development (the factory)

What Oska already has that matches:

- Memory lives outside runs (tracker, git host, orchestrator), and runs are disposable. This is the "session outside the harness" shape (`.claude/skills/software-factory/SKILL.md`).
- A separate reviewer: `diff-review` runs Standards and Spec in separate subagents. Hidden checks in `eval/` and CI's full check are hard thresholds the generator cannot argue with.
- Specs and tickets with acceptance criteria play the role of the sprint contract.

What looks like scaffolding for older limits, to test again (Inference; none of it is measured):

1. **Prose rules in `docs/agents/implementer.md`.** The shell habits (no heredocs, no compound git commands, no `eval` in a command line) exist because the permission check refuses those shapes. That is a tool limit, not a model limit, so it stays. The "report once, no progress reports" and "wait on a file, not on `pgrep`" rules came from agents re-reporting while waiting (`docs/wiki/problem-agent-repeat-handbacks.md`). Test whether Sonnet 5.5 still does that. If not, shorten the rules.
2. **Skill count and size.** `.claude/skills/` has 36 skills and about 224 KB of `SKILL.md` text. Each model release, run a sample of tickets with a skill removed and compare. Remove a skill that changes nothing.
3. **Fast tier and pass stamp.** These answer machine cost, not model weakness. They stay.
4. **Model per task.** The default is Sonnet 5.5, light threads on Haiku 5.5. Each new model is a reason to rerun the choice on two or three representative tickets: merged without rework, CI minutes, cost.
5. **Context anxiety.** Nothing in the repo records whether current models still end work early near the context limit. A search of recent thread transcripts for early wrap-ups would settle it cheaply.

Suggested routine: a short "harness review" ticket at each new model, listing every rule and skill, the failure it was added for (link the issue or wiki entry), and the result of one ablation. Rules that came from a model failure get a date, so staleness is visible. That is a small change to `docs/agents/skills.md`.

## How it applies to Oska the product

Oska's guardrails for agents are also a harness, and the same test applies.

- **Evaluation is the ablation tool.** `crates/oska-eval` already runs the same tasks in variants (`--setup` adds the published `AGENTS.md` and `CLAUDE.md` templates). Run "with setup, without setup" on each model generation. If a newer model matches the scores without the templates, shrink them. No batch has run yet (`docs/evaluation.md`), so this waits on the first batch.
- **The code-mode gate is the right shape.** The 2026-11-19 plan gates host bindings and the WASM runtime on eval results, not on belief. Keep it.
- **Machine fixes and strict refusals** (Markdown fences refused, `--guard`, fail-closed `--profile=agent`) are guardrails against model mistakes, but they are also security controls. Judge them on security terms; use eval only to see whether they cost the model anything.
- **Record and replay (ADR 0080) matches the durable session log.** If the trace format stays independent of any one harness, it also lets a team replay old runs against a new model. Keep the trace interface stable and small.
- **Credentials out of the sandbox** is the authority model already: capabilities, signed policy (ADR 0078), trusted approver (ADR 0079). The post's vault-behind-a-proxy design is the same idea one level up. `std.mcp` should keep secrets in the embedder, not in the program.

## Recommendation

1. Add the harness review routine above to `docs/agents/skills.md`, and run the first one now against the Sonnet 5.5 default (small, mostly reading).
2. Run the first eval batch with and without `--setup` as one of its variants, so the result also says how much of Oska's agent scaffolding is load-bearing.
3. Do not remove anything on this note's say. Every item is a test to run first.
