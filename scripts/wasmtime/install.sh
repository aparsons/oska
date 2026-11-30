#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Installs the pinned Wasmtime (pinned.env) into a directory, after checking
# the SHA-256 of the downloaded archive. CI uses it to run the WASM column of
# the differential corpus (spec #974, ADR 0047); `oskac` never links or runs
# it.
#
#   scripts/wasmtime/install.sh DIR
#
# Prints the path of the installed `wasmtime` on stdout. Fails closed: a
# checksum that differs from the pin, a pin that is not 64 lowercase hex
# digits, a processor with no pin, a failed download, or an archive without
# the binary leaves no `wasmtime` in DIR and exits 1.
#
# For the tests only: OSKA_WASMTIME_PINS names another pin file,
# OSKA_WASMTIME_BASE_URL another release URL prefix (any scheme), and
# OSKA_WASMTIME_ARCH another processor name.

set -euo pipefail

if [ $# -ne 1 ]; then
  echo "usage: scripts/wasmtime/install.sh DIR" >&2
  exit 2
fi
dest=$1
pins=${OSKA_WASMTIME_PINS:-$(dirname "$0")/pinned.env}

fail() {
  echo "wasmtime/install.sh: $*" >&2
  exit 1
}

pin() {
  sed -n "s/^$1=//p" "$pins" | head -n 1
}

[ -f "$pins" ] || fail "$pins is missing"
version=$(pin version)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "$pins has no valid version"

arch=${OSKA_WASMTIME_ARCH:-$(uname -m)}
case "$arch" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) fail "no pinned Wasmtime for the processor $arch" ;;
esac
expected=$(pin "sha256_$arch")
[[ $expected =~ ^[0-9a-f]{64}$ ]] \
  || fail "the pinned checksum for $arch in $pins is not a SHA-256 (a placeholder?): refusing to install"

if command -v sha256sum >/dev/null; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
else
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi

name=wasmtime-v$version-$arch-linux
base=${OSKA_WASMTIME_BASE_URL:-https://github.com/bytecodealliance/wasmtime/releases/download/v$version}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [ -n "${OSKA_WASMTIME_BASE_URL:-}" ]; then
  curl --fail --silent --show-error --location --retry 3 -o "$work/$name.tar.xz" "$base/$name.tar.xz" \
    || fail "cannot download $base/$name.tar.xz"
else
  curl --fail --silent --show-error --location --retry 3 --proto '=https' --tlsv1.2 \
    -o "$work/$name.tar.xz" "$base/$name.tar.xz" \
    || fail "cannot download $base/$name.tar.xz"
fi

actual=$(sha256 "$work/$name.tar.xz")
if [ "$actual" != "$expected" ]; then
  fail "$name.tar.xz has SHA-256 $actual, but $pins pins $expected: refusing to install"
fi

mkdir "$work/x"
tar -xJf "$work/$name.tar.xz" -C "$work/x" "$name/wasmtime" \
  || fail "$name.tar.xz has no $name/wasmtime"
mkdir -p "$dest"
rm -f "$dest/wasmtime"
install -m 0755 "$work/x/$name/wasmtime" "$dest/wasmtime"
printf '%s\n' "$(cd "$dest" && pwd)/wasmtime"
