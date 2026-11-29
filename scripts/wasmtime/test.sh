#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests for install.sh and differential.sh, with no network and no real
# Wasmtime: a fake release tarball served from a file:// URL, a fake `oskac`
# and a fake `wasmtime`.
#
#   scripts/wasmtime/test.sh

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
install="$here/install.sh"
differential="$here/differential.sh"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

passed=0
failures=0

pass() { passed=$((passed + 1)); }
fail() {
  printf 'FAIL %s\n' "$1" >&2
  failures=$((failures + 1))
}

# ---- install.sh ----

# A release for processor `x86_64`: an archive with a fake `wasmtime`.
rel="$work/release"
mkdir -p "$rel/src/wasmtime-v9.9.9-x86_64-linux"
printf '#!/bin/sh\necho fake wasmtime\n' >"$rel/src/wasmtime-v9.9.9-x86_64-linux/wasmtime"
chmod +x "$rel/src/wasmtime-v9.9.9-x86_64-linux/wasmtime"
tar -cJf "$rel/wasmtime-v9.9.9-x86_64-linux.tar.xz" -C "$rel/src" wasmtime-v9.9.9-x86_64-linux
good=$(sha256sum "$rel/wasmtime-v9.9.9-x86_64-linux.tar.xz" | cut -d' ' -f1)
wrong=$(printf '%064d' 0 | tr 0 a)

pins() {
  printf 'version=9.9.9\nsha256_x86_64=%s\nsha256_aarch64=%s\n' "$1" "$2" >"$work/pins.env"
}

# Run install.sh into a fresh directory, with the fake release; its output
# goes to $work/install.out, and the directory to $work/dest.
run_install() {
  rm -rf "$work/dest"
  OSKA_WASMTIME_PINS="$work/pins.env" OSKA_WASMTIME_BASE_URL="file://$rel" \
    OSKA_WASMTIME_ARCH="${1:-x86_64}" "$install" "$work/dest" >"$work/install.out" 2>&1
}

pins "$good" "$good"
if run_install && [ -x "$work/dest/wasmtime" ] && grep -qxF "$work/dest/wasmtime" "$work/install.out"; then
  pass
else
  fail "a download that matches its pin installs"
  cat "$work/install.out" >&2
fi

pins "$wrong" "$wrong"
if run_install; then
  fail "a wrong checksum must fail"
elif [ -e "$work/dest/wasmtime" ]; then
  fail "a wrong checksum left a wasmtime behind"
elif ! grep -qF "refusing to install" "$work/install.out" || ! grep -qF "$good" "$work/install.out"; then
  fail "a wrong checksum fails with the checksums in the message"
  cat "$work/install.out" >&2
else
  pass
fi

# Placeholders are never accepted, even when they cannot match anything.
for bad in "" "PLACEHOLDER" "TODO-fill-in-from-the-release" "${good^^}" "${good:0:63}" "${good}0"; do
  pins "$bad" "$good"
  if run_install; then
    fail "the pin '$bad' must fail"
  elif [ -e "$work/dest/wasmtime" ] || ! grep -qF "not a SHA-256" "$work/install.out"; then
    fail "the pin '$bad' must fail closed with its reason"
    cat "$work/install.out" >&2
  else
    pass
  fi
done

pins "$good" "$good"
if run_install riscv64; then
  fail "a processor with no pin must fail"
elif [ -e "$work/dest/wasmtime" ]; then
  fail "a processor with no pin left a wasmtime behind"
else
  pass
fi

# aarch64 has no archive in the fake release: a failed download fails.
if run_install aarch64; then
  fail "a missing archive must fail"
else
  pass
fi

# The pin file of the repository holds a real checksum for each processor.
for arch in x86_64 aarch64; do
  if sed -n "s/^sha256_$arch=//p" "$here/pinned.env" | grep -qxE '[0-9a-f]{64}'; then
    pass
  else
    fail "pinned.env has no SHA-256 for $arch"
  fi
done

# ---- differential.sh ----

# The fake `oskac`: `build PROGRAM --target wasm32 -o OUT` refuses a program
# with `refused` in its name with E0390 and otherwise writes the program name
# to OUT; `run PROGRAM` prints what the fake wasmtime prints for a module of
# that program, unless the program is named `diff-...` in the variant the
# case sets by $FAKE_VARIANT.
oskac="$work/oskac"
cat >"$oskac" <<'SH'
#!/usr/bin/env bash
case "$1" in
  build)
    case "$2" in
      *refused*)
        printf 'error[E0390]: cannot compile `%s` for wasm32 yet\n' "$2" >&2
        exit 2
        ;;
    esac
    printf '%s\n' "$2" >"$6"
    ;;
  run)
    printf 'out %s\n' "$2"
    printf 'err %s\n' "$2" >&2
    exit 3
    ;;
