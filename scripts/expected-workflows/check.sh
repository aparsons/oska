#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The merge gate for a pull request (docs/agents/merge-policy.md, conditions
# 2 and 3). It reads GitHub over REST only, so it runs in a cloud session
# where GraphQL (`gh pr view`, `gh pr checks`) is refused.
#
#   scripts/expected-workflows/check.sh PR
#
# It fails (exit 1) and names the cause for each of:
#   MISSING   a workflow the PR must trigger (expected.py) reported nothing:
#             a workflow GitHub cannot parse, or that never ran, reports
#             nothing and the PR looks green (#329);
#   PENDING   a check on the head commit has not finished;
#   FAILED    a check failed, was cancelled, timed out or needs action. Only
#             the latest run of a check counts, so a re-run can clear it;
#   SKIPPED   a check was skipped and nothing excuses it. Two skips are
#             excused: the macos jobs of macos.yml (pushes to main and
#             spec/**, dispatch and a daily run), the cross-build jobs of
#             ci.yml (pushes to spec/**, dispatch and the daily schedule)
#             and its native-stress job (dispatch and the daily schedule),
#             which never run for a pull request (#711),
#             and the release jobs attest, sign, publish and tag-image, which
#             release.yml runs only for a pushed tag;
#             and musl, wasm and gate jobs when the PR changes only files no
#             test reads (scripts/ci-changes/docs-only.sh). A ticket's `test`
#             skip is covered by the push run of the same commit, whose
#             passed checks replace the skipped ones;
#   STALE     the head commit lacks current base: the base branch has
#             commits the head does not contain (merge the base, run again).
# Exit 0 when none applies. Expected workflows come from expected.py, read
# from the working tree: run it from the PR's branch when the PR changes a
# workflow. Run it once CI has had time to start. Set OSKA_REPO to check
# another repository (default aparsons/oska).

set -euo pipefail

[ $# -eq 1 ] || { echo "usage: scripts/expected-workflows/check.sh PR" >&2; exit 2; }
pr=$1
case "$pr" in
  '' | *[!0-9]*) echo "check.sh: PR must be a number" >&2; exit 2 ;;
esac
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."
repo=${OSKA_REPO:-aparsons/oska}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

api() { gh api -X GET "repos/$repo/$1"; }

# pages PATH KEY OUT: every page of PATH (100 a page), the items under KEY
# (empty KEY: the response is the list) joined into one JSON list in OUT.
# --paginate can stop silently after the first page, so page by hand.
pages() {
  local path=$1 key=$2 out=$3 n=1 sep='?'
  case "$path" in *\?*) sep='&' ;; esac
  : >"$out.parts"
  while :; do
    api "${path}${sep}per_page=100&page=$n" >"$out.page"
    local count
    count=$(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
items = d[sys.argv[2]] if sys.argv[2] else d
print(len(items))
' "$out.page" "$key")
    cat "$out.page" >>"$out.parts"
    printf '\n' >>"$out.parts"
    [ "$count" -ge 100 ] || break
    n=$((n + 1))
  done
  python3 -I -c '
import json, sys
items = []
for line in open(sys.argv[1]):
    if line.strip():
        d = json.loads(line)
        items += d[sys.argv[2]] if sys.argv[2] else d
json.dump(items, open(sys.argv[3], "w"))
' "$out.parts" "$key" "$out"
}

api "pulls/$pr" >"$work/pr.json"
read -r base sha < <(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
print(d["base"]["ref"], d["head"]["sha"])
' "$work/pr.json")

pages "pulls/$pr/files" "" "$work/files.json"
python3 -I -c '
import json, sys
for f in json.load(open(sys.argv[1])):
    print(f["filename"])
    if f.get("previous_filename"):
        print(f["previous_filename"])
' "$work/files.json" >"$work/files.txt"

want=$(python3 -I "$here/expected.py" --base "$base" <"$work/files.txt")
docs_only=$(scripts/ci-changes/docs-only.sh <"$work/files.txt" | sed 's/^docs_only=//')

pages "actions/runs?head_sha=$sha" workflow_runs "$work/runs.json"
pages "commits/$sha/check-runs" check_runs "$work/checks.json"
api "compare/$base...$sha" >"$work/compare.json"

have=$(python3 -I -c '
import json, sys
for r in json.load(open(sys.argv[1])):
    print(r["name"])
' "$work/runs.json")

fail=0
while IFS= read -r wf; do
  [ -n "$wf" ] || continue
  if printf '%s\n' "$have" | grep -qxF -- "$wf"; then
    echo "ok       $wf"
  else
    echo "MISSING  $wf: no checks reported for this PR"
    fail=1
  fi
done <<<"$want"
[ -n "$want" ] || echo "no workflow is expected for this PR"

# One verdict for each check name, from its latest non-skipped run, else
# its skipped run. Names come from GitHub: they are printed, never run.
python3 -I - "$work/checks.json" "$docs_only" >"$work/verdicts" <<'PY' || fail=1
import json, re, sys

checks = json.load(open(sys.argv[1]))
docs_only = sys.argv[2] == "true"
by_design = re.compile(r"^(macos|cross-build|native-stress|attest|sign|publish|tag-image)\b")  # never run for a pull request
gated = re.compile(r"^(musl|wasm|gate)\b")  # skipped for a docs-only change
latest = {}
for c in sorted(checks, key=lambda c: c["id"]):
    prev = latest.get(c["name"])
    if prev is None or c["conclusion"] != "skipped" or prev["conclusion"] == "skipped":
        latest[c["name"]] = c
bad = False
for name in sorted(latest):
    c = latest[name]
    clean = name.replace("\n", " ")
    if c["status"] != "completed":
        print(f"PENDING  {clean}")
        bad = True
    elif c["conclusion"] in ("success", "neutral"):
        pass
    elif c["conclusion"] == "skipped":
        if by_design.match(name) or (docs_only and gated.match(name)):
            pass
        else:
            print(f"SKIPPED  {clean}: skipped and not excused")
            bad = True
    else:
        print(f"FAILED   {clean}: {c['conclusion']}")
        bad = True
sys.exit(1 if bad else 0)
PY
cat "$work/verdicts"

behind=$(python3 -I -c '
import json, sys
print(json.load(open(sys.argv[1]))["behind_by"])
' "$work/compare.json")
if [ "$behind" != 0 ]; then
  echo "STALE    the head $sha lacks $behind commit(s) of $base: merge $base and run again"
  fail=1
fi
exit "$fail"
