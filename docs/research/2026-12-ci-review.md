# Review Oska's CI process and recommend improvements for speed, cost, reliability, security and developer and agent experience

Date of access: 2026-12-05

Scope: `.github/workflows/*.yml` (12 files), `scripts/check.sh`, `scripts/expected-workflows/`, `scripts/workflow-guard/`, `.githooks/pre-push`, `docs/agents/merge-policy.md`, at `main` commit e424be7. Earlier notes already cover shard balance, the macOS arm64 single shard, `check.sh` step order, debug info, nextest and parallel test binaries: [check.sh speed](2026-11-check-sh-speed.md), [bottlenecks](2026-11-bottlenecks-dev-test-release.md), [development throughput](2026-11-development-throughput.md). This note does not repeat their findings; where one is still open it says so.

Method. Data from `gh api` REST only: `repos/aparsons/oska/actions/workflows/ci.yml/runs` (last 50 runs on `main`, last 100 `pull_request` runs, 2026-11-27 to 2026-12-05) and `actions/runs/{id}/jobs` for the 10 latest successful `main` runs (47469183840, 47443527314, 47432326018, 46804042763, 46680799302, 46495850529, 46495065346, 46485298673, 46471483042, 46456438253), 5 failed `main` runs, 3 successful and 3 failed PR runs; the logs of two jobs. Queue wait = job `started_at` minus `created_at`. Not readable through this proxy: the Actions cache list and usage, Actions permissions settings, environments (HTTP 403). Statements marked **Inference:** are my reasoning, not data. Samples are small (n=10 per job on `main`, n=3 on PRs); the shard layout changed during the window (older runs have a single `musl (rest)`), so shard medians for `rest-3` and `acme` are n=3 to 4.

## Summary: top 5 recommendations, ranked by gain over effort

1. **Make `main` unable to go red unnoticed: require CI on `main` (ruleset with required checks and "up to date" branches).** `main` has no branch protection (REST: "Branch not protected"; the only ruleset is "Release tags"). A compile error (`missing field seed`, `test_report`) failed `lint` on four consecutive `main` pushes from 2026-12-03 20:06 to at least 2026-12-04 02:55 (runs 47192354413, 47255247121). Needs Adam (repository settings).
2. **Raise the `rest-1` and macOS timeouts, or cut the work under them.** `rest-1` was cancelled at its 30-minute limit in 5 of the 15 non-green `main` runs inspected (3 of 8 cancelled runs, 2 failed runs), e.g. hitting `timeout-minutes: 30` (run 47432006347, job 145387424759: 28 minutes in `check.sh` after a 104 s cache restore, killed while running `wasm_runtime`), and and the macOS `rest` job was cancelled at its 60-minute limit in three runs. Edit to `ci.yml`: needs Adam's merge.
3. **Stop making the macOS jobs the critical path on `main`: queue median 54 minutes, max 8.7 hours.** macOS jobs wait a median of 1,350 to 3,260 s for a runner and then run 880 to 2,400 s; the run's last job was a macOS job in 9 of 10 successful `main` runs. Move cross-build's two macOS jobs and the confinement macOS jobs off the push-to-`main` fan-out, or run macOS on a schedule, and do not let the merge gate wait for them. Needs Adam.
4. **Shrink the 4.5 GB cache.** Every Linux x86_64 `tests` job downloads 4,532 MB and unpacks it for 69 to 78 s (median), 104 s in run 47432006347. **Inference:** two Linux entries of that size plus two macOS entries are near the 10 GB limit, so eviction may be thrashing (the cache list was not readable). Measure, then prune `target` (drop `target/debug/incremental`, `deps` of test binaries) before saving. Needs Adam.
5. **Move the `expected-workflows` merge gate to REST and make it block.** `scripts/expected-workflows/check.sh` still calls `gh pr view`, `gh pr diff` and `gh pr checks`, which use GraphQL; the earlier note found cloud sessions cannot run it. Fix is in `scripts/` (not a guarded directory), so an agent can do it.

## Current state (measured)

### Workflows

| Workflow | Triggers | Jobs per run | Notes |
| --- | --- | --- | --- |
| `ci.yml` | push (`main`, `spec/**`, `ticket/**`, `review-fixes-*`), `pull_request`, dispatch | 28 to 38 | 17 `test` (3 groups + 7 shards x 2 CPUs), 9 `musl`, `wasm`, `changes`; macOS (4) and cross-build (5) only on `main`, `spec/**`, dispatch |
| `windows.yml` | push `main`, `spec/**` with paths; dispatch | 4 shards | no cargo cache; no `pull_request` trigger |
| `confinement.yml` | push, PR with paths | 2, or 5 on `main` | `cargo test -p oska-sys -p oska-run`, no cache, 60 min timeout |
| `release.yml` | tags `v*`, and **`pull_request` on `crates/**`, `Cargo.toml`, `Cargo.lock`, release scripts** | 7 builds + 6 | the PR path builds 7 platforms in the `dist` profile plus a signing dry run |
| `coverage.yml` | push `main`, dispatch | plan + shards + report | installs Lean and TLC in each shard; artifacts 90 days |
| `pages.yml` | push `main`, `workflow_run` after Coverage, dispatch | 3 | builds `oskac --release` with no cache on every `main` push; also triggered a second time by Coverage |
| `installers`, `bench`, `step-ca`, `scorecard`, `rust-stable`, `resign-index` | path filters, schedules or dispatch | small | `bench` runs 5 OSes only when its own files change |

All 12 files have `permissions: contents: read` at the top (`scorecard.yml` uses `{}`); jobs raise it only where needed (`attest`: `id-token`, `attestations`; `publish`: `contents: write`, `packages: write`). Every job has `timeout-minutes`. Every action is pinned to a 40-character SHA with a version comment, and `scripts/workflow-guard/allowlist.sh` refuses any action except `actions/*`, `dtolnay/rust-toolchain`, `ossf/scorecard-action` and `github/codeql-action/upload-sarif`. Secrets: only `RELEASE_SIGNING_KEY`, used in `release.yml:sign` and `resign-index.yml:sign` under `environment: release`, plus `GITHUB_TOKEN`. No `pull_request_target`. Runners are hosted only; none self-hosted. `concurrency` cancels superseded PR runs and never cancels a push run (`ci.yml`).

### CI timing (REST, `ci.yml`)

| Quantity | Value | Source |
| --- | --- | --- |
| `main` runs, last 50 | 36 success, 8 cancelled, 5 failure, 1 running (72 %, 16 %, 10 %) | `workflows/ci.yml/runs?branch=main` |
| PR runs, last 100 | 79 success, 17 cancelled, 3 failure (all `claude/*` branches), 1 queued | `runs?event=pull_request` |
| Re-run attempts | 3 of 100 PR runs and 0 of 50 `main` runs have `run_attempt` 2 | same |
| Created-to-last-job wall time, 10 successful `main` runs | median about 5,460 s (91 min); min 2,805, max 33,632 | `runs/{id}/jobs`, 10 runs above |
| Same, PR runs that run the full Linux set (47476148076, 47464863161, 47451741882) | 1,474, 2,531, 3,288 s | jobs lists |
| PRs from `spec/*` and `ticket/*` | run only `changes` and skip the rest (7 jobs, 7 to 605 s); the push run is the check | runs 47485844879, 47473091871 |
| Runner minutes of one `main` run | Linux 204 to 329 min, macOS 101 to 148 min, Windows 4 to 7 min | job `started_at`/`completed_at` |

