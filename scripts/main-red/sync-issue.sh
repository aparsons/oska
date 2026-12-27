#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Keeps one open "Main is red: <workflow>" issue while a workflow fails on
# main, and closes it when the same workflow passes on main's newest commit.
# Uses only `gh` (with GH_TOKEN and GH_REPO). Run by main-red.yml after a
# workflow ends on main.
#
#   scripts/main-red/sync-issue.sh <workflow> <event> <conclusion> <run-url> <sha>
#
#   failure                        opens the issue, or adds a comment to the
#                                  open one (one comment per red run)
#   success of a push run          closes the open issue, only if <sha> is
#                                  the newest commit on main (a slower, older
#                                  run must not close what a newer one opened)
#   success of a scheduled run     nothing: it runs only a part of the jobs
#   cancelled                      red only if a job of the run hit its time
#                                  limit (the run ends as `cancelled`, and
#                                  GitHub notes "exceeded the maximum
#                                  execution time" on the job). A run that a
#                                  newer commit replaced, or a person
#                                  cancelled, says nothing about the code
#   skipped, other                 nothing
#
# The title names the workflow and, for a scheduled run, says so, so a daily
# check and a push run never close each other's issue. Every argument is data
# from the event: each is checked before it is used.

set -euo pipefail

workflow=${1:?usage: sync-issue.sh <workflow> <event> <conclusion> <run-url> <sha>}
event=${2:?missing event}
conclusion=${3:?missing conclusion}
url=${4:?missing run url}
sha=${5:?missing sha}

[[ "$workflow" =~ ^[A-Za-z0-9\ ._-]{1,40}$ ]] || {
  echo "sync-issue.sh: '$workflow' is not a workflow name" >&2
  exit 2
}
[[ "$event" =~ ^(push|schedule)$ ]] || {
  echo "Event '$event' is not watched. Nothing to do."
  exit 0
}
[[ "$url" =~ ^https://github\.com/[A-Za-z0-9._-]+/[A-Za-z0-9._-]+/actions/runs/[0-9]+$ ]] || {
  echo "sync-issue.sh: '$url' is not a run url" >&2
  exit 2
}
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || {
  echo "sync-issue.sh: '$sha' is not a commit" >&2
  exit 2
}

title="Main is red: $workflow"
[ "$event" = schedule ] && title="Main is red: $workflow (scheduled)"
run_id=${url##*/}

open_number() {
  gh issue list --state open --limit 100 --search "\"$title\" in:title" \
    --json number,title --jq ".[] | select(.title == \"$title\") | .number" | head -n 1
}

# Names of the jobs of this run that ended `cancelled` after a time limit.
timed_out_jobs() {
  local id name n
  while IFS=$'\t' read -r id name; do
    [ -n "$id" ] || continue
    n=$(gh api "repos/$GH_REPO/check-runs/$id/annotations" \
      --jq '[.[] | select(.message | test("exceeded the maximum execution time"))] | length' || echo 0)
    if [ "${n:-0}" -gt 0 ]; then echo "$name"; fi
  done < <(gh api "repos/$GH_REPO/actions/runs/$run_id/jobs?per_page=100" \
    --jq '.jobs[] | select(.conclusion == "cancelled") | "\(.id)\t\(.name)"' || true)
}

report_red() { # <timed-out job names, one a line, or empty>
  local failed timed detail number
  failed=$(gh api "repos/$GH_REPO/actions/runs/$run_id/jobs?per_page=100" \
    --jq '[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name] | join(", ")' || true)
  timed=$(printf '%s' "$1" | paste -sd, - | sed 's/,/, /g')
  [ -n "$failed" ] || [ -n "$timed" ] || failed="none named (see the run)"
  detail="Workflow: $workflow ($event)
Commit: $sha
Run: $url
Failed jobs: ${failed:-none}"
  [ -z "$timed" ] || detail="$detail
Timed out (hit the time limit): $timed"
  number=$(open_number)
  if [ -n "$number" ]; then
    gh issue comment "$number" --body "Still red.

$detail"
    echo "Issue #$number: added the red run."
  else
    gh issue create --title "$title" --body "\`main\` is red: a run of this workflow failed on it.

$detail

This issue closes by itself when this workflow next passes on the newest commit of \`main\`. Fix the cause; do not skip, disable or quarantine a test (docs/agents/merge-policy.md)."
  fi
}

case "$conclusion" in
  failure)
    report_red "$(timed_out_jobs)"
    ;;
  cancelled)
    timed=$(timed_out_jobs)
    if [ -z "$timed" ]; then
      echo "Cancelled, and no job hit its time limit: a newer run replaced it, or a person cancelled it. Nothing to do."
      exit 0
    fi
    report_red "$timed"
    ;;
  success)
    if [ "$event" != push ]; then
      echo "A scheduled run runs only part of the jobs, so it does not close the issue."
      exit 0
    fi
    number=$(open_number)
    [ -n "$number" ] || {
      echo "No open issue. Nothing to do."
      exit 0
    }
    tip=$(gh api "repos/$GH_REPO/commits/main" --jq .sha)
    if [ "$tip" != "$sha" ]; then
      echo "Commit $sha is not the newest on main; a newer run decides."
      exit 0
    fi
    gh issue close "$number" --comment "Green again: $workflow passed on the newest commit of \`main\` ($sha).

Run: $url"
    ;;
  *)
    echo "Conclusion '$conclusion' says nothing about the code. Nothing to do."
    ;;
esac
