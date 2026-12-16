#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# How much of an interpreted run the C library's memory routines take, and
# how often they are called, on the machine it runs on (Linux). Spec #577,
# ticket #582: this is the aarch64 side of the memcpy question, so the
# musl build's `memcpy` and `memmove` (Arm Optimized Routines on aarch64)
# are what it looks at. Run by the `mem` job of .github/workflows/bench.yml
# on an `ubuntu-24.04-arm` runner; not part of scripts/check.sh.
#
#   scripts/bench-mem.sh <oskac executable>
#
# The program is `oskac run --interpret site/build.osk`, the workload of
# docs/research/2026-11-musl-oskac-performance.md. Three measurements, each
# printed as a Markdown table and each allowed to fail on its own (the line
# "not measured: <reason>" says why), so one missing tool does not hide the
# others:
#
#   share   `perf record` samples of one run: the share of CPU time in each
#           `mem*` symbol, and in `memcpy` plus `memmove` together
#   calls   `valgrind --tool=callgrind` call counts of each `mem*` function
#           and its share of the instructions (slow: about 10 minutes)
#   sizes   `bpftrace` uprobes on `memcpy` and `memmove`: calls by size, in
#           power-of-two buckets, from the executable's own symbols
#
# It needs perf, valgrind, bpftrace and sudo (for bpftrace and for
# perf_event_paranoid). It sets kernel.perf_event_paranoid to -1 so that perf
# samples kernel code too, which is meant for a throwaway CI runner, not a
# shared machine. It writes only to a temporary directory and, for the sample
# inputs, to site/ as scripts/bench-native.sh does.

set -euo pipefail

cd "$(dirname "$0")/.."
if [ "$#" -ne 1 ] || [ ! -x "$1" ]; then
  echo "usage: scripts/bench-mem.sh <oskac executable>" >&2
  exit 2
fi
oskac="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
# The path goes into a bpftrace program and a command that runs as root.
if ! [[ "$oskac" =~ ^[A-Za-z0-9._/+-]+$ ]]; then
  echo "bench-mem.sh: the path of oskac has characters other than letters, digits and ._/+-: $oskac" >&2
  exit 2
fi
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The interpreted site build needs the two generated inputs, as in bench-native.sh.
"$oskac" check site/build.osk >site/authority.txt || true
"$oskac" doc --format=json >site/api.json
printf '#!/bin/sh\nexec "%s" run --interpret site/build.osk >/dev/null\n' "$oskac" >"$work/run.sh"
chmod +x "$work/run.sh"

echo "oskac $("$oskac" --version | head -1 | cut -d' ' -f2), $(uname -m), interpreted site build"
echo

echo "### Share of CPU time (perf, 1 run)"
echo
if sudo sysctl -q kernel.perf_event_paranoid=-1 && perf record -F 1999 -o "$work/perf.data" -- "$work/run.sh" >/dev/null 2>"$work/perf.err"; then
  perf report -i "$work/perf.data" --no-children --sort sym -n --stdio 2>/dev/null |
    awk '
      /^ *[0-9.]+% +[0-9]+ +\[[.k]\]/ {
        sub(/%/, "", $1); pct = $1 + 0; n = $2; sym = $4
        total += pct
        if (sym ~ /^(__)?(memcpy|memmove|memset|memcmp|bcmp|memchr)/) {
          rows[++k] = sprintf("| `%s` | %d | %.2f%% |", sym, n, pct)
          if (sym ~ /^(__)?mem(cpy|move)/) cm += pct
        }
      }
      END {
        print "| Symbol | Samples | Share |"
        print "| --- | ---: | ---: |"
        for (i = 1; i <= k; i++) print rows[i]
        printf "| **`memcpy` plus `memmove`** | | **%.2f%%** |\n", cm
        printf "\nShares add up the symbols perf lists, %.1f%% of the samples.\n", total
      }'
else
  echo "not measured: perf failed: $(head -c 300 "$work/perf.err" 2>/dev/null || true)"
fi
echo

echo "### Calls and instructions (callgrind, 1 run)"
echo
# valgrind runs the program itself: it does not follow the `exec` of run.sh.
if valgrind --tool=callgrind --callgrind-out-file="$work/cg.out" "$oskac" run --interpret site/build.osk >/dev/null 2>"$work/cg.err"; then
  echo "| Function | Calls |"
  echo "| --- | ---: |"
  awk '
    /^c?fn=\(/ {
      id = $0; sub(/^c?fn=\(/, "", id); sub(/\).*/, "", id)
      name = $0; sub(/^[^)]*\) ?/, "", name)
      if (name != "") names[id] = name
      if ($0 ~ /^cfn=/) cur = id
    }
    /^calls=/ {
      split($0, a, /[= ]/)
      calls[names[cur]] += a[2]
    }
    END {
      for (f in calls) if (f ~ /mem(cpy|move|set|cmp|chr)|bcmp/) printf "| `%s` | %d |\n", f, calls[f]
    }' "$work/cg.out" | sort
  echo
  echo "Instructions, self cost (callgrind_annotate):"
  echo
  echo '```'
  # A failed annotate must not hide the sections after it.
  { callgrind_annotate --inclusive=no "$work/cg.out" 2>&1 || true; } |
    awk '/Ir/ && /file:function/ { print; next } /mem(cpy|move|set|cmp|chr)|bcmp/ { print } /PROGRAM TOTALS/ { print }' | head -20
  echo '```'
else
  echo "not measured: callgrind failed: $(head -c 300 "$work/cg.err" 2>/dev/null || true)"
fi
echo

echo "### Calls by size (bpftrace)"
echo
probes=""
for fn in memcpy memmove; do
  probes="$probes uprobe:$oskac:$fn { @${fn}_calls = count(); @${fn}_size = hist(arg2); }"
  probes="$probes uprobe:$oskac:$fn /arg2 == 1/ { @${fn}_one = count(); }"
done
# bpftrace starts the program itself (sudo cannot see the wrapper in $work), so
# the program's own output is filtered out: only the maps are kept. The
# redirects name files in $work, which the unprivileged user owns: that is the
# point, so SC2024 does not apply.
# shellcheck disable=SC2024
if sudo bpftrace -e "$probes" -c "$oskac run --interpret site/build.osk" >"$work/bt.out" 2>"$work/bt.err"; then
  echo '```'
  grep -E '^@|^\[|^\(|^$' "$work/bt.out" | cat -s
  echo '```'
else
  echo "not measured: bpftrace failed: $(head -c 300 "$work/bt.err" 2>/dev/null || true)"
fi
