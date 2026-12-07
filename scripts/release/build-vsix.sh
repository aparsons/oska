#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Build the VS Code extension's .vsix for a release (spec #1223, ADR 0067).
#
#   SOURCE_DATE_EPOCH=<seconds> scripts/release/build-vsix.sh <tag> <out.vsix>
#
# Copies editors/vscode (the code, the grammar, no tests) to a scratch
# directory, installs its npm packages exactly as package-lock.json pins them
# (`npm ci --ignore-scripts`: hashes checked, no install script run), adds the
# licence, and runs the pinned `@vscode/vsce package` (a dev dependency, so
# vsce itself is locked and hashed). vsce leaves out the dev packages. Then
# vsix-normalize.py fixes entry order, times and modes, so one tag gives the
# same bytes on any machine. The version is the tag's. Nothing is published
# to a marketplace, and no token is read.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$here/../..
tag=${1:?usage: build-vsix.sh <tag> <out.vsix>}
out=${2:?usage: build-vsix.sh <tag> <out.vsix>}
[[ $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+)$ ]] || {
  echo "build-vsix.sh: tag '$tag' is not vX.Y.Z; a .vsix version has no pre-release part" >&2
  exit 1
}
version=${BASH_REMATCH[1]}

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
ext=$scratch/extension
mkdir -p "$ext/syntaxes"
src=$root/editors/vscode
cp "$src/package.json" "$src/package-lock.json" "$src/extension.js" "$src/launch.js" \
  "$src/language-configuration.json" "$src/README.md" "$ext/"
cp "$src/syntaxes/oska.tmLanguage.json" "$ext/syntaxes/"
cp "$root/LICENSE" "$ext/LICENSE.txt"
(cd "$ext" && npm ci --ignore-scripts --no-audit --no-fund --loglevel=error)
(
  cd "$ext"
  # A released package is not private.
  node -e 'const f="package.json",p=JSON.parse(require("fs").readFileSync(f));delete p.private;require("fs").writeFileSync(f,JSON.stringify(p,null,2)+"\n")'
  node node_modules/@vscode/vsce/vsce package "$version" --no-git-tag-version \
    --no-update-package-json --out "$scratch/vsce.vsix" >"$scratch/vsce.log" 2>&1 ||
    { cat "$scratch/vsce.log" >&2; exit 1; }
)
"$here/vsix-normalize.py" "$scratch/vsce.vsix" "$out"
