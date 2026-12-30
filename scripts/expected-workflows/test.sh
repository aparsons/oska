#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests expected.py (filter logic) and check.sh (against a stub gh that serves REST fixtures).

set -euo pipefail
cd "$(dirname "$0")/../.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
ok() { printf 'ok   %s\n' "$1"; }
bad() {
  printf 'FAIL %s\n' "$1"
  fail=1
}

wf="$work/wf"
mkdir -p "$wf"
printf '%s\n' 'name: Always' 'on:' '  push:' '    branches: [main]' '  pull_request:' 'jobs: {}' >"$wf/always.yml"
printf '%s\n' 'name: Filtered' 'on:' '  pull_request:' '    paths:' '      - crates/**' '      - "!crates/docs-only/**"' '      - Cargo.toml' 'jobs: {}' >"$wf/filtered.yml"
printf '%s\n' 'name: Ignore' 'on:' '  pull_request:' '    paths-ignore:' '      - docs/**' 'jobs: {}' >"$wf/ignore.yml"
printf '%s\n' 'name: Branches' 'on:' '  pull_request:' '    branches: [release/**]' 'jobs: {}' >"$wf/branches.yml"
printf '%s\n' 'name: PushOnly' 'on:' '  push:' '  workflow_dispatch:' 'jobs: {}' >"$wf/pushonly.yml"
printf '%s\n' 'on: [pull_request]' 'jobs: {}' >"$wf/noname.yml"

# exp BASE FILES...: the expected workflows, space-separated.
exp() {
  local base=$1
  shift
  printf '%s\n' "$@" | python3 -I scripts/expected-workflows/expected.py --base "$base" --dir "$wf" | tr '\n' ' '
}
expect() {
  if [ "$3" = "$2" ]; then ok "$1"; else bad "$1: want [$2] got [$3]"; fi
}

expect "a docs-only change" "Always Ignore noname.yml " "$(exp main notes.md)"
expect "a change under a paths filter" "Always Filtered Ignore noname.yml " "$(exp main crates/a/x.rs docs/y.md)"
expect "a negated path does not match" "Always Ignore noname.yml " "$(exp main crates/docs-only/x.md)"
expect "paths-ignore skips a docs-only change" "Always noname.yml " "$(exp main docs/a.md)"
expect "a branches filter follows the base" "Always Branches Ignore noname.yml " "$(exp release/1 x.txt)"

# The repo's own workflows parse, and a crates change expects CI.
real=$(printf 'crates/oskac/src/main.rs\n' | python3 -I scripts/expected-workflows/expected.py --base main)
case "$real" in
  *CI*) ok "the repo's workflows parse; a crates change expects CI" ;;
  *) bad "the repo's workflows parse: got [$real]" ;;
esac

# The musl job (ticket #462) lives in CI, so a change to what it tests
# (oska-sys, oska-run, oskac) or to ci.yml itself expects CI to report.
real=$(printf '%s\n' crates/oska-sys/src/lib.rs .github/workflows/ci.yml | python3 -I scripts/expected-workflows/expected.py --base main)
if printf '%s\n' "$real" | grep -qxF CI && grep -qx '  musl:' .github/workflows/ci.yml; then
  ok "a change the musl job covers expects CI, which has the musl job"
else
  bad "the musl job: CI not expected or ci.yml has no musl job: got [$real]"
fi

# check.sh against a stub gh that answers the REST calls from fixture files.
# The stub prints $FIX/<kind>.<page>.json, or fails when there is none.
mkdir -p "$work/bin"
# shellcheck disable=SC2016 # the stub gh expands its variables when it runs
printf '%s\n' '#!/usr/bin/env bash' \
  'path=${*: -1}' \
  'page=1' \
  'case "$path" in *page=*) page=${path##*page=} ;; esac' \
  'case "$path" in' \
  '  */compare/*) kind=compare ;;' \
  '  */pulls/*/files*) kind=files ;;' \
  '  */pulls/*) kind=pr ;;' \
  '  */actions/runs*) kind=runs ;;' \
  '  */check-runs*) kind=checks ;;' \
  '  *) exit 1 ;;' \
  'esac' \
  'cat "$FIX/$kind.$page.json"' >"$work/bin/gh"
chmod +x "$work/bin/gh"

cat >"$work/mkfix.py" <<'EOF'
import json
import sys

d, behind, files, runs, checks = sys.argv[1:6]


def w(k, v):
    with open(f"{d}/{k}.json", "w") as f:
        json.dump(v, f)


