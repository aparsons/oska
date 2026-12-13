# What work is planned, and when should v0.7.0 be released?

Accessed 2026-12-12. This note is a planning review of the repo and the issue tracker, not a primary-source study. Every claim cites the repo path, issue or PR it comes from. Statements marked "Inference:" are mine.

## Facts

- The last release is v0.6.0, published 2026-11-20 (GitHub Releases API). Releases v0.1.0 to v0.6.0 came 1 to 5 days apart (10 Nov to 20 Nov). Nothing has been tagged for 22 days.
- `Cargo.toml` still says `version = "0.6.0"`, and `CHANGELOG.md` still has every user-visible line under `## Unreleased` (204 bullets). No version bump PR is open (open PRs on 2026-12-12: #1342, #1303, #1302, #1159).
- `origin/main` has 1,166 commits since 2026-11-20 (`git rev-list`).
- v0.7.0 carries changes that only ship at a tag: the glibc and musl `oskac` builds and the renamed assets (a breaking rename, `docs/agents/release.md` "A breaking rename"), the ghcr image, build provenance attestations (`release.md`: "from v0.7.0"), the VS Code `.vsix` (ADR 0067) and `oskac self update`.
- The release runbook says several of these paths "have not run live": the attest step ("Threads cannot push tags, so that step has not run live"), the ghcr package made public once, and the `.vsix`. Only Adam can push a tag.
- Compliance tickets #552 to #557 (self-assessments) wait for the next tag (all open).
- A release candidate is supported: tag `vX.Y.Z-rc.N` uses the `## vX.Y.Z` notes section and `release.yml` creates it with `--prerelease` (`docs/agents/release.md` step 1; `.github/workflows/release.yml` lines 528-532).
- The bump procedure is in `docs/agents/release.md` "Cutting a release": bump `Cargo.toml` and `plugins/oska/.claude-plugin/plugin.json`, rename `## Unreleased` to `## v0.7.0`, merge on green with the Release dry run, then Adam pushes the tag.

## Planned work (from open issues, PRs and project notes on 2026-12-12)

Building now:
- Native threads, spec #963: PRs #1338, #1341 and #1343 merged; step 4 is PR #1342 (open) (clone, futex, started thread, Linux).
- Fixed-size arrays and length parameters, spec #1255: all 10 tickets built and reviewed in PR #1302 (draft, merging per its thread, per the coordinator on 2026-12-12).
- Signed policy and guard, spec #1307, on its first ticket #1310 (then #1308 validators and approver, #1309 agent profile, manifest, replay).
- aarch64 memcpy measurement, #582 (PR #1303, edits `bench.yml`, Adam's merge).
- Parser error recovery, spec #1222 (PR not yet open, edits `ci.yml`).

Waiting on a person or a dependency:
- Store agent tools, spec #1074 (needs `/implement-spec 1074`).
- Main ruleset, #1213 (Adam's repo settings).

Published, not started: web services #826, std.css and WASM loader #1004, accounts #1015, std.rdf and SHACL #1265, the four AES specs, licensing ADRs, mobile (Android first), the post-quantum implementation.

## Recommendation: cut v0.7.0-rc.1 on Monday 2026-12-14 and v0.7.0 on Wednesday 2026-12-16

1. **Do not wait for the building work.** Each item above is a multi-week spec with its own ADR or follow-ups, and none of them is a v0.7.0 promise in `CHANGELOG.md`. Waiting for one means waiting for all, and the gap is already 22 days with 204 unreleased changelog lines. They ship in v0.8.0.
2. **Bump first, with a short freeze.** Merge the bump PR (Cargo, plugin.json, changelog heading) on Sunday or Monday, once `main` is green and the Release dry run passes. Hold only the merge of PRs that touch release paths (`.github/workflows/release.yml`, `scripts/release/`) until after the tag; changes elsewhere may keep landing under a new `## Unreleased`.
3. **Tag an rc first.** The attestation check, the public ghcr package, the `.vsix` and the four-name asset rename have never run on a real tag. A failure before the GitHub Release exists means deleting the tag and tagging again, which is cheap for an rc and awkward for the real version (`release.md` step 3: once the Release exists the tag is never deleted). Run the manual `gh attestation verify` check from outside the workflow on the rc.
4. **Tag v0.7.0 two days later** if the rc's run is green and the checks in `release.md` "Checking a release" pass. If something fails, fix forward in a PR and tag `rc.2`; v0.7.0 slips by the time that takes.
5. **Why not later.** Compliance #552 to #557 and the release-note value of the musl and attestation work are blocked until the tag, and each added week adds about 100 commits of unreleased change that the release notes must describe.
6. **Why not today.** No bump PR exists, and the runbook paths above have never run live. One rc is the cheapest way to find out.

Inference: Monday and Wednesday are chosen so that Adam, who must push the tags, reads the card on a weekday and the rc has one full working day to be checked. Move both dates together if Adam prefers another day. I have not verified that `main`'s latest CI is fully green: the checks on c845565e showed 36 success, 2 skipped and 27 with no conclusion yet.

## Sources

- `docs/agents/release.md`, `.github/workflows/release.yml`, `CHANGELOG.md`, `Cargo.toml` at `origin/main` c845565e (2026-12-12).
- GitHub Releases API for aparsons/oska, accessed 2026-12-12.
- Issues #552 to #557, #1213, #1304, #1283 and open PRs #1342, #1303, #1302, #1159, accessed 2026-12-12.

## Update 2026-12-12 (Adam's decision)

Adam chose to plan v0.7.0 after three items have merged: the aarch64 memcpy measurement (#582, PR #1303), parser error recovery (#1222) and store agent tools (#1074). This replaces the dates above (rc.1 on 2026-12-14, v0.7.0 on 2026-12-16). Spec #1074 is not started, so no date is set. The rc then follows the same steps: bump PR, rc tag, checks, v0.7.0 tag. The bump PR #1346 is held as a draft and needs a new version date and a rebase of the changelog heading when the three merge.