esac
SH
# The fake `wasmtime run --dir . --argv0 PROGRAM MODULE`: the same output, except
# as FAKE_DIFF says: `stdout`, `stderr` or `code` change it for every program.
wasmtime="$work/wasmtime"
cat >"$wasmtime" <<'SH'
#!/usr/bin/env bash
program=$(cat "${@: -1}")
printf 'out %s%s\n' "$program" "$([ "${FAKE_DIFF:-}" = stdout ] && echo '!')"
printf 'err %s%s\n' "$program" "$([ "${FAKE_DIFF:-}" = stderr ] && echo '!')" >&2
[ "${FAKE_DIFF:-}" = code ] && exit 4
exit 3
SH
chmod +x "$oskac" "$wasmtime"

# A corpus tree whose expected-refused list is `$1` (printf %b), the programs
# no target builds `$2`, and one more file for each name after.
tree() {
  local expected=$1 nobuild=$2 dir program
  shift 2
  dir=$(mktemp -d "$work/tree.XXXXXX")
  mkdir -p "$dir/examples/pkg" "$dir/crates/oskac/tests/fixtures/packages" "$dir/site" \
    "$dir/crates/oskac/tests/fixtures/secret_crypto" "$dir/scripts/cross-build" "$dir/scripts/wasmtime"
  touch "$dir/examples/hello.osk" "$dir/examples/pkg/oska.toml" "$dir/site/build.osk"
  for program in "$@"; do
    touch "$dir/$program"
  done
  printf '%b' "$expected" >"$dir/scripts/wasmtime/refused.txt"
  printf '%b' "$nobuild" >"$dir/scripts/cross-build/refused.txt"
  printf '%s\n' "$dir"
}

# Expect differential.sh to pass on `dir`.
expect_pass() {
  local name=$1 dir=$2 out
  if ! out=$("$differential" "$oskac" "$wasmtime" "$dir" 2>&1); then
    fail "$name: the script failed"
    printf '%s\n' "$out" >&2
  elif ! grep -qxF "same examples/hello.osk" <<<"$out"; then
    fail "$name: hello.osk was not compared"
    printf '%s\n' "$out" >&2
  else
    pass
  fi
}

# Expect it to fail on `dir` with every fixed string after `dir` in its output.
expect_fail() {
  local name=$1 dir=$2 out message
  shift 2
  if out=$("$differential" "$oskac" "$wasmtime" "$dir" 2>&1); then
    fail "$name: the script passed"
    printf '%s\n' "$out" >&2
    return
  fi
  for message in "$@"; do
    if ! grep -qF -- "$message" <<<"$out"; then
      fail "$name: expected '$message' in"
      printf '%s\n' "$out" >&2
      return
    fi
  done
  pass
}

dir=$(tree '' '')
expect_pass "a program with the same output, error output and exit code passes" "$dir"

for kind in stdout stderr code; do
  FAKE_DIFF=$kind expect_fail "a difference in $kind fails the job" "$dir" "examples/hello.osk differs on wasm32"
done

dir=$(tree '' '' examples/refused.osk)
expect_fail "a refusal the list does not expect fails, showing the error" "$dir" \
  "examples/refused.osk does not build for wasm32" 'error[E0390]'

dir=$(tree 'examples/refused.osk E0390 # not yet\n' '' examples/refused.osk)
expect_pass "a refusal the list expects passes" "$dir"

dir=$(tree 'examples/refused.osk E0437\n' '' examples/refused.osk)
expect_fail "a refusal with another code than the listed one fails" "$dir" "E0437" "error[E0390]"

dir=$(tree 'examples/hello.osk E0390\n' '')
expect_fail "a listed program that builds fails" "$dir" "examples/hello.osk builds for wasm32"

dir=$(tree 'examples/gone.osk E0390\n' '')
expect_fail "a listed name that is no corpus program fails" "$dir" "examples/gone.osk"

dir=$(tree '' 'examples/refused.osk E0300\n' examples/refused.osk)
expect_pass "a program no target builds is skipped" "$dir"

dir=$(tree 'examples/refused.osk E0390\n' 'examples/refused.osk E0300\n' examples/refused.osk)
expect_fail "a program no target builds must not be listed twice" "$dir" "already lists"

dir=$(tree '' '')
rm "$dir/scripts/wasmtime/refused.txt"
expect_fail "a missing list fails" "$dir" "refused.txt"

printf '%d passed, %d failed\n' "$passed" "$failures"
[ "$failures" -eq 0 ]
