#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# One shard of a CI job's cargo tests. CI runs the tests of the musl, Linux
# and macOS jobs as parallel shards, so a pull request waits for the slowest
# shard, not for every test. Every test runs in exactly one shard of its set,
# so splitting drops no test.
#
#   scripts/test-shard.sh SET SHARD           run the shard's tests
#   scripts/test-shard.sh SET SHARD --plan    print what it would run, run nothing
#   scripts/test-shard.sh --sets              print "SET SHARD", one pair a line
#
# A SET is one CI job's tests:
#   musl   oska-sys, oska-run and part of oskac, built for $TARGET (the musl
#          target; ci.yml sets it)
#   linux  every test of the workspace, for the host (the Linux test jobs)
#   macos  the tests of oskac (the macOS jobs)
#   windows  every test of oska-run and oskac (the Windows job)
#   confinement  oska-sys and oska-run, for the host (confinement.yml)
#
# A plan is one line a target: "PACKAGE lib", "PACKAGE bins", "PACKAGE doc",
# "PACKAGE test NAME", "PACKAGE test site/K" or "oskac test native_tests/K" (K of the SITE_SPLIT slices of
# oska-run's tests/site.rs, the slowest test binary, by position in its sorted
# test list). The shard `rest` of a set holds, by exclusion, every target that
# no other shard names, so a new test file lands in `rest` with no change
# here. native_tests/K is slice K of the CORPUS_SPLIT slices of the corpus
# cases of oskac's native_tests (OSKA_CORPUS_PART in the test); slice 0 also
# runs the file's other tests. A set may name `rest-1`, `rest-2` (and `rest-3` on Linux, Confinement, musl and Windows, `rest-4` on Linux, musl and Windows, `rest-5` and `rest-6` on musl)
# instead (rest_split_of of them: 6 on musl, 4 on Windows and Linux, 3 on Confinement): each takes every N-th of
# those leftover targets, by position. `all` runs the whole set in one shard (the macOS arm64 job).
# ci.yml's matrices name the same shards as `--sets`;
# scripts/test-shard/test.sh checks that every target runs exactly once.

set -euo pipefail

cd "$(dirname "$0")/.."

SITE_SPLIT=3
# The leftover targets of a set are split into this many `rest-K` shards:
# 6 on musl, 4 on Windows and Linux, 3 on Confinement, 2 elsewhere (rest_split_of).
rest_split_of() { # SET
  case $1 in musl) echo 6 ;; windows | linux) echo 4 ;; confinement) echo 3 ;; *) echo 2 ;; esac
}
# macOS and Linux: the corpus cases of native_tests run in this many slices.
CORPUS_SPLIT=3

