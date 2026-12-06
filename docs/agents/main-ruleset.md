# Ruleset on `main`

Spec #1211, ticket #1213. `main` has no branch protection, so a compile error that reached it stayed there for hours (2026-12-03). Only the repository owner can create the ruleset; an agent token cannot. This page holds the ruleset and the command.

## What it does

- Requires one check, `gate` (a job in `.github/workflows/ci.yml`). `gate` passes only when `changes`, `test`, `musl` and `wasm` each passed or were skipped by their own `if:`. A docs-only pull request passes; a red or cancelled shard fails it. The macOS and cross-build jobs are not part of it (see the comment above the job).
- Requires the branch to be up to date with `main` before a merge (`strict_required_status_checks_policy`).
- Blocks force pushes and deletion of `main`.
- Has no bypass actor, so agent tokens are not exempt.

A pull request from `ticket/**`, `review-fixes-*` or `spec/**` skips its own `test` jobs because the push run of the same commit is its check. Its `gate` therefore passes at once, and the push run's `gate` on the same commit is the one that can fail or stay pending: both are checks named `gate` on one commit, and a failing or pending one blocks the merge.

## Apply it

Run this once, as the owner, after the `gate` job is on `main` (a required check that never reported blocks every merge):

```sh
gh api -X POST repos/aparsons/oska/rulesets --input - <<'JSON'
{
  "name": "Main is checked",
  "target": "branch",
  "enforcement": "active",
  "conditions": { "ref_name": { "include": ["refs/heads/main"], "exclude": [] } },
  "bypass_actors": [],
  "rules": [
    { "type": "deletion" },
    { "type": "non_fast_forward" },
    { "type": "required_status_checks",
      "parameters": {
        "strict_required_status_checks_policy": true,
        "do_not_enforce_on_create": false,
        "required_status_checks": [ { "context": "gate" } ]
      } }
  ]
}
JSON
```

Check it: `gh api repos/aparsons/oska/rulesets --jq '.[] | {id, name, enforcement}'`, then open a docs-only pull request and confirm that it can merge once `gate` is green. To switch it off, set `"enforcement": "disabled"` with `gh api -X PUT repos/aparsons/oska/rulesets/<id>`.

## Merge policy

With the ruleset in place the merge policy's conditions 2 and 3 stay as they are; the ruleset is a second gate under them. `gh pr merge --auto` stays off: the ruleset requires only `gate`, and the policy requires more.
