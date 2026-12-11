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