# The shards of each set, then each shard's heavy targets, "PACKAGE:NAME".
shards_of() {
  case $1 in
    musl) echo "site-0 site-1 site-2 sites-1 sites-2 acme rest-1 rest-2 rest-3 rest-4 rest-5 rest-6 all" ;;
    linux) echo "site native-1 native-2 acme rest-1 rest-2 rest-3 rest-4 all" ;;
    macos) echo "native-1 native-2 rest-1 rest-2 all" ;;
    windows) echo "native heavy rest-1 rest-2 rest-3 rest-4 all" ;;
    confinement) echo "acme rest-1 rest-2 rest-3 all" ;;
    *) return 1 ;;
  esac
}
heavy_of() { # SET SHARD
  case "$1 $2" in
    # The musl shards, balanced from CI of PR #1161 (head 71c7d6e2; seconds a
    # binary with its build). The slowest binaries of the set are acme_issue
    # 421 s, ecdsa_sign 430 s, acme_core 342 s, store_snapshot 331 s,
    # site_api 160 s, acme_eab 134 s, site_links 128 s and acme_storage 120 s;
    # in `rest` they are x509_csr 111 s, text_toolkit 66 s, regex_limits 65 s,
    # std_math_exact 55 s, scopes 53 s and float_text 48 s, and the oska-run
    # doc tests 79 s. `rest` and `sites-1` alone took 27 and 21 minutes of the
    # 30-minute job limit, so the pinned shards hold some 14 minutes of
    # binaries each, and `rest` runs as three shards of some 10 minutes.
    # The store mode and compression tests (spec #1072) are pinned too, from
    # the CI of that spec (musl seconds: store_authenticated 241, store_mode
    # 197, store_plain 173, store_compress_snapshot 171, store_compress_batch
    # 130; on x86_64 96, 67, 64, 74 and 54), spread over the rest shards.
    "musl sites-1") echo "oska-run:acme_issue oska-run:site_api oska-run:site_home oska-run:site_meta oska-run:store_log" ;;
    "musl sites-2") echo "oska-run:store_snapshot oska-run:site_links oska-run:site_corpus oska-run:site_compliance oska-run:acme_storage oska-run:store_sealed" ;;
    "musl acme") echo "oska-run:acme_core oska-run:ecdsa_sign oska-run:jws oska-run:acme_renewal" ;;
    # Pinned to rest shards to even them out: the other leftover targets
    # alternate by position, as on Windows. Rebalanced 2026-12-08 from the CI
    # logs of main (run 48011597506 and 47985970356, per-binary seconds): the
    # store tests had grown (store_hardening 395 s, store_checkpoint 224 s,
    # store_batch 222 s, store_snapshot_checkpoint 217 s, store_queries 194 s)
    # and `musl rest-2` ran into the 30-minute limit. Every binary of 30 s or
    # more is pinned (a name that exists in two crates, in both), largest
    # first to the lightest shard, from the mean of five CI runs, so the
    # three shards hold some 22 minutes of binaries each. A slow runner takes
    # 1.4 times that, which is why the musl job has 45 minutes (ci.yml).
    # Rebalanced 2026-12-09 for the spec #1045 store tests (segments, offset
    # index, merge, hint files: about 25 more binaries of 40 to 630 s each)
    # and a fifth shard: with three, `musl rest-2` and `rest-3` ran into the
    # 45-minute limit, and with four `rest-1` did. Binary seconds are from the
    # CI logs of that spec's PR (run 48315759662, musl rest-1 to rest-4); about
    # 7100 s of binaries, pinned largest first to the lightest of five shards,
    # some 24 minutes each. The other leftover targets alternate by position.
    # The store mode and compression tests of spec #1072 (above) were added to
    # the five shards one each, from their musl seconds: store_authenticated to
    # rest-1, store_mode to rest-2, store_plain to rest-3, store_compress_snapshot to
    # rest-4 and store_compress_batch to rest-5, some 3 minutes more in each.
    # 2026-12-21, from the CI logs of main run 50700300108 (musl seconds of
    # test binaries per shard: rest-1 2129, rest-2 1000, rest-3 1806, rest-4
    # 2150, rest-5 2309; the shards took 39, 19, 33, 39 and 42 minutes of the
    # 45): every store test binary of 85 s or more that was left to the
    # round-robin is pinned where it ran, and store_tools, store_changes and
    # store_restore move to rest-2, which had room. Estimated afterwards: 1951,
    # 1766, 1724, 1989 and 1956 s.
    # 2026-12-21 (second re-pin): the first one did not hold. Main run
    # 50729444754 took rest-1 45 (cancelled), rest-2 42, rest-5 35, rest-3 27
    # and rest-4 24 minutes, although the estimate had them level: the same
    # binary took 20 to 70 % longer on one runner than on another (store_mode
    # 184 s, then 309 s). So this pins every binary of 60 s or more, 44 of
    # them, largest first to the lightest shard by the mean of the two runs
    # (about 9400 s of binaries in all). Balance cannot make a shard safe
    # against a slow runner; that is a matter of the shard count and the
    # timeout (ci.yml).
    # 2026-12-22 (a sixth shard): Adam chose a sixth rest shard and a
    # 60-minute limit for the musl job, because balance cannot make a shard
    # safe against a slow runner (the same binary took 20 to 70 % longer on
    # one runner than on another; rest-1 passed at 44 min 52 s of 45 and was
    # cancelled at 45 on two other runs). The 44 binaries of 60 s or more are
    # pinned again, largest first to the lightest of six shards, by the mean
    # of two main runs (about 9500 s of binaries in all, some 1600 s a shard).
    "musl rest-1") echo "oska-run:store_segments oska-run:store_segment_merge_checkpoint oska-run:store_hint_sweeps oska-run:http_post oska-run:core oska-run:store_format_version oska-run:set_core oska-run:data oska-run:store_upgrade oska-run:store_attacks oska-run:store_changes oska-run:store_revisions oska-run:x509_csr oska-run:store_mode_segments oska-run:store_subject_keys oska-run:text_toolkit oska-run:scopes" ;;
    "musl rest-2") echo "oska-run:store_query_paging oska-run:store_hint_merge oska-run:store_queries oska-run:store_key_replace oska-sys:wording oska-run:std_math_int oska-run:file_ops oska-sys:mem_symbols oska-run:store_hardening_sweeps oska-run:store_batch oska-run:store_history_format oska-run:store_restore oska-run:store_handle_prefix oska-run:store_redaction oska-run:store_history oska-run:store_snapshot_checkpoint oska-run:store_segment_merge_crash" ;;
    "musl rest-3") echo "oska-run:store_merge_review oska-run:store_hint_files oska-run:store_snapshot_policy oska-run:bytes_ops oska-run:postconditions oska-run:store_report oska-run:store_tools oska-run:store_compress_batch oska-run:store_batch_history oska-run:acme_eab oska-run:store_agent_subkeys oska-run:store_hint_writer oska-run:store_index_ordered" ;;
    "musl rest-4") echo "oska-run:store_streaming_replay oska-run:store_batch_segments oska-run:store_segments_crash oska-sys:wording_by_code oska-run:std_math_float oska-run:oska_core_closures oska-run:errors oska-run:store_checkpoint oska-run:store_retention oska-run:store_mode oska-run:store_migrate oska-run:store_handle_inbox oska-run:store_hint_crash oska-run:store_export oska-run:float_text" ;;
    "musl rest-5") echo "oska-run:store_index_hash oska-run:store_hardening oska-run:store_snapshot_policy_crash oska-run:store_plain oska-run:store_explain oska-run:store_tools_approval oska-run:store_snapshot_crash_recover oska-run:store_receipts oska-run:store_hint_attacks oska-run:store_segment_merge oska-run:store_labels" ;;
    "musl rest-6") echo "oska-run:store_authenticated oska-run:store_compress_snapshot oska-run:store_projection oska-run:store_hint_merge_crash oska-run:store_schema oska-run:store_offset_index oska-run:regex_limits oska-run:std_math_exact" ;;
    # The ACME tests (spec #824) are some 10 minutes of test binaries, more
    # than the two `rest` shards could take on with their own 14 minutes.
    "linux acme") echo "oska-run:acme_core oska-run:acme_eab oska-run:acme_issue oska-run:acme_renewal oska-run:acme_storage oska-run:ecdsa_sign oska-run:jws" ;;
    "linux site") echo "oska-run:site oska-run:site_api oska-run:site_links oska-run:site_corpus oska-run:site_compliance oska-run:site_home oska-run:site_meta" ;;
    # Linux `rest` is some 96 minutes of test binaries, one after another
    # (mean of x86_64 and arm, 2026-12-24: 5,749 s), so it runs as four
    # shards of some 24 minutes of tests each. With three, `rest-2` took 36
    # minutes on arm and was cancelled at the 45-minute limit on x86_64, and
    # `rest-1` took 43, with the tests of spec #1222 still to add; the same
    # binary runs 20 to 70 % slower on some runners, so a shard needs room
    # for that. Binary seconds are from the logs of PR #1414's last run
    # (rest-1 to rest-3, x86_64 and arm; "Running ... finished in" lines).
    # Every binary of 30 s or more is pinned (57 of 564), by the longest first
    # onto the shard with the least time, after the leftover targets, which
    # alternate by position and add some 11 minutes to each shard.
    "linux rest-1") echo "oskac:native_sockets oska-run:store_mode oskac:native_tls oska-run:store_mode_segments oskac:native_ints oska-run:store_snapshot_checkpoint oska-run:store_retention oska-run:store_hardening_fuzz oska-run:store_hardening oska-run:store_handle_prefix oska-run:native_arrays oska-run:store_schema oska-run:store_log" ;;
    "linux rest-2") echo "oska-run:store_authenticated oskac:front_door oska-run:lean_reference oska-run:store_explain oska-run:store_tools oska-run:store_restore oska-run:std_math_exact oska-run:store_migrate oska-run:store_tools_approval oska-run:store_redaction oskac:native_conversions oska-run:store_subject_keys oska-run:store_history oskac:native_p256" ;;
    "linux rest-3") echo "oska-run:store_compress_snapshot oska-run:store_history_format oska-run:regex_limits oska-run:store_revisions oska-run:store_hardening_sweeps oska-run:text_toolkit oska-run:scopes oskac:native_contracts oskac:native_http oska-run:store_sealed oska-run:store_hardening_model oskac:native_bitwise oska-run:bytes_ops oska-run:store_streaming_memory" ;;
    "linux rest-4") echo "oska-run:x509_csr oska-run:store_plain oska-run:store_changes oska-run:store_compress_batch oska-run:store_agent_subkeys oska-run:store_projection oska-run:store_hardening_checkpoint oska-run:float_text oskac:self_check oskac:guides oska-run:store_queries oskac:native_memory oskac:native_x509 oska-run:store_batch oskac:native_tasks" ;;
    # Linux `native`: some 490 s of tests in 7 binaries (CI run 45908735193),
    # in two shards of about 250 s each; the native_tests corpus cases run in
    # the same CORPUS_SPLIT slices as on macOS.
    "linux native-1") echo "oskac:native_tests/0 oskac:native_prelude" ;;
    "linux native-2") echo "oskac:native_tests/1 oskac:native_tests/2 oskac:native_corpus oskac:run_limits oskac:run_limits_steps_native oskac:build_cache oskac:native_sshsig" ;;
    # The Confinement workflow (oska-sys and oska-run on the host, on five
    # machines, 60 minutes a job): the whole of it passed 47 to 58 minutes on
    # an Arm or Intel runner and ran out of time on the store tests of spec
    # #1045. The ACME tests are one shard, the rest are three.
    "confinement acme") echo "oska-run:acme_core oska-run:acme_eab oska-run:acme_issue oska-run:acme_renewal oska-run:acme_storage oska-run:ecdsa_sign oska-run:jws" ;;
    "windows native") echo "oskac:native_tests" ;;
    "windows heavy") echo "oskac:native_prelude oskac:native_corpus oskac:native_tls oskac:native_ints" ;;
    "macos native-1") echo "oskac:native_prelude oskac:native_data oskac:native_system_calls oskac:native_tests/0" ;;
    "macos native-2") echo "oskac:native_tests/1 oskac:native_tests/2 oskac:run_limits oskac:run_limits_steps_native" ;;
  esac
}
# Targets that a shard of a set splits by position: "PACKAGE:NAME".
split_of() { [ "$1" = musl ] && echo "oska-run:site"; }

