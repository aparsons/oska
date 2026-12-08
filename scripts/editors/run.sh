#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The editor grammars' checks (spec #1223): the generated files are fresh, and
# the TextMate grammar colours every .osk file of the repository the way the
# lexer reads it. usage: scripts/editors/run.sh
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
here=$root/editors

# The lexer under test: the oskac of this tree, built here.
(cd "$root" && cargo build -q -p oskac)
oskac=$root/target/debug/oskac

python3 "$here/generate-tables.py" --check --oskac "$oskac"

major=$(node -p 'process.versions.node.split(".")[0]')
if [ "$major" -lt 20 ]; then
  echo "scripts/editors/run.sh: Node 20 or newer is needed, found $(node -v)" >&2
  exit 1
fi

# The tokeniser and its regular-expression engine, exactly as package-lock.json
# pins them (by hash), with no install scripts.
(cd "$here/vscode" && npm ci --ignore-scripts --no-audit --no-fund --loglevel=error)
# Every package is pinned, hashed and listed (ADR 0067), and the extension's
# package and launcher do what the spec says (ticket #1238).
node "$here/vscode/test/pins.mjs" "$here"
node --test "$here/vscode/test/pins.test.mjs" "$here/vscode/test/launch.test.mjs" >/dev/null
node "$here/vscode/test/corpus.mjs" "$oskac" "$root"

# The tree-sitter grammar (ticket #1240): the committed parser source is what
# the pinned CLI makes from grammar.js, and the grammar and its highlight
# queries agree with the lexer on every .osk file. The CLI is a binary
# release asset, run only when its SHA-256 equals the pinned one.
ts_dir=$here/tree-sitter
set +e
ts=$("$ts_dir/install-cli.sh" "$root/target/editors-tools")
status=$?
set -e
if [ "$status" -eq 3 ]; then
  if [ -n "${CI:-}${GITHUB_ACTIONS:-}" ]; then
    echo "scripts/editors/run.sh: CI must run the tree-sitter grammar" >&2
    exit 1
  fi
  echo "scripts/editors/run.sh: no tree-sitter CLI for this platform; skipped the tree-sitter grammar" >&2
  exit 0
elif [ "$status" -ne 0 ]; then
  exit "$status"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# The parser's compiled library goes to a private directory, not the user's cache.
export TREE_SITTER_LIBDIR=$work/lib
mkdir -p "$work/gen" "$work/lib"
cp "$ts_dir/grammar.js" "$ts_dir/tree-sitter.json" "$work/gen/"
(cd "$work/gen" && "$ts" generate >/dev/null 2>&1)
if ! diff -r "$work/gen/src" "$ts_dir/src" >/dev/null; then
  echo "scripts/editors/run.sh: editors/tree-sitter/src is stale: run \`tree-sitter generate\` there (editors/tree-sitter/install-cli.sh installs the pinned CLI) and commit the result" >&2
  diff -r "$work/gen/src" "$ts_dir/src" | head -20 >&2
  exit 1
fi
node "$ts_dir/test/corpus.mjs" "$oskac" "$ts" "$root"
