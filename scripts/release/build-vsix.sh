#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Build the VS Code extension's .vsix for a release (spec #1223, ADR 0067).
#
#   SOURCE_DATE_EPOCH=<seconds> scripts/release/build-vsix.sh <tag> <out.vsix>
#
# Copies editors/vscode (the code, the grammar, no tests) to a scratch
# directory, installs its production npm packages exactly as package-lock.json
# pins them (`npm ci --omit=dev --ignore-scripts`: hashes checked, no install
# script run), adds the licence, and packs it with vsix-pack.py. The version is
# the tag's. Nothing is published to a marketplace, and no token is read.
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
(cd "$ext" && npm ci --omit=dev --ignore-scripts --no-audit --no-fund --loglevel=error)
rm -f "$ext/package-lock.json"

"$here/vsix-pack.py" "$ext" "$version" "$out"