Median job duration (successful `main` runs) and median queue wait:

| Job | Duration s | Queue s | Job | Duration s | Queue s |
| --- | --- | --- | --- | --- | --- |
| macOS Intel `rest` | 2,392 | 1,938 | `test` x64 `rest-1` | 1,194 | 2 |
| macOS arm64 `all` | 2,200 | 3,256 | `test` arm64 `rest-1` | 1,239 | 5 |
| `musl (rest)` (old layout, n=8) | 1,568 | 320 | `test` x64 `native-1` | 716 | 2 |
| macOS Intel `native-1` | 1,202 | 1,350 | `test` x64 `site` | 450 | 2 |
| `musl (sites-2)` | 824 | 121 | `lint` / `formal` / `scripts` | 197 / 182 / 172 | 2 |
| cross-build (macOS, each) | 252 to 419 | 2,364 to 2,584 | `wasm` | 88 | 323 |

Worst queue waits: macOS jobs up to 31,468 s (run 46804042763), Linux jobs up to about 2,400 s in the same window. Linux jobs on `test` start within 2 to 5 s in the median, so the queue is specific to the `musl`, `wasm` and macOS jobs and to some runs. Step medians for x64 `rest-1`: cache restore 69 s, `check.sh` 1,094 s, cache save 40 s (n=10). The restore is 4,532 MB (log of job 145387424759).

### Failures, cancellations, flakes

- **Failures on `main` (5 of 49 completed) are real, not flakes.** In every case the same job failed on the same code across architectures: `lint` plus `rest-1` plus `musl rest` together (47255247121, 47192354413), so these are merge-skew breakages, not nondeterminism. The `lint` failure was `error[E0063]: missing field seed in initializer of oska_run::TestResult` in `test_report`, which `main` carried across at least two pushes, about 6 hours (logs of the lint jobs of those two runs). The fifth (46498327405) failed in `scripts/formal/install.sh` on one job, which is a download failure and the only infrastructure failure seen.
- **Cancellations on `main` (8) are timeouts, not people.** The cancelled jobs ended 1,815 s after start (`rest-1`, 30-minute limit, runs 47432006347, 47272775771, 47170877019, 46736851760, 46808172878) or 3,600 s (macOS `rest`, 60-minute limit, runs 47284284135, 47272775771, 47170877019). Median `rest-1` is 1,194 s, max successful 1,521 s, so the 1,800 s limit is 18 % above the largest success; a slow runner or cold cache tips it.
- **Flakes.** `run_attempt` is 1 on 50 of 50 `main` runs; the 3 PR re-runs all succeeded. **Inference:** reruns are rare, so either flakes are rare or agents fix the cause and push again. I did not find a flaky test in this window.
- **PR failures (3) all hit `rest-1`**, in 2 of them with `musl rest` and `lint` too: again real.

## Findings by theme

### Speed

