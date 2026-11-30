#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The WASM column of the differential corpus (spec #974, ticket #982): build
# every corpus program for wasm32, run the module on Wasmtime, run the same
# program on the interpreter, and require the same stdout, stderr (a panic's
# report included) and exit code, byte for byte (ADR 0011, ADR 0014):
#
#   scripts/wasmtime/differential.sh OSKAC WASMTIME [repo-root]
#
# The corpus is the one of scripts/cross-build/manifest.sh. Its programs that
# no target builds, because the checker rejects them on purpose
# (scripts/cross-build/refused.txt), are skipped here. A program that
# `oskac build --target wasm32` refuses while the target is growing, or for
# a capability in the refused set (ADR 0047), is listed in
# scripts/wasmtime/refused.txt as `PROGRAM CODE`. The list must be exact: a
# listed program that now builds, one that is refused with another code, an
# unlisted program that fails to build, and a listed name that is no corpus
# program all fail. Programs run from the repository root, with the root as
# the module's one pre-opened directory, no standard input and no
# arguments, and at most 60 seconds each. A file a run leaves in the root is
# removed before the next run, so the two runs of a program see the same tree.

set -euo pipefail
shopt -s nullglob

if [ $# -lt 2 ] || [ $# -gt 3 ]; then
  echo "usage: scripts/wasmtime/differential.sh OSKAC WASMTIME [repo-root]" >&2
  exit 2
fi
oskac=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
wasmtime=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
root=$(cd "${3:-$(dirname "$0")/../..}" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

list=scripts/wasmtime/refused.txt
nobuild=scripts/cross-build/refused.txt
for file in "$list" "$nobuild"; do
  if [ ! -f "$root/$file" ]; then
    echo "differential.sh: $file is missing" >&2
    exit 1
  fi
done
strip() { sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$root/$1"; }
expected=$(strip "$list")
rejected=$(strip "$nobuild" | awk '{ print $1 }')

corpus() {
  cd "$root"
  for file in examples/*.osk crates/oskac/tests/fixtures/*.osk \
    crates/oskac/tests/fixtures/secret_crypto/*.osk site/build.osk; do
    printf '%s\n' "$file"
  done
  for manifest in examples/*/oska.toml crates/oskac/tests/fixtures/packages/*/oska.toml; do
    dirname "$manifest"
  done
}
programs=$(corpus | LC_ALL=C sort)

# The files a run leaves in the repository root (a program that writes, such
# as the store example, does), so that each of the two runs of a program
# starts from the same tree: untracked files that appeared since `before`
# are removed, and the directories they leave empty. Without git there is
# nothing to compare, and nothing is removed.
untracked() {
  { git -C "$root" ls-files --others --exclude-standard 2>/dev/null || true; } | LC_ALL=C sort
}
clean_since() {
  local before=$1 file
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    rm -f -- "$root/$file"
    rmdir -p --ignore-fail-on-non-empty -- "$root/$(dirname "$file")" 2>/dev/null || true
  done < <(comm -13 <(printf '%s\n' "$before") <(untracked))
}

errors=()
compared=0
refused=0
while IFS= read -r program; do
  if grep -qxF -- "$program" <<<"$rejected"; then
    continue
  fi
  code=$(awk -v p="$program" '$1 == p { print $2 }' <<<"$expected")
  module="$work/module.wasm"
  rm -f "$module"
  # Built from the repository root by its relative path, so a panic site's
  # path is the one the interpreter prints.
  if ! (cd "$root" && "$oskac" build "$program" --target wasm32 -o "$module" >/dev/null 2>"$work/err"); then
    if [ -z "$code" ]; then
      errors+=("$program does not build for wasm32, and $list does not expect it:
$(cat "$work/err")")
    elif ! grep -qF "error[$code]" "$work/err"; then
      errors+=("$program is refused for wasm32 without the $code that $list expects:
$(cat "$work/err")")
    else
      refused=$((refused + 1))
    fi
    continue
  fi
  if [ -n "$code" ]; then
    errors+=("$program builds for wasm32, but $list lists it as refused with $code: take it off the list")
    continue
  fi

  before=$(untracked)
  set +e
  (cd "$root" && timeout 60 "$oskac" run "$program" </dev/null >"$work/want.out" 2>"$work/want.err")
  want_rc=$?
  clean_since "$before"
  # A module's own depth limit (P0021, 50,000 nested calls) must fire before
  # the engine's stack traps, so the wasm stack is raised (the default is
  # 512 KiB) and the process stack is raised under it, to twice the wasm
  # stack where the host allows.
  (cd "$root" || exit 1
    ulimit -s unlimited 2>/dev/null || ulimit -s "$(ulimit -H -s)" 2>/dev/null
    have=$(ulimit -s)
    stack=$((64 << 20))
    if [ "$have" != unlimited ] && [ $((have * 1024 / 2)) -lt "$stack" ]; then
      stack=$((have * 1024 / 2))
    fi
    timeout 60 "$wasmtime" run -W "max-wasm-stack=$stack" --dir . --argv0 "$program" "$module" </dev/null >"$work/got.out" 2>"$work/got.err")
  got_rc=$?
  set -e
  clean_since "$before"

  bad=()
  [ "$want_rc" -eq "$got_rc" ] || bad+=("exit code: the interpreter $want_rc, wasmtime $got_rc")
  cmp -s "$work/want.out" "$work/got.out" || bad+=("stdout differs: interpreter, then wasmtime:
$(head -c 2000 "$work/want.out")
--
$(head -c 2000 "$work/got.out")")
  cmp -s "$work/want.err" "$work/got.err" || bad+=("stderr differs: interpreter, then wasmtime:
$(head -c 2000 "$work/want.err")
--
$(head -c 2000 "$work/got.err")")
  if [ "${#bad[@]}" -gt 0 ]; then
    errors+=("$program differs on wasm32:"$'\n'"$(printf '%s\n' "${bad[@]}")")
  else
    compared=$((compared + 1))
    printf 'same %s\n' "$program"
  fi
done <<<"$programs"

while read -r program _; do
  if ! grep -qxF -- "$program" <<<"$programs"; then
    errors+=("$list lists $program, which is not a corpus program")
  elif grep -qxF -- "$program" <<<"$rejected"; then
    errors+=("$list lists $program, which $nobuild already lists: no target builds it")
  fi
done < <(printf '%s\n' "$expected" | sed '/^$/d')

if [ "$compared" -eq 0 ]; then
  errors+=("no corpus program ran on wasmtime")
fi
printf '%d programs match the interpreter, %d refused for wasm32\n' "$compared" "$refused"

if [ "${#errors[@]}" -gt 0 ]; then
  printf 'differential.sh: %s\n' "${errors[@]}" >&2
  exit 1
fi