# Every target of a set, one "PACKAGE KIND NAME" line each: what `all` and,
# less the heavy ones, `rest` run.
universe() { # SET
  local dir pkg f
  case $1 in
    musl) set -- oska-sys oska-run ;;
    macos) set -- oskac ;;
    confinement) set -- oska-sys oska-run ;;
    windows) set -- oska-run oskac ;;
    *) mapfile -t pkgs < <(ls crates); set -- "${pkgs[@]}" ;;
  esac
  for pkg in "$@"; do
    dir=crates/$pkg
    [ -f "$dir/src/lib.rs" ] && printf '%s lib\n%s doc\n' "$pkg" "$pkg"
    [ -f "$dir/src/main.rs" ] && printf '%s bins\n' "$pkg"
    for f in "$dir"/tests/*.rs; do
      [ -e "$f" ] && printf '%s test %s\n' "$pkg" "$(basename "$f" .rs)"
    done
  done
}

plan() { # SET SHARD
  local set=$1 shard=$2 h pkg kind name
  case $shard in
    site-[0-9]*)
      echo "oska-run test site/${shard#site-}"
      return
      ;;
  esac
  case $shard in all | rest | rest-[0-9]*) is_rest=1 ;; *) is_rest= ;; esac
  if [ -n "$is_rest" ]; then
    local all s heavy=" " n=0
    for s in $(shards_of "$set"); do
      case $s in all | rest) continue ;; esac
      for h in $(heavy_of "$set" "$s"); do heavy="$heavy${h%%/*} "; done
    done
    for h in $(split_of "$set"); do heavy="$heavy$h "; done
    all=$(universe "$set")
    if [ "$set" = musl ]; then
      # oskac: only the differential suite and its own unit tests run on musl.
      all="$all"$'\n'"oskac test native_files"$'\n'"oskac test native_files_swaps"$'\n'"oskac test native_parity"$'\n'"oskac test native_default"$'\n'"oskac bins"
    fi
    # A rest-K shard first runs the targets pinned to it.
    case $shard in rest-[0-9]*)
      for h in $(heavy_of "$set" "$shard"); do echo "${h%%:*} test ${h#*:}"; done
      ;;
    esac
    while read -r pkg kind name; do
      [ -n "$pkg" ] || continue
      if [ "$kind" = test ] && [ "$shard" != all ]; then
        case "$heavy" in *" $pkg:$name "*) continue ;; esac
      fi
      if [ "$shard" != all ] && [ "$shard" != rest ]; then
        # rest-K: the K-th of the N slices of what is left, by position.
        n=$((n + 1))
        [ $(((n - 1) % $(rest_split_of "$set"))) -eq $((${shard#rest-} - 1)) ] || continue
      fi
      echo "$pkg $kind${name:+ $name}"
    done <<<"$all"
    return
  fi
  for h in $(heavy_of "$set" "$shard"); do
    echo "${h%%:*} test ${h#*:}"
  done
}

usage() { echo "usage: scripts/test-shard.sh SET SHARD [--plan] | --sets" >&2; exit 2; }

if [ "${1:-}" = --sets ]; then
  for set in musl linux macos windows confinement; do
    for shard in $(shards_of "$set"); do echo "$set $shard"; done
  done
  exit 0
fi
[ $# -ge 2 ] || usage
set=$1 shard=$2 mode=${3:-run}
[ "$mode" = run ] || [ "$mode" = --plan ] || usage
case " $(shards_of "$set" 2>/dev/null || true) " in *" $shard "*) ;; *) echo "unknown set or shard: $set $shard" >&2; exit 2 ;; esac

# OSKA_SHARD_LINES: a plan of the same lines, in place of the shard's own.
# scripts/coverage-plan.py cuts the linux set into finer pieces than CI's
# shards, which the instrumented coverage run needs (spec "Add coverage
# reports to merges"). Not for CI's own shards.
if [ -n "${OSKA_SHARD_LINES:-}" ]; then
  lines=$OSKA_SHARD_LINES
else
  lines=$(plan "$set" "$shard")
fi
if [ "$mode" = --plan ]; then
  printf '%s\n' "$lines"
  exit 0
fi

# Each cargo invocation is timed, and the slowest print when the shard ends,
# however it ends (spec #1211): a shard that CI kills at its time limit then
# names what it was running, so a timeout is a signal and not a bare cancel.
run_times=   # "SECONDS DESCRIPTION" per finished invocation
running=     # the invocation in progress, if any
report_times() {
  local rc=$? out=''
  trap - EXIT
  [ -z "$run_times" ] || out+=$'\n'"Slowest cargo test runs of $set $shard:"$'\n'$(printf '%s' "$run_times" | sort -rn -k1,1 -s | head -n 5 | while read -r took name; do printf '  %5ss  %s\n' "$took" "$name"; done)
  [ -z "$running" ] || out+=$'\n'"Stopped while running (after $((SECONDS - running_from))s): $running"
  if [ -n "$out" ]; then
    printf '%s\n' "$out"
    [ -z "${GITHUB_STEP_SUMMARY:-}" ] || printf '%s\n' "$out" >>"$GITHUB_STEP_SUMMARY"
  fi
  exit "$rc"
}
trap report_times EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
running_from=0

cargo_test() {
  local rc=0 desc="$*"
  running=$desc
  running_from=$SECONDS
  if [ "$set" = musl ]; then
    : "${TARGET:?TARGET must name the musl target}"
    cargo test --locked --no-fail-fast --target "$TARGET" "$@" || rc=$?
  else
    cargo test --locked --no-fail-fast "$@" || rc=$?
  fi
  run_times+="$((SECONDS - running_from)) $desc"$'\n'
  running=
  return "$rc"
}

# One cargo invocation for each package's lib, bins and test files; doc tests
# (which cannot share an invocation) and the position-split site.rs apart.
run_package() { # PACKAGE LINES
  local pkg=$1 lines=$2 flags=() p kind name
  while read -r p kind name; do
    [ "$p" = "$pkg" ] || continue
    case $kind in
      lib) flags+=(--lib) ;;
      bins) flags+=(--bins) ;;
      test)
        case $name in
          site/*) run_site "${name#site/}" ;;
          native_tests/*) run_corpus "${name#native_tests/}" ;;
          *) flags+=(--test "$name") ;;
        esac
        ;;
      doc) cargo_test -p "$pkg" --doc ;;
    esac
  done <<<"$lines"
  [ ${#flags[@]} -eq 0 ] || cargo_test -p "$pkg" "${flags[@]}"
}

# Slice K of the corpus cases (see CORPUS_SPLIT). Slice 0 runs the whole file,
# its other tests too; the others only the three corpus tests.
run_corpus() { # K
  local k=$1
  export OSKA_CORPUS_PART="$k/$CORPUS_SPLIT"
  if [ "$k" -eq 0 ]; then
    cargo_test -p oskac --test native_tests
  else
    cargo_test -p oskac --test native_tests -- every_test_bearing_
  fi
  unset OSKA_CORPUS_PART
}

run_site() { # K
  local k=$1 all names=() i
  mapfile -t all < <(cargo_test -p oska-run --test site -- --list 2>/dev/null | sed -n 's/: test$//p' | sort)
  for i in "${!all[@]}"; do
    [ $((i % SITE_SPLIT)) -eq "$k" ] && names+=("${all[$i]}")
  done
  [ ${#names[@]} -gt 0 ] || { echo "no site.rs tests listed for slice $k" >&2; exit 1; }
  cargo_test -p oska-run --test site -- --exact "${names[@]}"
}

for pkg in $(printf '%s\n' "$lines" | awk '{print $1}' | awk '!s[$0]++'); do
  run_package "$pkg" "$lines"
done
