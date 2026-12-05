#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# `oskac fmt --check` over the Oska files that are meant to be formatted
# (spec #662, docs/guide/style.md): every tracked `.osk` file except
#   - crates/oska-check/src/: prelude-mode files, not user code;
#   - scripts/x509-roots/fixture/: the generator's golden output, which
#     scripts/x509-roots/test.sh compares byte for byte;
#   - crates/*/tests/: test inputs, many of them broken or laid out on
#     purpose, whose line numbers tests read.
# Uses target/debug/oskac, built here if it is missing or stale.
# With file arguments it checks just those files (scripts/fmt-check/test.sh).
set -euo pipefail
cd "$(dirname "$0")/../.."

cargo build --quiet -p oskac
oskac=target/debug/oskac

bad=0
count=0
while IFS= read -r file; do
  count=$((count + 1))
  if ! "$oskac" fmt --check "$file" >/dev/null; then
    echo "not formatted: $file (run: oskac fmt $file)" >&2
    bad=$((bad + 1))
  fi
done < <(if [ "$#" -gt 0 ]; then printf '%s\n' "$@"; else git ls-files -- '*.osk' | grep -Ev '^crates/(oska-check/src|[^/]+/tests)/|^scripts/x509-roots/fixture/'; fi)

if [ "$count" -eq 0 ]; then
  echo "fmt-check: no .osk files found" >&2
  exit 1
fi
if [ "$bad" -gt 0 ]; then
  echo "fmt-check: $bad of $count files are not formatted" >&2
  exit 1
fi
echo "fmt-check: $count files formatted"