w("pr.1", {"base": {"ref": "main"}, "head": {"sha": "abc123"}})
fl = [{"filename": f} for f in files.split("\n") if f]
pages = max(1, (len(fl) + 99) // 100)
for n in range(pages):
    w(f"files.{n + 1}", fl[n * 100:(n + 1) * 100])
if len(fl) % 100 == 0:
    w(f"files.{pages + 1}", [])
w("runs.1", {"workflow_runs": [{"name": r} for r in runs.split("\n") if r]})
cs = []
for line in checks.split("\n"):
    if line.strip():
        i, name, status, concl = line.split()
        cs.append({"id": int(i), "name": name.replace("_", " "), "status": status,
                   "conclusion": None if concl == "-" else concl})
w("checks.1", {"check_runs": cs})
w("compare.1", {"behind_by": int(behind)})
EOF

# mkfix DIR BEHIND FILES RUNS CHECKS: FILES and RUNS are newline lists;
# CHECKS lines are "id name status conclusion" (underscore stands for a space).
mkfix() {
  mkdir -p "$1"
  python3 -I "$work/mkfix.py" "$@"
}
# gate DIR: runs check.sh on PR 1 against fixture DIR; sets rc and out.
gate() {
  rc=0
  out=$(PATH="$work/bin:$PATH" FIX="$1" bash scripts/expected-workflows/check.sh 1 2>&1) || rc=$?
}
# verdict NAME WANT_RC WANT_TEXT: the last gate must exit WANT_RC and print WANT_TEXT.
verdict() {
  if [ "$rc" -eq "$2" ] && { [ -z "$3" ] || printf '%s\n' "$out" | grep -qF -- "$3"; }; then
    ok "$1"
  else
    bad "$1 (exit $rc, want $2 with [$3]): $out"
  fi
}

code='crates/a/x.rs'
docs='docs/agents/x.md'
all=$(printf '%s\n' "$code" | python3 -I scripts/expected-workflows/expected.py --base main)
docsall=$(printf '%s\n' "$docs" | python3 -I scripts/expected-workflows/expected.py --base main)
good='1 test_(ubuntu) completed success
2 musl_(a) completed success'

mkfix "$work/f1" 0 "$code" "$all" "$good"
gate "$work/f1"
verdict "check.sh passes when every expected workflow reported and passed" 0 ""

first=$(printf '%s\n' "$all" | head -n 1)
rest=$(printf '%s\n' "$all" | tail -n +2)
mkfix "$work/f2" 0 "$code" "$rest" "$good"
gate "$work/f2"
verdict "check.sh fails and names a workflow with no checks" 1 "MISSING  $first"

mkfix "$work/f3" 0 "$code" "$all" "1 test_(ubuntu) completed failure"
gate "$work/f3"
verdict "check.sh fails on a failed check" 1 "FAILED   test (ubuntu): failure"

mkfix "$work/f4" 0 "$code" "$all" "1 test_(ubuntu) completed cancelled"
gate "$work/f4"
verdict "check.sh fails on a cancelled check" 1 "FAILED   test (ubuntu): cancelled"

mkfix "$work/f5" 0 "$code" "$all" "1 test_(ubuntu) in_progress -"
gate "$work/f5"
verdict "check.sh fails on a pending check" 1 "PENDING  test (ubuntu)"

mkfix "$work/f6" 0 "$code" "$all" "1 musl_(a) completed skipped"
gate "$work/f6"
verdict "a skipped musl check fails when the change is not docs only" 1 "SKIPPED  musl (a)"

mkfix "$work/f6b" 0 "$code" "$all" "1 macos_(a) completed skipped
2 cross-build-compare completed skipped"
gate "$work/f6b"
verdict "skipped macos and cross-build checks pass: no pull request runs them" 0 ""

mkfix "$work/f6d" 0 "$code" "$all" "1 native-stress completed skipped"
gate "$work/f6d"
verdict "a skipped native-stress check passes: only dispatch and the schedule run it" 0 ""

mkfix "$work/f6c" 0 "$code" "$all" "1 attest completed skipped
2 sign completed skipped
3 publish completed skipped
4 tag-image completed skipped"
gate "$work/f6c"
verdict "skipped release jobs pass: only a pushed tag runs them" 0 ""

mkfix "$work/f7" 0 "$docs" "$docsall" "1 macos_(a) completed skipped
2 musl_(a) completed skipped"
gate "$work/f7"
verdict "a skipped gated check passes when the change is docs only" 0 ""

mkfix "$work/f8" 0 "$docs" "$docsall" "1 test_(ubuntu) completed skipped"
gate "$work/f8"
verdict "a skipped test check fails even when the change is docs only" 1 "SKIPPED  test (ubuntu)"

mkfix "$work/f9" 0 "$code" "$all" "1 test_(ubuntu) completed failure
2 test_(ubuntu) completed success"
gate "$work/f9"
verdict "a re-run that passed clears an earlier failure" 0 ""

mkfix "$work/f10" 0 "$code" "$all" "1 musl_(a) completed success
2 musl_(a) completed skipped"
gate "$work/f10"
verdict "a later skipped run does not hide a passed run of the same check" 0 ""

mkfix "$work/f11" 2 "$code" "$all" "$good"
gate "$work/f11"
verdict "check.sh fails when the head lacks commits of the base" 1 "STALE    the head abc123 lacks 2 commit(s) of main"

# A file name is data: shell syntax in it must not run.
# shellcheck disable=SC2016 # the file name is meant to hold a literal $(...)
evil='crates/a/x;$(touch PWNED).rs'
mkfix "$work/f12" 0 "$evil" "$all" "$good"
gate "$work/f12"
verdict "a file name with shell syntax is read as data" 0 ""
if [ -e PWNED ]; then
  rm -f PWNED
  bad "a file name with shell syntax ran a command"
else
  ok "no command ran from a file name"
fi

# More than one page of files: the second page counts, and an item on it
# that needs a workflow is seen (a docs-only first page, a code file on page 2).
many=$(for i in $(seq 1 100); do printf 'docs/agents/f%s.md\n' "$i"; done; printf 'crates/a/late.rs\n')
mkfix "$work/f13" 0 "$many" "$docsall" "1 musl_(a) completed skipped"
gate "$work/f13"
verdict "check.sh reads every page of changed files" 1 "SKIPPED  musl (a)"

exit "$fail"
