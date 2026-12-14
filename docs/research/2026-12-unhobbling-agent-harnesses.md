# Unhobbling agent harnesses, and what it means for Oska

Accessed 2026-12-14. Statements marked "Inference" are my reasoning, not a source's. Nothing here is measured on Oska.

## Source

[Unhobbling agent harnesses](https://claude.dev/blog/unhobbling-agent-harnesses/), Lance Martin, claude.dev Blog, 2026-12-08. Adam saved the page and uploaded it; the session cannot reach `claude.dev` itself. Two earlier Anthropic posts say the same thing about specific harnesses: [Scaling Managed Agents](https://www.anthropic.com/engineering/managed-agents) (2026-04-08) and [Harness design for long-running application development](https://www.anthropic.com/engineering/harness-design-long-running-apps) (2026-03-24).

## What the article says

A harness adds structure to patch model limits. As Claude improves, some of that structure costs money and gives nothing back, so the best amount of structure shifts from model to model. The article lists anti-patterns, each with the Claude behaviour that made it unnecessary:

- **Verification rituals** ("double-check your work"). Models from Opus 5 on check unprompted. A ritual to look an order up again raised cost about 23% with no accuracy gain.
- **Redundant review.** A reviewer on every tool call raised cost about 89% with no accuracy gain. Move the evaluator to one check on finished work.
- **Reasoning scaffolds** (think-out-loud tags, think tools). Built-in interleaved thinking replaced them.
- **Fixed process guidance.** Claude Code removed over 80% of its system prompt for Opus 5 and Fable 5 with no measurable loss. Rules decided in advance (never comment) lose to judgment (match the surrounding code).
- **Narrow tools.** Prefer general tools with simple interfaces (shell, SQL). Keep narrow tools that enforce a boundary.
- **Mis-calibrated sub-agents.** Mandatory delegation raised cost about 55%. Fixed specialist roles often lose to one agent with skills.
- **Hidden or undersized resource signals.** A 6,000-token budget with a countdown made Claude stop and write unread hand-off notes (41% of late-shift tickets resolved, against 100% at 40,000). Show real time and token limits; keep hard limits as backstops.
- **Boosters** (IMPORTANT, MUST, CRITICAL). Now an uncalibrated effort signal. Use the effort setting.

Guidance to keep: run checks on finished work against clear completion criteria and send specific failures back with limited retries; give the goal, the reasons and completion criteria; keep rules that say when and why; keep required approvals. The article names `/doctor prompt-audit` (CLAUDE.md and skills), `/claude-api prompt-audit` and `/claude-api harness-audit`, and suggests a tool for unattended runs to report problems with the task or environment.

Caveats the article states: the numbers come from a toy support-desk benchmark with patterns planted by the authors ("illustrative"), and the guidance "may not apply to every harness". Test with evals before and after.

## Where Oska's harness already follows it

- **No boosters.** A search of `CLAUDE.md`, `docs/agents/` and `.claude/skills/` finds no IMPORTANT, MUST, CRITICAL, NEVER or ALWAYS. `writing-for-agents` says to use positive instructions, completion checks and pruning, which is the article's guidance in other words.
- **No reasoning scaffolds, no "double-check" rituals** (search found none).
- **Review at the end, not per step.** `diff-review` runs on a finished ticket or branch, not on each action.
- **Narrow tools that enforce a boundary stay.** The kill guard, the pre-push hook, the merge-policy exceptions and the capability model are boundaries. The article says to keep these.
- **Hard limits are backstops, with a reason.** `check.sh` timeouts and build slots protect a shared machine.

## What to test (Inference)

1. **Two reviews of the same code.** `implement-spec` runs `diff-review` on each ticket and again on the whole branch (`.claude/skills/implement-spec/SKILL.md`, steps 5 and 8). Test the whole-branch review alone, against the cost of both. This is milder than the article's per-tool-call reviewer, so the gain may be small.
2. **Fixed subagent roles and mandated delegation.** `implement-spec` defines Implementer and Merger subagents, and `diff-review` requires one subagent per axis. Separate review contexts have a reason (`writing-for-agents`: split across a real context boundary when an agent rushes). A Merger subagent for one git merge has a weaker case. Test the Merger role, and a single reviewer, on a few tickets.
3. **Evaluation limits.** All 16 eval tasks use one `turn_limit` of 40 and one 900-second timeout (`eval/tasks/*/task.json`). The article's budget result says an undersized limit lowers scores without showing why. When the first batch runs, count runs that ended at the limit and check whether the prompt shows the agent its limit.
4. **Models.** The article's measurements are on Opus 5 and Fable 5 models. Oska's default is Sonnet 5.5, with Haiku 5.5 on light threads. Whether a ritual or fixed rule is dead weight there is unmeasured, so test per model before removing anything.
5. **Wait rules.** The implementer rules about waiting on a file and reporting once came from agents re-reporting while a check ran (`docs/wiki/problem-agent-repeat-handbacks.md`). Test whether they still do, and whether a visible elapsed-time signal (the article's "no sense of time") does the same job.

## Proposals

1. **Run the audits.** Run `/doctor prompt-audit` over `CLAUDE.md`, `docs/agents/` and the skills, and compare its findings with this list. I have not run it.
2. **Add a problem-report channel.** The article suggests unattended runs get a way to report task or environment problems. Oska's factory records problems in `docs/wiki/problem-*.md`, written by the coordinator after the fact. Add a short "Harness problems" line to the implementer's final report, and a matching field in the eval `analyse` step, so a missing file or a failing tool shows up where the owner reads it.
3. **Date each rule's reason.** In `docs/agents/skills.md`, ask that a rule written for a model failure names the failure and the model. Staleness is then visible at the next model release.
4. **Eval variants.** Run the first batch with and without `--setup` (the published `AGENTS.md` and `CLAUDE.md` templates) to see whether that scaffolding still matters.

## How it applies to Oska the product

- **General tools over narrow ones.** The article's FLT team did better with a SQL database than with a messaging tool. The 2026-11-19 code-mode plan gives agents one general tool, a snippet verifier (`oskac check -` and `run -`), not many narrow ones. This matches. Keep the authority model as the boundary.
- **Resource signals.** ADR 0021 defines the step limit and `--max-memory` exists. I did not check whether a run stopped by a limit tells the agent the limit and the value reached. If it does not, that is a cheap diagnostic improvement.
- **Recorded traces.** Record and replay (ADR 0080) keeps a durable log outside any one harness, which is what the Managed Agents post argues for. It would also let a team replay an old run against a new model.
- **Eval gates.** The code-mode gate (go only if eval says so) is the article's "run evals before and after" in advance.
