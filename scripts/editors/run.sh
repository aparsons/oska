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
node "$here/vscode/test/corpus.mjs" "$oskac" "$root"
