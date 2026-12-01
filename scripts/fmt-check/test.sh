#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests scripts/fmt-check/run.sh on files of its own: it fails, naming the
# file, when one is not formatted, and passes when all are formatted.

set -euo pipefail
cd "$(dirname "$0")/../.."

fail=0
ok() { printf 'ok   %s\n' "$1"; }
bad() {
  printf 'FAIL %s\n' "$1"
  fail=1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

printf 'fn main() {\n    let x = 1\n}\n' >"$work/good.osk"
printf 'fn main() {\n  let x = 1\n}\n' >"$work/bad.osk"

if scripts/fmt-check/run.sh "$work/good.osk" >"$work/out" 2>&1; then ok "a formatted file passes"; else
  bad "a formatted file failed"
  cat "$work/out"
fi
if scripts/fmt-check/run.sh "$work/good.osk" "$work/bad.osk" >"$work/out" 2>&1; then bad "an unformatted file passed"; else ok "an unformatted file fails"; fi
if grep -q "not formatted: $work/bad.osk" "$work/out"; then ok "the unformatted file is named"; else bad "the unformatted file is not named"; fi
if grep -q "good.osk" "$work/out"; then bad "a formatted file was reported"; else ok "a formatted file is not reported"; fi

exit "$fail"
