#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests for sync-issue.sh against a fake `gh` that serves open issues, the
# newest commit of main and the failed jobs of a run, and logs every call
# that changes an issue.
#
#   scripts/main-red/test.sh

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

passed=0
failures=0

check() { # name expected actual
  if [ "$2" = "$3" ]; then
    passed=$((passed + 1))
  else
    failures=$((failures + 1))
    printf 'FAIL %s\n  expected: %s\n  actual:   %s\n' "$1" "$2" "$3" >&2
  fi
}

mkdir "$work/bin"
cat >"$work/bin/gh" <<'EOF2'
#!/usr/bin/env bash
case "$1 $2" in
  "issue list") cat "$FAKE_ISSUES" ;;
  "api repos/x/y/commits/main") echo "$FAKE_TIP" ;;
  "api repos/x/y/check-runs/"*) echo "$FAKE_TIMEOUT" ;;
  api*)
    case "$*" in
      *join*) echo "lint, test (ubuntu-latest, tests, rest-1)" ;;
      *cancelled*) [ -z "$FAKE_CANCELLED" ] || printf '%s\n' "$FAKE_CANCELLED" ;;
    esac ;;
  *) printf '%s\n' "$*" >>"$FAKE_LOG" ;;
esac
EOF2
chmod +x "$work/bin/gh"

a=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
b=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
url=https://github.com/x/y/actions/runs/123

# run <workflow> <event> <conclusion> <sha> <open number or ""> <main tip>; prints the first logged call.
run() {
  if [ -n "$5" ]; then
    printf '%s\n' "$5" >"$work/issues"
  else
    : >"$work/issues"
  fi
  : >"$work/log"
  PATH="$work/bin:$PATH" GH_REPO=x/y FAKE_ISSUES="$work/issues" FAKE_LOG="$work/log" FAKE_TIP="$6" \
    FAKE_CANCELLED="${FAKE_CANCELLED:-}" FAKE_TIMEOUT="${FAKE_TIMEOUT:-0}" \
    "$here/sync-issue.sh" "$1" "$2" "$3" "$url" "$4" >/dev/null
  head -n 1 "$work/log" | cut -c1-60
}

check "red, no issue: opens one" "issue create --title Main is red: CI --body \`main\` is red: a" \
  "$(run CI push failure $a '' $a)"
check "the issue names the failed jobs" "yes" \
  "$(grep -q 'lint, test (ubuntu-latest, tests, rest-1)' "$work/log" && echo yes || echo no)"
check "red, issue open: comments, no second issue" "issue comment 7 --body Still red." \
  "$(run CI push failure $a 7 $a)"
check "green on the newest commit: closes" "issue close 7 --comment Green again: CI passed on the newest" \
  "$(run CI push success $a 7 $a)"
check "green on an older commit: nothing" "" "$(run CI push success $a 7 $b)"
check "green, no issue: nothing" "" "$(run CI push success $a '' $a)"
check "a scheduled green does not close" "" "$(run CI schedule success $a 7 $a)"
check "scheduled red: its own title" "issue create --title Main is red: CI (scheduled) --body \`mai" \
  "$(run CI schedule failure $a '' $a)"
check "cancelled, no job timed out: nothing" "" "$(run CI push cancelled $a 7 $a)"
check "cancelled, jobs cancelled without a timeout (replaced run): nothing" "" \
  "$(FAKE_CANCELLED=$'55\ttest (rest-4)' FAKE_TIMEOUT=0 run Windows push cancelled $a '' $a)"
check "cancelled by a time limit: opens the issue" "issue create --title Main is red: Windows --body \`main\` is r" \
  "$(FAKE_CANCELLED=$'55\ttest (rest-4)' FAKE_TIMEOUT=1 run Windows push cancelled $a '' $a)"
check "the issue names the timed out job" "yes" \
  "$(grep -q 'Timed out (hit the time limit): test (rest-4)' "$work/log" && echo yes || echo no)"
check "cancelled by a time limit, issue open: comments" "issue comment 7 --body Still red." \
  "$(FAKE_CANCELLED=$'55\ttest (rest-4)' FAKE_TIMEOUT=1 run Windows push cancelled $a 7 $a)"
check "skipped: nothing" "" "$(run CI push skipped $a '' $a)"
check "a pull request event: nothing" "" "$(run CI pull_request failure $a '' $a)"

if PATH="$work/bin:$PATH" GH_REPO=x/y "$here/sync-issue.sh" 'CI; rm' push failure "$url" "$a" >/dev/null 2>&1; then
  check "a hostile workflow name is refused" "refused" "ran"
else
  check "a hostile workflow name is refused" "refused" "refused"
fi
if PATH="$work/bin:$PATH" GH_REPO=x/y "$here/sync-issue.sh" CI push failure 'https://evil.example/actions/runs/1' "$a" >/dev/null 2>&1; then
  check "a foreign run url is refused" "refused" "ran"
else
  check "a foreign run url is refused" "refused" "refused"
fi
if PATH="$work/bin:$PATH" GH_REPO=x/y "$here/sync-issue.sh" CI push failure "$url" 'abc; id' >/dev/null 2>&1; then
  check "a bad sha is refused" "refused" "ran"
else
  check "a bad sha is refused" "refused" "refused"
fi

printf '%d passed, %d failed\n' "$passed" "$failures"
[ "$failures" -eq 0 ]