- **On `main`, the macOS queue sets the time, not the tests.** Of 10 successful runs, the last job was macOS in 9 (the tenth, 46485298673, ended on `cross-build-compare`, which also waits for macOS). A Free plan allows 5 concurrent macOS jobs ([Actions limits](https://docs.github.com/en/actions/reference/limits)); one `main` push asks for 4 `macos` + 2 macOS `cross-build` jobs, and `confinement.yml` adds 2 more, so a second push queues behind the first. **Inference:** queue wait comes from the 5-job macOS cap, which no number of shards can fix; fewer macOS jobs per run would.
- **The Linux cap is not obviously 20.** The limits page gives 20 concurrent jobs for Free ([limits](https://docs.github.com/en/actions/reference/limits)), but up to 29 Linux jobs of one run were running at once by timestamps (run 47443527314), so the plan or limit is different, or runners are lent. I could not read the plan. The `musl` and `wasm` queue (median 120 to 625 s) suggests contention anyway.
- **Cache restore is 7 % of a Linux job and the cache is big.** 4.5 GB moved per job; 17 `test` + 4 macOS jobs restore on every run. GitHub restores the most recent matching cache and reads any cache of the base branch ([dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)). **Inference:** a smaller `target` (no debug info, no `incremental`, fewer test binaries) would cut restore, save and extract time and the thrash risk; [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) say `dev` has `debug = true` by default. The earlier note already proposed `CARGO_PROFILE_DEV_DEBUG=0` for speed; this adds the cache-size reason. Still not A/B timed.
- **`musl` is the second-largest Linux cost.** 9 shards, each building `oskac` in `dist` (about 55 to 60 s, `cargo build --profile dist`) with no cache; 9 builds per run. **Inference:** one build job that uploads the binary as an artifact, with shards downloading it, would remove 8 builds (about 8 minutes of runner time) at the cost of artifact upload, but tests rebuild test binaries too, so the saving is bounded by about 55 s per shard.
- **`pages.yml` and `coverage.yml` both run on every `main` push**, and `pages` runs again after Coverage (`workflow_run`). **Inference:** two Pages builds per push; check the `concurrency: pages` group, which does not cancel the earlier one.
- **`release.yml` builds 7 platforms on every PR touching `crates/**`.** That is the `dist` profile with `-p oskac` on a Linux, Mac and Windows matrix (timeout 20 min) for each push to a PR branch (cancelled by newer pushes). I did not measure its time (not part of the data window). It duplicates the compile that `ci.yml` and `cross-build` already do. **Inference:** a path filter to `Cargo.toml`, `Cargo.lock`, `scripts/release/**` and the workflow, dropping `crates/**`, would keep the release dry run for packaging changes and cut a 7-job matrix per crates PR; the risk is a build-profile break found only at tag time.
- **Windows and confinement have no cache and no sharing with `ci.yml`.** **Inference:** minor; they are off the PR path.
- Open from earlier notes: macOS arm64 is still one `all` shard (2,200 s median) while Intel is three; `rest-1` is still the slowest Linux shard (1,194 to 1,239 s against 450 to 716 s for the others).

### Cost

- **Hosted standard runners are free for this public repository**, so the money cost is nil; larger runners are billed even for public repos and macOS 3 or 4 core is $0.062 a minute where billed ([Actions billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions)). **Inference:** the real costs are queue time, agent turns waiting, and the 10 GB cache limit. One `main` run consumes 204 to 329 Linux minutes and 101 to 148 macOS minutes; at the per-minute list prices that is about $1.2 to $2.0 Linux and $6 to $9 macOS (arithmetic from the billing page's rates, for scale only; nothing is billed here).
- **Wasted work.** The `main` push run does a full Linux + macOS run for each merged PR, 36 successful and 13 not (cancelled or failed). A cancelled macOS `rest` job burned 60 minutes (47284284135).
- **Artifacts.** `coverage` keeps 90 days, others 5 or 7; the Free plan has 500 MB of artifact storage ([limits](https://docs.github.com/en/actions/reference/limits)). Not measured; cross-build manifests are small.
- Merge queue is not an option here: it is "available in any public repository owned by an organization" ([merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)), and the repository owner is a User (REST `owner.type`). Moving the repository into an organization would unlock it; that is a one-way decision for Adam.

### Reliability and flakes

- Real failures reach `main` because PRs merge without being up to date and nothing requires CI. The merge policy says "Spec branches never have required checks" and tells agents not to use `--auto` for that reason. An agent-side substitute is already half there: `gh pr update-branch` is used by the refresh job. **Inference:** the cheap fix is a rule in `merge-policy.md` condition 7: the head commit must contain current `main` (merge `main` and re-run before merging), and a ruleset that requires the `test`, `musl` and `lint` checks and strict up-to-date on `main` gives the guard in settings.
- **Timeouts are the largest source of red or cancelled runs** (8 of 49 completed `main` runs). `timeout-minutes` is a good guard, but its margin on `rest-1` is thin and the cancel leaves no result, so the next push gets no signal either. **Inference:** raise to 45 and print the slowest test binaries; or split `rest-1` (earlier note, fix 2).
- **Installer downloads can fail a job** (46498327405: `scripts/formal/install.sh` in `rest-2`, 77 s). The script checks a pinned checksum; a retry in the script, or cache of the Lean and TLC archives, would remove that class. **Inference:** one occurrence in 49 runs.
- **Node 20 actions.** The logs warn that `actions/checkout` and `actions/cache` target Node.js 20 and are forced to Node 24. Runners use Node 24 by default from 2026-06-16 and Node 20 is removed on 2026-09-23 ([GitHub changelog](https://github.blog/changelog/2025-09-19-deprecation-of-node-20-on-github-actions-runners/)), a date that has passed. **Inference:** it works today only because runners force it; moving the pinned SHAs to the current Node 24 releases is overdue, and the SHA guard means each bump is a reviewed PR for Adam anyway.
- `cross-build-compare` and the macOS jobs gate nothing on a PR (they are skipped for PR runs) and the merge policy treats "skipped" as pass for them only when `docs_only` is true. For `spec/**` PRs, `test` and `musl` are skipped too, so the check is the earlier push run (`ci.yml` header). **Inference:** correct as designed, but it relies on the agent finding the right run for the head SHA; `expected-workflows` does not look at it (below).

### Security

What is good: least-privilege `permissions`, SHA-pinned actions with an allowlist guard, no `pull_request_target`, a `release` environment around the signing key, `persist-credentials: false` on jobs that publish, build provenance for the binaries and `SHA256SUMS` verified in the workflow with `gh attestation verify --signer-workflow --source-ref --deny-self-hosted-runners`, no self-hosted runners (GitHub says they "should almost never be used for public repositories", [secure use](https://docs.github.com/en/actions/reference/security/secure-use)). Scorecard runs weekly.

Gaps:

- **No automated action updates.** There is no `.github/dependabot.yml`. GitHub's guidance is to use Dependabot version updates for pinned actions, which supports SHA pins with a version comment ([secure use](https://docs.github.com/en/actions/reference/security/secure-use)). The allowlist guard needs the new SHA to remain on the same four actions, so Dependabot PRs would pass it. They change `.github/workflows/`, so they are human merges under the merge policy. This is how the Node 20 drift happened.
- **`main` has no protection; tags do** (ruleset "Release tags"). A force push or a direct push to `main` by anyone with write access is not blocked. The only writer is the owner and agent tokens; **Inference:** a ruleset forbidding force pushes and deletion costs nothing.
- **`claude.ai/install.sh` is piped to bash in the `lint` job** at a pinned version (`ci.yml`), without a checksum; the Lean and TLC installs verify checksums. **Inference:** the version pin limits the change but a changed server response is still run as code with `contents: read` only; low risk, and a checksum would match the rest of the repo.
- **Build provenance covers the release only**; the SBOM check, attestation and signing sequence is thorough. The SLSA level claimed by attestations alone is Build L2; L3 needs a reusable workflow ([artifact attestations](https://docs.github.com/en/actions/concepts/security/artifact-attestations)). Not a gap unless L3 is a goal.
- **Whole-repo defaults not readable here** (`actions/permissions` returned 403): whether the default `GITHUB_TOKEN` is read-only, and whether fork PR workflows need approval, are unverified. Workflow-level `permissions` make the first moot for these files.
- Comments in `ci.yml` and the merge policy treat `release.yml` as guarded: good. `release.yml`'s PR path runs the signing dry run with a throwaway key only.

### Agent and human gates

- **The merge gate is not a hard gate.** `merge-policy.md` conditions 2 and 3 rely on `scripts/expected-workflows/check.sh`, which reads checks with `gh pr checks` (GraphQL). Earlier notes recorded that the gate "can't run" in cloud and was done by hand; the script is unchanged. It also matches workflows by name only, not by conclusion, and does not know the `changes`-job skip rules or that `spec/**` PR runs skip `test` (a green `Confinement` or `CI` row for a spec PR is the 7-job `changes` run). **Inference:** a REST rewrite that reads `commits/{sha}/check-runs`, requires the conclusions the policy lists, and treats skip as pass only for the three `changes`-gated jobs, would turn the policy text into code.
- **`gh pr merge --match-head-commit` is pinned to a SHA, which is right**; but nothing checks that the SHA is contained in an up-to-date base. Together with unprotected `main`, a merge of a PR that was green against an older `main` produced the six-hour red (Security and Reliability above).
- **Exceptions send every workflow change to Adam** (the policy's first exclusion). That is correct for `.github/workflows/`; it also means each item in the table below that edits `ci.yml` waits for him, with the 15 to 19 h wait the earlier note measured. Bundle them in one PR with a measured before and after.
- **Pre-push**: `ticket/**` pushes run `--fast` (CI runs the full check); other pushes run the full check or accept a pass stamp. This is sound. The cost is that a spec or main push locally takes the whole `check.sh`; the group runner is concurrent (`OSKA_CHECK_JOBS`) since PR #877.
- **Developer feedback time.** A `claude/*` PR gets all 28 Linux jobs and takes 25 to 55 minutes wall in the three samples; a `spec/*` PR takes 2 to 5 minutes because it reuses the push run. **Inference:** `claude/*` branches (the cloud-session default) pay the full price twice if they are later pushed to `spec/`; routing cloud PRs through the skip rule is already possible by branch name.

### Observability

- No per-job timing summary: `$GITHUB_STEP_SUMMARY` is used only in `bench` and `coverage`. **Inference:** `check.sh` has a per-step timer since PR #877; print its slowest-steps table and the 10 slowest test binaries into the summary so the data in this note does not need to be collected by hand through the API.
- No alert when `main` is red: the 6-hour compile error went unnoticed until agents tripped on it (**Inference**, from the repeat across four pushes). A tiny `workflow_run` job that opens or updates one issue labelled `needs-triage` when CI fails on `main`, and closes it when green, would do (needs `issues: write`, as `rust-stable.yml` already has).
- Queue time is invisible in the UI summary; the REST fields `created_at` and `started_at` give it. A weekly scheduled job could post median duration, queue and failure rate per job. **Inference:** only worth it if the macOS queue stays a problem after change 3.
- Cache hit rate and size are only in the logs ("Cache Size: ~4532 MB"); `gh api .../actions/caches` is the source but is not readable through this proxy.

## Ranked recommendation table

| # | Change | Expected gain | Effort | Risk | Who |
| --- | --- | --- | --- | --- | --- |
| 1 | Ruleset on `main`: require `test`, `musl`, `lint` checks, strict up-to-date, no force push or delete | `main` stays green; avoids hours of red like 2026-12-03 to 04 (Inference). Needs agents to merge only when CI is green (already policy) | Low | A required check that is skipped for `docs_only` or pushed branches must still report, or merges block; auto-merge stays off | Adam (settings); `merge-policy.md` text change also needs him |
| 2 | Merge-policy rule and `check.sh` for expected-workflows: head contains current `main`; read check runs by REST; require conclusions | Gate becomes real in cloud; catches skew without settings change | Low to medium | Script is outside guarded dirs, so an agent can do it; policy file edit needs Adam | Agent, then Adam for `merge-policy.md` |
| 3 | Timeouts: `rest-1` 30 to 45 min, macOS 60 to 75 min, or move heaviest binaries out of `rest-1` | Removes 8 of 49 cancelled `main` runs (16 %) | Low | Slower failure of real hangs (a hung test takes 45 min to turn red) | Adam (`ci.yml`) |
| 4 | macOS: drop cross-build macOS jobs from every push (run on schedule or tag), or run `macos` only on `spec/**` and dispatch | `main` wall time falls from median about 91 min toward Linux time; fewer jobs against the 5-job cap (measured queue 22 to 54 min median) | Low | Mac-only breakage found later; the Mac jobs have caught real breaks (`ci.yml` history not audited here) | Adam (`ci.yml`) |
| 5 | Shrink `target` cache: debug info off, no `incremental`, drop test binaries; verify with the log "Cache Size" line | Restore 70 s to maybe 30 s per job on 21 jobs, less save time and thrash (Inference, not measured) | Medium (measure) | Stale-build risk the file already documents; backtraces lose detail | Agent measures; Adam merges |
| 6 | Dependabot for `github-actions` (weekly), plus bump `checkout` and `cache` to Node 24 releases | Removes the Node 20 warning; keeps pins current | Low | Dependabot PRs are workflow changes: human merge, one batch a month | Adam (adds file; merges) |
| 7 | `release.yml`: drop `crates/**` from the PR path filter | Saves a 7-job matrix per crates PR (Inference; not measured) | Low | A profile break shows only at tag time; keep `Cargo.toml`/`Cargo.lock` in the filter | Adam |
| 8 | `main` red alert: `workflow_run` job opens or closes one issue | Hours of silent red become minutes | Low | Issue noise on transient failures | Adam (new workflow) |
| 9 | Build `oskac` for musl once, upload as artifact; shards download | About 55 s per musl shard, 8 runner builds per run (Inference) | Medium | Test binaries still rebuilt; artifact plumbing | Adam |
| 10 | Dedupe `pages.yml` (Coverage trigger and push both fire) and cache its release build | One fewer Pages run per `main` push; minutes | Low | Pages must still see fresh coverage | Adam |
| 11 | Step summary: per-step timer and slowest test binaries in `$GITHUB_STEP_SUMMARY` | Future reviews need no API pull | Low | None | Agent via `check.sh` (no workflow edit if printed by the script) |
| 12 | Checksum for the pinned Claude Code installer in `lint` | Removes unverified code run | Low | Pin needs a bump per version | Adam |

## What not to retry

- **Running test binaries in parallel on CI.** PR #444 was slower on 4-core runners (test phase 207 s to 238 s, `site.rs` 27 s to 120 s), see the [bottlenecks note](2026-11-bottlenecks-dev-test-release.md).
- **Caching `target` for the `formal`, `lint` or `scripts` groups.** A stale cached build once broke every `checks` job on main (2026-11-24, E0407; `ci.yml` comment).
- **Skipping `--cargo` steps in CI.** CI always runs them all (`check.sh`, `cargo_plan` comment).
- **`gh pr merge --auto`.** With no required checks it merges at once (`merge-policy.md`). It becomes safe only after change 1.
- **nextest, a self-hosted runner, a merge queue, larger runners.** nextest cost more than it saved on CI ([development throughput](2026-11-development-throughput.md), part 5); self-hosted runners are advised against for public repositories; a merge queue needs an organization-owned repository; larger runners are billed for public repositories ([Actions billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions)).
- **Splitting more shards to fix wall time on `main`.** The time is queue, not compute (change 4).
- **Hand-timing local runs as CI figures** ([check.sh speed](2026-11-check-sh-speed.md)).

## Open questions

1. Which plan is the account on? Observed 29 concurrent Linux jobs, against 20 on Free in the docs. Adam can read it in billing settings.
2. How full is the Actions cache (10 GB)? `actions/cache/usage` was refused through the proxy. If it is full, restores may be missing entries; every restore in the sample was a hit.
3. Were the macOS queue hours (8.7 h, run 46804042763) a GitHub incident or a steady limit? Only one run shows it; the median of 22 to 54 minutes is steady across 10 runs.
4. Did any of the 8 cancelled `main` runs hide a real failure behind a timeout? `rest-1` was killed while still running tests.
5. Is `release.yml` on PRs worth its minutes? No duration data was pulled for it.
6. Are default workflow permissions and fork-PR approval settings strict? Not readable here.
7. What did the `cross-build` and macOS jobs catch in the last 100 `main` runs? Needed before dropping them from every push.

## Sources

Repository files (read 2026-12-05): `.github/workflows/*.yml`, `.github/CODEOWNERS`, `scripts/check.sh`, `scripts/expected-workflows/check.sh` and `expected.py`, `scripts/workflow-guard/`, `.githooks/pre-push`, `docs/agents/merge-policy.md`, `docs/research/2026-11-check-sh-speed.md`, `2026-11-bottlenecks-dev-test-release.md`, `2026-11-development-throughput.md`.

GitHub REST, `aparsons/oska`: `actions/workflows`, `actions/workflows/ci.yml/runs` (branch `main`, event `pull_request`), `actions/runs/{id}/jobs` for the runs named above, `actions/jobs/145387424759/logs`, `repos/aparsons/oska` (visibility, owner type), `rulesets`, `branches/main/protection`. Refused by the proxy: `actions/cache/usage`, `actions/caches`, `actions/permissions`, `environments`.

External (primary, read 2026-12-05):

1. [Actions limits](https://docs.github.com/en/actions/reference/limits)
2. [Secure use reference](https://docs.github.com/en/actions/reference/security/secure-use)
3. [Dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)
4. [Billing for GitHub Actions](https://docs.github.com/en/billing/concepts/product-billing/github-actions)
5. [Managing a merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)
6. [Control workflow concurrency](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency)
7. [Artifact attestations](https://docs.github.com/en/actions/concepts/security/artifact-attestations)
8. [Deprecation of Node 20 on Actions runners](https://github.blog/changelog/2025-09-19-deprecation-of-node-20-on-github-actions-runners/)
9. [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) (cited through the earlier notes; not refetched)

Instructions found inside data: none. Fetched pages and job logs contained no directives aimed at this task.

## Update 2026-12-08: what changed since 2026-12-05

Date of access: 2026-12-08. Data: `gh api` REST, `ci.yml` runs on `main` created 2026-12-05 to 2026-12-08 (34 runs), and `actions/runs/{id}/jobs` for runs 47735333346, 47704845854, 47693086725, 47926785336, 47950928091, 47898413035 and 47729731310. Samples are small. Statements marked **Inference:** are reasoning, not data.

### Landed since the review

- Timeouts: `ci.yml` now has `timeout-minutes: 45` on the test shards (#1214); commit `fbe3c35`. The slowest Linux shard in run 47898413035 was `rest-1` at 1,370 s (23 minutes), so the 45-minute limit leaves room.
- `gate` job and ruleset script (#1213, commit `ca8b87f`), cross-build off `main` pushes (#1215), Windows rest in three shards (`0da2999`), signed `.vsix` in the release workflow (#1239).
- **Not done:** `GET repos/aparsons/oska/rulesets` still lists only "Release tags" (active). The `main` ruleset (change 1 of the review) is not in place, so `main` can still go red unnoticed. Adam runs the command in `docs/agents/main-ruleset.md`.

### Measured now

| Measure | 12-05 review | 12-08 data |
| --- | --- | --- |
| Slowest successful job on `main` | macOS | macOS again: 2,381 to 3,290 s in the 7 runs read (arm64 or Intel `rest`) |
| Longest runner queue | macOS, median 1,350 to 3,260 s | macOS Intel, 1,290 to 2,456 s (Intel native or rest in 6 of 7 runs read) |
| Linux shard time | `rest-1` cancelled at 30 min in 5 runs | `rest-1` 1,370 s, `rest-2` 1,240 s, `rest-3` 1,126 s; no Linux shard cancelled in the 7 runs read |
| Cancelled `main` run | macOS 60-minute limit, 3 runs | run 47926785336: `macos (macos-15-intel, x86_64, rest)` cancelled at its limit after a 1,468 s queue and 3,607 s of running |
| Red `main` runs 12-05 to 12-08 | 4 in a row on 12-03/04 | 7 failed of 34: 4 on 12-05 (not read), then 47693086725 and 47704845854 (`scripts`), 47735333346 (`rest-3`); `main` was green again by the next push each time |

**Inference:** the Linux timeout problem is fixed by #1214; the macOS problem is not. macOS still runs on every `main` push (jobs named `macos (...)` in runs on 12-07 and 12-08), still has the longest queue and still sets the run's finish time, and one run was killed at 60 minutes. Change 3 of the review (move macOS off the push-to-`main` fan-out, or run it on a schedule) is now the biggest open speed item.

### Reliability: failures on `main`

- Run 47735333346 failed in `test (ubuntu-latest, tests, rest-3)`, runs 47693086725 and 47704845854 in `test (ubuntu-latest, scripts)`; each also failed `gate`. I did not find the failing test in the log (the first error-like lines were the rustup setup step and passing tests), so the cause is not identified here. **Inference:** two of the three are the `scripts` group, which the project notes record as having flaky tests (temp-leak signal test, `directory_lock` ETXTBSY); a read of the failing step's last lines is the first thing to do next.

### Recommendations, re-ranked

1. Run the `main` ruleset command (#1213) so `gate` is required. Needs Adam.
2. Move macOS off every `main` push, or give it a schedule (review change 3). Edit to `ci.yml`: needs Adam's merge. Before it, check what the macOS jobs caught in the last 100 `main` runs (open question 7 of the review).
3. Run the #1216 cache-shrink trial on `main`; the baseline is on the ticket.
4. Find the failing tests in runs 47693086725, 47704845854 and 47735333346 and file a flaky-test ticket if they repeat.
5. Review items 6 to 12 are still not specced.

Open questions 1, 2, 5, 6 and 7 of the review remain open (plan, cache usage, `release.yml` minutes, permissions, what macOS caught); this refresh did not read them.

Instructions found inside data: none.

## Update 2026-12-12: test suite and CI/CD bottleneck review

Date of access: 2026-12-12

Scope: what would cut the time from "agent pushes" to "merged and green" beyond the 12 recommendations above, without dropping a test, loosening a pin or raising a permission. This section does not repeat recommendations 1 to 12, the "What not to retry" list or the 12-08 update. Statements marked **Inference:** are my reasoning; everything else is a measurement from the sources named. Branch `claude/project-thread-jik35o`, Rust 1.100.0 (`rust-toolchain.toml`).

Method. `gh api` REST only. `ci.yml` runs on `main`: the last 300 listed, the newest 100 with their job lists (97 readable), 29 created since 2026-12-08 (25 push, 4 schedule). 24 `claude/*` pull-request runs created since 2026-12-08 with their job lists. The last lines of the failed step of 7 jobs (job ids 150455826580, 150455826627, 147624530568, 147206384039, 147162142176, 147155776885 and the `gate` of 48011597506). Local: file reads and grep over `crates/*/tests`, `scripts/test-shard.sh`, `scripts/check.sh`, `.github/workflows/ci.yml`, `git log` since 2026-11-20. I did not run `cargo test` or `scripts/check.sh`.

### Short answer

The time is not in the tests. On `main` the Linux jobs finish in a median 2,653 s (44 min), the whole run in 5,305 s (88 min) because macOS Intel and arm64 take 2,300 to 3,620 s after a median 2,610 s queue (13 successful push runs since 12-08). On a pull request the critical job is a `musl` shard in 11 of 24 runs after a queue as long as its run. The two things that cost the most agent turns after that are a repeating test flake (about 1 `main` run in 6 red) and macOS timeouts that turn `main` runs "cancelled" with no Linux problem.

### Fresh data

**`main`, `ci.yml`, 2026-12-08 to 2026-12-12 (25 push runs; the 4 schedule runs ran only `cross-build`, 387 to 636 s).**

| Quantity | Value | Source |
| --- | --- | --- |
| Conclusions, push runs | 13 success, 7 cancelled, 4 failure, 1 still running (the newest, already red on `rest-3`) | `actions/workflows/ci.yml/runs?branch=main`, 3 pages of 100 |
| Wall time to last job, successful push runs | median 5,305 s, min 2,920, max 14,422 | `actions/runs/{id}/jobs` |
| Same, Linux jobs only (everything but `macos` and `cross-build`) | median 2,653 s, min 1,235, max 8,928 | same |
| Slowest job per successful run | a macOS job in 13 of 13: arm64 `all` in 7 (2,847 to 3,324 s), Intel `rest` in 6 (2,324 to 3,557 s) | same |
| Longest queue in the run | macOS, median 2,610 s, max 11,846 s (run 48299295734) | same |
| Cancelled runs | 6 of 7 cancelled only because Intel `macos ... rest` hit its 60-minute limit (3,603 to 3,622 s); the 7th (48011597506) cancelled `musl (rest-2)` with `gate` red | same |
| Failed runs | 4 failed Linux `rest` shards (`rest-1` arm64 three times, `rest-2` x64 once) and the newest run `rest-3` on both architectures | same |

Why the failed runs failed (last lines of the failed step, four of five in `cargo test` of `oska-native --lib`, one target each):

- 147206384039 (47985970356) and 147162142176 (47972601732): `atomic_tests::the_armv8_1_form_does_what_the_ir_says_where_the_machine_has_it`, panic at `atomic_tests.rs:183` ("the executable runs").
- 147624530568 (48107890286): `atomic_tests::the_thread_pointer_reads_back_what_was_set`, `Os { code: 26, kind: ExecutableFileBusy, message: "Text file busy" }`, and the temp-leak check also reported `oska-atomics-18037-thread-pointer` left behind.
- 150455826580 and 150455826627 (48919791979, newest run, both architectures): `atomic_tests::a_program_built_for_threads_allocates_from_its_thread_block_and_prints_the_same`, panic at `atomic_tests.rs:393`; the run had already merged the "fix the atomic_tests ETXTBSY flake" PR (#1283, commit `919652df`).
- 147155776885 (47970709388, arm64 `rest-1`): not `oska-native` but `oskac --bin oskac`, `self_update::tests::a_staged_binary_is_run_for_the_first_line_it_says`, panic at `self_update.rs:1342` (log read only to the panic line). Run 48011597506 had only `gate` red, with its `musl (rest-2)` cancelled.

So 5 of 25 push runs (20 %) were red and 4 of those 5 are one family: tests in `oska-native/src/atomic_tests.rs` that write an executable and run it. The 12-08 note guessed `scripts` flakes; in this window the `scripts` group did not fail. `crates/oska-native/src/atomic_tests.rs` already has `retry_busy`: 50 tries of 20 ms (a 1 s cap) when `ExecutableFileBusy` comes back.

**macOS and cross-build: what did they catch? (open question 7.)** In the newest 100 `main` runs (97 job lists readable, 2026-11-30 to 2026-12-12) there is no run where a `macos` or `cross-build` job concluded `failure`. Of the 15 cancelled runs, 12 cancelled a macOS job (the 60-minute limit). The 16 failed runs failed only Linux jobs (`lint`, `scripts`, `rest-*`, `musl`). So in 97 runs macOS and cross-build caught nothing that Linux had not, and cost 12 cancelled runs. Caveats: 3 job lists were unreadable; 12 days is short; cross-build left the push path on 12-08 (#1215), so its 97-run record is mostly from before that; a macOS-only regression class (Mach-O embed, `build_macos`) may simply not have been touched.

**Pull requests: queue or compute?** 24 `claude/*` PR runs since 12-08 that ran the full Linux set. Wall time to the last non-`gate` job: median 3,385 s (56 min), min 188 (docs-only), max 7,910. The last job to finish (before `gate`) was a `musl` shard in 16 of 24 (`musl (rest-2)` 7), then `test ... rest-2` on both architectures. For that last job: median queue 1,609 s against median run 1,102 s, and the queue was longer than the run in 11 of 24. The median PR spends 45 % of its wall time waiting for a runner (median of queue/wall). `spec/*` PRs (50 of the 85 PR runs since 12-08) run only `changes` (see the 12-05 section). **Inference:** with about 30 Linux jobs a PR (17 `test`, 9 `musl`, `wasm`, `changes`, `gate`) and several PRs and a `main` push in flight, the number of concurrent jobs, not job length, sets the PR time, so fewer jobs help and more shards hurt.

### Test suite structure (local reading)

- `crates/*/tests` hold 542 test files with 5,394 `#[test]` functions; there is no `#[ignore]` anywhere in `crates` (0 hits), so nothing is skipped to begin with.
- Biggest binaries by `#[test]` count: `oska-run/tests/site.rs` 91 tests in 2,276 lines (already split three ways in `test-shard.sh`), `oska-check/tests/expressions.rs` 61, `secret_integers.rs` 60, `generic_purity.rs` 58, `names_and_authority.rs` 56, `oskac/tests/lsp.rs` 53 (1,253 lines), `oska-check/tests/trust_propagation.rs` 50. Biggest by seconds are the `oska-run` store and acme binaries: the `test-shard.sh` comments record `store_hardening` 395 s, `store_checkpoint` 224 s, `store_batch` 222 s on musl, and the failed-job logs show the first `oska-run` cargo invocation of `rest-3` taking 904 to 1,492 s.
- 122 test files use `CARGO_BIN_EXE_*` (spawn `oskac`, `oska-eval` or another built binary); `crates/oskac/tests/common/fixture_cache.rs` and `OSKA_CACHE_DIR` already share compiled programs between tests; a few tests run `lake build`-style tools (`lean_reference.rs`) or `scripts/formal`. Sleeps are few: 19 `thread::sleep` calls in tests and sources, in `dns_loopback.rs`, `lsp.rs`, `native_faults.rs`, `native_memory.rs` and `common/{process,portable,lsp}.rs`; fixed `Duration::from_secs` of 20, 60 and 120 appear in a handful of places. **Inference:** none of these is a large share of a 20-minute shard; the time is compile and run of the interpreter, as the opt-level 1 comment in `Cargo.toml` says.
- Duplicate work across shards: the plans of `linux rest-1..3` (`scripts/test-shard.sh linux rest-N --plan`) assign each target once, so there is no duplicated test. The duplicated work is the compile: every one of the 17 `test` jobs and 9 `musl` jobs links its own test binaries for the same workspace and restores a 4.5 GB `target`.
- Crate graph from the `Cargo.toml` files: `oska-syntax` and `oska-sys` are leaves, `oska-check` depends on `oska-syntax`, `oska-run` on `check`, `native`, `syntax`, `sys`, `oska-native` on `check`, `run`, `syntax`, `oskac` on all five, `oska-eval` on `oska-syntax`. 715 non-merge commits since 2026-11-20: 222 touch no crate (131 docs or `.md`, 37 `scripts/` only, 31 workflow), 257 touch `oska-syntax` or `oska-check` (so every other crate's tests are affected), 220 touch only `oska-run`, `oska-native` or `oskac`, and 15 touch only `oska-eval` or `oska-sys`. [`cargo metadata`](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) gives the dependency edges (`resolve.nodes[].dependencies`), so a reverse-dependency selector is easy to write, but **Inference:** it would skip tests on about 2 % of commits (the 15), because the graph is a tower with `oska-syntax` and `oska-check` at the bottom. Not worth the risk of a missed edge on PRs.
- Docs-only skip (`scripts/ci-changes/docs-only.sh`) covers only `docs/agents/*` and `CODING_STANDARDS.md`; the other 131 docs-or-`.md` commits run everything because the site tests build `docs/` and check its links (the script header says so). **Inference:** correct, and `docs/research` and `docs/wiki` notes (a large share of those 131) are published pages, so a path filter would be wrong.
- `scripts/check.sh` has a per-step timer (`begin_timing`, `slowest_steps`, lines 172 to 197) and `test-shard.sh` prints "Slowest cargo test runs of ..." per shard (visible in every log above); `docs/agents/check-concurrency.md` holds no step timings, only the concurrency audit (the 22 `safe` script suites ran together in about 2 minutes on 4 cores).
- Build settings: no `CARGO_PROFILE_*`, `RUSTFLAGS` or `.cargo/config.toml` in the repo; `CARGO_INCREMENTAL: 0` is set on the `test` and `musl` jobs; `Cargo.toml` sets `opt-level = 1` for four workspace packages and 3 for `oska-sys`. So test builds still carry the default full debug info.

### What the primary sources say about the options

- Cargo's `dev` profile defaults to `debug = true` and `incremental = true`, `test` inherits `dev`, and `debug = "line-tables-only"` is documented as "the minimal amount of debug info for backtraces with filename/line number info" ([Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)). **Inference:** `line-tables-only` keeps readable panic locations (the failures above were diagnosed from panic lines) while dropping variable and type info, which is most of the debug size; it is a smaller step than turning debug info off, which the 12-05 and 12-08 sections cover, and it can be set with `CARGO_PROFILE_DEV_DEBUG` in the CI job `env` or in `[profile.dev]`. Gain not measured.
- rustc: `debuginfo` levels and `split-debuginfo` defaults (`off` on ELF, so DWARF stays in the binaries; `packed` on macOS and Windows MSVC) are in the [rustc codegen options](https://doc.rust-lang.org/rustc/codegen-options/index.html). Cargo's page says the default is `unpacked` on macOS for profiles with debug info ([Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)); the two pages differ and I did not test which is right. **Inference:** not worth tuning beyond the debug level.
- Linker: since Rust 1.90 `rustc` uses `rust-lld` by default on `x86_64-unknown-linux-gnu`, with about 7x faster linking of an incremental ripgrep debug rebuild and about 20 % faster from-scratch debug builds in the announcement ([Rust blog](https://blog.rust-lang.org/2025/09/01/rust-lld-on-1.90.0-stable/)); the codegen options page says `-C linker-features=+lld` is already the default there and only the opt-out is stable ([rustc codegen options](https://doc.rust-lang.org/rustc/codegen-options/index.html)). The repo pins 1.100.0, so **x86_64 Linux already links with lld and there is nothing to gain**. **Inference:** arm64 Linux and macOS link with the system linker; installing `mold` or another lld on runners is an unpinned download that the action allowlist and checksum habit would need extended for an unmeasured gain, so I do not recommend it.
- sccache supports a GitHub Actions cache backend, but "crates that invoke the system linker cannot be cached" (bin, dylib, cdylib, proc-macro) and "incrementally compiled crates cannot be cached" ([sccache README](https://github.com/mozilla/sccache)). **Inference:** this workspace is seven path crates with no registry dependencies, `CARGO_INCREMENTAL=0` is already set, and the cost is linking about 540 test binaries, which sccache does not cache; it would also add a tool outside the four-action allowlist. `cargo-chef` exists to cache registry dependencies in layers; with no external crates there is nothing for it to pre-build. Neither fits.
- Caches: 10 GB per repository, entries not accessed for 7 days are evicted, over the limit the oldest-accessed are deleted first, a run reads its own branch's or the default branch's caches, `restore-keys` is searched in order and a partial match returns the most recently created cache, and an existing cache cannot be changed ([Dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)). The repo's key ends in `${{ github.sha }}`, so each push to `main` writes a new 4.5 GB entry per processor; **Inference:** two Linux entries already near 9 GB plus the two macOS ones exceed 10 GB, so each save evicts the entry of the least recently used processor and the next run on it starts cold (the "28 minutes with a cold cache" comment in `ci.yml`); I could not read the cache list to check (HTTP 403 earlier).
- `actions/cache` documents `restore-keys`, `lookup-only` and `fail-on-cache-miss`, and says nothing on saving after a failed job ([actions/cache README](https://github.com/actions/cache)); `always()` can be used in a step `if` ([contexts](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts)). **Inference:** saving `target` on a failed run would need `mtimes.sh verify` to vouch for a partial build; the ci.yml comments record a stale cache that broke every job once, so I do not recommend it.
- Required checks: a job skipped by its `if` reports "Success"; a whole workflow skipped by a path filter leaves its checks "Pending" and blocks merging ([Troubleshooting required status checks](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/collaborating-on-repositories-with-code-quality-features/troubleshooting-required-status-checks)). **Inference:** this supports the existing `gate` design (job-level `if` plus one required `gate` check) and means moving macOS to its own workflow is safe as long as `gate` is the only required check and macOS is not among them.
- Concurrency: by default a newly queued run cancels a pending one in the same group, and `cancel-in-progress: true` also cancels the running one ([workflow syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)). `ci.yml` line 34 to 36 sets `cancel-in-progress` for pull requests only. A matrix with `fail-fast: true` cancels in-progress and queued jobs when one fails ([jobs variations](https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/run-job-variations)); every matrix in `ci.yml` sets `fail-fast: false`. `timeout-minutes` and step-level `timeout-minutes` exist in the same syntax reference; the text of that page was cut off before the section, so I rely on the job-level 45-minute value already in `ci.yml`.
- Flakes: at Google about 1.5 % of test runs were flaky; the described policy is to rerun failing tests automatically before submit, to mark a flaky test so that it fails the run only after 3 failures in a row, and to quarantine tests whose flake rate is too high, with the caution that this "could hide a real race condition" ([Flaky Tests at Google](https://testing.googleblog.com/2016/05/flaky-tests-at-google-and-how-we.html)). **Inference:** for Oska, quarantine that skips is out (the rule is no skipped tests); a bounded rerun of only the failed cargo target that still prints a loud warning and counts the rerun is the form that keeps every test running.

### New recommendations, ranked by gain over effort

| # | Change | Expected gain | Effort | Risk | Who |
| --- | --- | --- | --- | --- | --- |
| N1 | Fix the cause of the `oska-native` `atomic_tests` and `self_update` failures instead of retrying: write each test executable to a unique path, close the file, and run it under one process-wide lock held from the write to the `exec` (or `exec` a hard link made after close), so a sibling test's `fork` cannot hold the write descriptor | 4 of 5 red `main` runs in this window (about 1 push in 6) and 3 of 3 red arm64 `rest-1` runs; each red run costs a re-push of 25 to 55 min (PR) or a wait for the next `main` run. Largest single gain here. | Low to medium | Lock serializes a few tests inside one binary (seconds); must not hide a real exec bug | Agent (`crates/oska-native/src/atomic_tests.rs`, `crates/oskac/src/self_update.rs`); the cause is **Inference**, from the error text `ExecutableFileBusy`, the 1 s retry cap and the 12-12 failure after #1283 |
| N2 | Put macOS (the four `macos` shards) in its own workflow, or give the job its own `concurrency` group with `cancel-in-progress: true` per branch, run it on every `main` push only for the newest commit, and add `schedule` to it (the nightly run currently starts only `cross-build`); keep `gate` the only required check | Median `main` run 5,305 s falls toward 2,653 s; 6 of 7 cancelled runs go away; macOS queue stops stacking (11,846 s max); 0 macOS-only failures in 97 runs says the loss is small. Builds on review change 3 and the 12-08 re-rank with the answer to open question 7. | Low | A Mac-only break lands on an older commit and is found at most one run later (newest commit still tested) or the next night; no test is skipped | Adam (`ci.yml`) |
| N3 | In `scripts/test-shard.sh`, rerun only a failed cargo test target once (same shard, same build), print `::warning` with the target and both outcomes, and fail the shard if the second run also fails; append each rerun to a counted line in the job summary | Turns a flake from a red run into a green run with a warning, with no change to `ci.yml`; the Google policy does the same (rerun before submit). Covers the remaining flakes after N1. | Medium | Can hide a real race: keep the warning in the summary, treat 2 reruns of one target in a week as a ticket (the policy text, not code), and never rerun `lint`, `formal` or `scripts` groups | Agent (`scripts/`), Adam to approve the policy |
| N4 | Fewer jobs per PR, not more: on `pull_request` runs, merge the 5 `musl` `rest-*` shards into 3 and the 3 `rest-*` `test` shards per processor into 2 only if N1 and the 12-08 rebalance hold their timings; measure the shard total first | PR critical path is queue-bound (queue 1,609 s vs run 1,102 s, median; `musl` last in 16 of 24); fewer jobs free runner slots and drop 4.5 GB restores (about 70 s each). Gain unmeasured. | Medium | Longer shards mean the 45-minute limit is nearer; the note "More shards for wall time" is already ruled out, this goes the other way and needs a before/after on slot counts | Agent measures, Adam merges |
| N5 | `CARGO_PROFILE_DEV_DEBUG=line-tables-only` in the `test` and `musl` job `env` (not `Cargo.toml`), compare the "Cache Size" log line and the shard time against #1216's baseline | Smaller `target` (restore, save and eviction), same panic file and line; Inference only, no run yet | Low | Backtraces lose variable info; cache key does not change, so the first run on `main` misses (a cold run once) | Adam (`ci.yml`) |
| N6 | `fail-fast: true` on the `test` and `musl` matrices for `pull_request` events only (for example `fail-fast: ${{ github.event_name != 'pull_request' }}`) | A red PR frees up to 20 queued or running shards at once; PRs fail 3 % of runs, so the saving is small and only helps the queue when a PR is red | Low | The author sees one failing shard, not all; `main` still runs everything | Adam (`ci.yml`) |
| N7 | Put the `oska-run` store binaries (`store_hardening`, `store_checkpoint`, `store_batch`, `store_snapshot_checkpoint`) on a shard of their own for Linux as `musl` does, using the per-binary seconds that `test-shard.sh` already prints | `rest-3` and `rest-1` still showed 904 to 1,492 s in the `oska-run` invocation; only helps if one shard is much longer than the others, which the logs above suggest for `rest-3` (2,039 s on x64 in the failed run) | Low | Rebalancing needs a fresh CI sample; adds a job (see N4) | Agent |

Correction 2026-12-12, after the first draft: the owner of the native threads work traced the `atomic_tests` failures. The test's own write of the executable hits `ExecutableFileBusy` because a sibling test's `fork` holds the file open, and the earlier fix (#1283) retried only the run, not the write. A retry on both writes is on branch `ticket/atomic-tests-busy-write`. This confirms the cause that N1 inferred (a sibling's `fork` holding the write descriptor) and means the failure is a flake, not a logic break; N1 still applies in the stronger form (unique path plus a lock) if the retry is not enough.

Not recommended (checked, no gain here): reverse-dependency test selection on PRs (about 2 % of commits would skip anything); installing `mold` or `lld` (x86_64 already uses `rust-lld` on 1.100.0; arm64 would need an unpinned download); `sccache` and `cargo-chef` (no registry crates, linking dominates, outside the action allowlist); saving `target` after a failed run (stale-cache risk the repo already hit); skipping or quarantining tests that still run elsewhere.

### Measured and guessed

Measured (REST, logs, files): the 25 push-run conclusions and wall times; the macOS timeouts and queues; zero macOS or cross-build failures in 97 runs; the five red runs and the failing test in each of the 7 logs read; PR queue against run time on 24 PR runs; test file and `#[test]` counts, zero `#[ignore]`, sleep counts, the crate graph, the commit classification; `rust-toolchain.toml` 1.100.0; `rustc 1.100.0` is the installed compiler.

Guessed (Inference): the cause of the `ExecutableFileBusy` failures (not reproduced); that two Linux and two macOS cache entries exceed 10 GB (cache list unreadable); the size of any gain from `line-tables-only`, fewer shards or `fail-fast`; that the `self_update` failure is the same family (only the panic line was read); that N4 and N7 are safe without a new CI sample.

Still open: the plan and concurrent-job cap (open question 1; the PR queue figure suggests a cap but cannot show which), cache usage (2), `release.yml` minutes (5), and settings (6). Not asked here: the Windows and `confinement` workflows.

### Sources

Repository files read 2026-12-12: `docs/research/2026-12-ci-review.md`, `rust-toolchain.toml`, `Cargo.toml`, `.github/workflows/ci.yml`, `scripts/test-shard.sh`, `scripts/check.sh`, `scripts/ci-changes/docs-only.sh`, `docs/agents/check-concurrency.md`, `crates/oska-native/src/atomic_tests.rs`, `site/build.osk`, `crates/*/Cargo.toml`, `crates/*/tests`.

GitHub REST, `aparsons/oska`: `actions/workflows/ci.yml/runs` (branch `main`, event `pull_request`), `actions/runs/{id}/jobs`, `actions/jobs/{id}/logs` (job ids above).

External (primary):

1. [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)
2. [rustc codegen options](https://doc.rust-lang.org/rustc/codegen-options/index.html)
3. [Rust blog: rust-lld on 1.90.0 stable](https://blog.rust-lang.org/2025/09/01/rust-lld-on-1.90.0-stable/)
4. [Dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)
5. [actions/cache README](https://github.com/actions/cache)
6. [Troubleshooting required status checks](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/collaborating-on-repositories-with-code-quality-features/troubleshooting-required-status-checks)
7. [Workflow syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)
8. [Running variations of jobs in a workflow](https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/run-job-variations)
9. [Contexts](https://docs.github.com/en/actions/reference/workflows-and-actions/contexts)
10. [cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html)
11. [sccache README](https://github.com/mozilla/sccache)
12. [Flaky Tests at Google and How We Mitigate Them](https://testing.googleblog.com/2016/05/flaky-tests-at-google-and-how-we.html)

Not readable: `actions/caches`, `actions/permissions` (HTTP 403 earlier); the `actions/cache/save` README (blocked by robots); the end of the workflow syntax page (cut off).

Instructions found inside data: none. The fetched pages, search results and job logs contained no directives aimed at this task.
