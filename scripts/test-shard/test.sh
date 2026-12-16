#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests for scripts/test-shard.sh: in every set, each test target of the set
# runs in exactly one shard (the position-split site.rs counts once, with all
# its slices), so splitting a CI job drops no test and runs none twice; and
# the shards that ci.yml names are the ones the script has.
#
#   scripts/test-shard/test.sh

set -euo pipefail

cd "$(dirname "$0")/../.."

passed=0
failures=0
ok() { printf 'ok   %s\n' "$1"; passed=$((passed + 1)); }
bad() { printf 'FAIL %s: %s\n' "$1" "$2"; failures=$((failures + 1)); }

split=$(grep '^SITE_SPLIT=' scripts/test-shard.sh | cut -d= -f2)
corpus=$(grep '^CORPUS_SPLIT=' scripts/test-shard.sh | cut -d= -f2)

for set in musl linux macos windows confinement; do
  # Each shard but `all`, one "PACKAGE KIND NAME" line a target; a site slice
  # is "oska-run test site/K".
  got=$(for shard in $(scripts/test-shard.sh --sets | awk -v s="$set" '$1 == s && $2 != "all" {print $2}'); do
    scripts/test-shard.sh "$set" "$shard" --plan
  done | sort)
  # `all` is the whole set: what every shard must add up to. Its site.rs is
  # one target, so the slices are folded back into it.
  want=$(scripts/test-shard.sh "$set" all --plan | sort)
  folded=$(printf '%s\n' "$got" | sed -e 's|^\(oska-run test site\)/[0-9]*$|\1|' -e 's|^\(oskac test native_tests\)/[0-9]*$|\1|' | sort | uniq -c | awk '{c=$1; $1=""; sub(/^ /,""); print c "\t" $0}')
  slices=$(printf '%s\n' "$got" | grep -c '^oska-run test site/' || true)
  extra=$(printf '%s\n' "$folded" | awk -F'\t' -v n="$split" -v c="$corpus" -v set="$set" '
    { want = ($2 == "oska-run test site" && set == "musl") ? n : (($2 == "oskac test native_tests" && (set == "macos" || set == "linux")) ? c : 1); if ($1 != want) print $0 }')
  if [ -n "$extra" ]; then
    bad "$set: each target runs once" "run more or fewer times than once: $extra"
  else
    ok "$set: each target runs exactly once"
  fi
  seen=$(printf '%s\n' "$folded" | awk -F'\t' '{print $2}' | sort)
  if [ "$seen" = "$want" ]; then
    ok "$set: the shards run every target of the set"
  else
    bad "$set: shards cover the set" "differs: $(diff <(printf '%s\n' "$want") <(printf '%s\n' "$seen") | tr '\n' ' ')"
  fi
  if [ "$set" = musl ] && [ "$slices" -ne "$split" ]; then
    bad "musl: the site.rs slices" "$slices slices, want $split"
  fi
done

# Every test file of oska-sys, oska-run and oskac (macos, linux) is in a plan.
# The plan is read once into a variable: `grep -q` quitting early on a pipe
# would end the plan script with SIGPIPE, and `pipefail` would call that a miss.
linux_plan=$(scripts/test-shard.sh linux all --plan)
for f in crates/oska-run/tests/*.rs crates/oska-sys/tests/*.rs crates/oskac/tests/*.rs; do
  n=$(basename "$f" .rs)
  if ! grep -q " test $n\$" <<<"$linux_plan"; then
    bad "linux: every test file is a target" "$n is in no plan"
  fi
done
ok "linux: every test file of the crates is a target"

# ci.yml (windows.yml for windows) names each shard of every set, and none the script lacks: a line
# `# shards SET: a b c` above each matrix lists them.
for set in musl linux macos windows confinement; do
  want=$(scripts/test-shard.sh --sets | awk -v s="$set" '$1 == s && $2 != "all" {print $2}' | sort | tr '\n' ' ')
  wf=.github/workflows/ci.yml
  [ "$set" = macos ] && wf=.github/workflows/macos.yml
  [ "$set" = windows ] && wf=.github/workflows/windows.yml
  [ "$set" = confinement ] && wf=.github/workflows/confinement.yml
  have=$(sed -n "s/^ *# shards $set: //p" "$wf" | tr ' ' '\n' | sort | tr '\n' ' ')
  if [ "$want" = "$have" ]; then
    ok "$set: its workflow names every shard"
  else
    bad "$set: its workflow names every shard" "script: $want; workflow: $have"
  fi
done
if scripts/test-shard.sh bogus rest --plan 2>/dev/null; then
  bad "a bad set fails" "it ran"
else
  ok "a bad set fails"
fi

# scripts/coverage-plan.py cuts the linux set finer for the Coverage workflow:
# its jobs together must run every target of the set once (native_tests in
# its three slices, as one target).
want=$(scripts/test-shard.sh linux all --plan | sort)
got=$(python3 -I scripts/coverage-plan.py | python3 -I -c 'import json, sys
for job in json.load(sys.stdin):
    print(job["lines"])' | grep -v '^$' | sed 's|^\(oskac test native_tests\)/[0-9]*$|\1|' | sort | uniq)
count=$(python3 -I scripts/coverage-plan.py | python3 -I -c 'import json, sys
print(sum(len(j["lines"].splitlines()) for j in json.load(sys.stdin)))')
all=$(scripts/test-shard.sh linux all --plan | wc -l)
if [ "$want" = "$got" ] && [ "$count" -eq $((all + 2)) ]; then
  ok "coverage plan: each linux target runs exactly once"
else
  bad "coverage plan: each linux target runs exactly once" "targets differ, or run more than once ($count lines, $all targets)"
fi

# Timing (spec #1211): a shard prints its slowest cargo test runs, keeps a
# failing run's exit status, and names the run it was in when it was stopped.
# A stub cargo stands in for the real one.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat >"$tmp/cargo" <<'STUB'
#!/bin/sh
case "$*" in
  *oska-sys*) sleep 1 ;;
  *oska-eval*) exit 101 ;;
  *oska-check*) kill -TERM "$PPID"; sleep 1 ;;
esac
STUB
chmod +x "$tmp/cargo"
out=$(PATH="$tmp:$PATH" OSKA_SHARD_LINES=$'oska-sys lib\noska-run lib' scripts/test-shard.sh linux rest-1 2>&1) || true
if printf '%s\n' "$out" | grep -q 'Slowest cargo test runs of linux rest-1:' && printf '%s\n' "$out" | grep -q -- '-p oska-sys --lib'; then
  ok "a shard prints its slowest cargo test runs"
else
  bad "a shard prints its slowest cargo test runs" "$out"
fi
rc=0
out=$(PATH="$tmp:$PATH" OSKA_SHARD_LINES='oska-eval lib' scripts/test-shard.sh linux rest-1 2>&1) || rc=$?
if [ "$rc" -eq 101 ] && printf '%s\n' "$out" | grep -q 'Slowest cargo test runs'; then
  ok "a failing run keeps its exit status and still prints the timings"
else
  bad "a failing run keeps its exit status" "rc=$rc $out"
fi
rc=0
out=$(PATH="$tmp:$PATH" OSKA_SHARD_LINES='oska-check lib' scripts/test-shard.sh linux rest-1 2>&1) || rc=$?
if [ "$rc" -eq 143 ] && printf '%s\n' "$out" | grep -q 'Stopped while running (after [0-9]*s): -p oska-check --lib'; then
  ok "a stopped shard names the run it was in"
else
  bad "a stopped shard names the run it was in" "rc=$rc $out"
fi

printf '\n%s passed, %s failed\n' "$passed" "$failures"
[ "$failures" -eq 0 ]
