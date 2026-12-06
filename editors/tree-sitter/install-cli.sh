#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Install the pinned tree-sitter CLI (spec #1223, ADR 0067) and print its path.
#
# The npm package of the CLI downloads this binary in an install script, with no
# hash. This script downloads the same release asset and runs it only when its
# SHA-256 equals the one committed in cli-sha256.txt. Nothing in the compiler's
# build reaches it.
#
#   editors/tree-sitter/install-cli.sh [DIR]   (default: target/editors-tools)
#
# Linux and macOS, x86_64 and arm64. Exit 3 on any other platform.
set -euo pipefail

version=0.27.2
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dir=${1:-$here/../../target/editors-tools}
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) asset=tree-sitter-linux-x64.gz ;;
  Linux-aarch64 | Linux-arm64) asset=tree-sitter-linux-arm64.gz ;;
  Darwin-arm64) asset=tree-sitter-macos-arm64.gz ;;
  Darwin-x86_64) asset=tree-sitter-macos-x64.gz ;;
  *)
    echo "install-cli.sh: no tree-sitter CLI for $(uname -s) $(uname -m)" >&2
    exit 3
    ;;
esac

bin=$dir/tree-sitter-$version
if [ -x "$bin" ]; then
  echo "$bin"
  exit 0
fi

want=$(awk -v a="$asset" '$2 == a { print $1 }' "$here/cli-sha256.txt")
[ -n "$want" ] || { echo "install-cli.sh: no pinned hash for $asset" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --retry 3 -o "$tmp/$asset" \
  "https://github.com/tree-sitter/tree-sitter/releases/download/v$version/$asset"
if command -v sha256sum >/dev/null 2>&1; then
  got=$(sha256sum "$tmp/$asset" | cut -d' ' -f1)
else
  got=$(shasum -a 256 "$tmp/$asset" | cut -d' ' -f1)
fi
if [ "$got" != "$want" ]; then
  echo "install-cli.sh: $asset has SHA-256 $got, pinned $want; not running it" >&2
  exit 1
fi
gunzip -c "$tmp/$asset" >"$tmp/tree-sitter"
chmod +x "$tmp/tree-sitter"
mv "$tmp/tree-sitter" "$bin"
echo "$bin"
