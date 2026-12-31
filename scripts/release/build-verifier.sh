#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Builds the Oska verifier (verify.osk) for a public key other than the
# release key: build-verifier.sh OSKAC PUBKEY_FILE OUT [MLDSA_PUBKEY_FILE].
#
# verify.osk pins the real release key as a literal. This copies it to a
# temporary file with the one pinned key line replaced by PUBKEY_FILE's
# line, and builds that copy with OSKAC. The repository file is not
# touched. Fails when the pinned line is not found exactly once, when the
# key is not replaced, or when the build fails. With MLDSA_PUBKEY_FILE (the
# one line `oska-mldsa65 <hex> oska-release` that mldsa-keygen.osk prints),
# the pinned ML-DSA-65 key is replaced the same way. Used by the release dry run
# (throwaway key) and by test.sh.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

[ "$#" -eq 3 ] || [ "$#" -eq 4 ] || { echo "usage: build-verifier.sh OSKAC PUBKEY_FILE OUT [MLDSA_PUBKEY_FILE]" >&2; exit 2; }
oskac=$1 pub=$2 out=$3 mldsa_pub=${4:-}

[ -x "$oskac" ] || { echo "build-verifier.sh: no oskac at $oskac" >&2; exit 1; }
[ -f "$pub" ] || { echo "build-verifier.sh: no public key file $pub" >&2; exit 1; }

pinned=$(sed -n 's/^    "\(ssh-ed25519 [^"]*\)"$/\1/p' "$here/verify.osk")
if [ "$(printf '%s\n' "$pinned" | grep -c .)" -ne 1 ]; then
  echo "build-verifier.sh: verify.osk does not pin exactly one key line" >&2
  exit 1
fi
new=$(tr -d '\n' <"$pub")

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# The replacement is made in an assignment and left unquoted: the bash of
# macOS (3.2) keeps quotes around it as part of the text. The key lines hold
# no `&`, which a newer bash would expand there.
src=$(<"$here/verify.osk")
src=${src/"$pinned"/$new}
printf '%s\n' "$src" >"$tmp/verify.osk"
if [ "$pinned" != "$new" ] && cmp -s "$here/verify.osk" "$tmp/verify.osk"; then
  echo "build-verifier.sh: the key was not replaced" >&2
  exit 1
fi
if [ -n "$mldsa_pub" ]; then
  [ -f "$mldsa_pub" ] || { echo "build-verifier.sh: no ML-DSA public key file $mldsa_pub" >&2; exit 1; }
  pinned_mldsa=$(sed -n 's/^    "\(oska-mldsa65 [^"]*\)"$/\1/p' "$here/verify.osk")
  if [ "$(printf '%s\n' "$pinned_mldsa" | grep -c .)" -ne 1 ]; then
    echo "build-verifier.sh: verify.osk does not pin exactly one ML-DSA key line" >&2
    exit 1
  fi
  new_mldsa=$(tr -d '\n' <"$mldsa_pub")
  src=$(<"$tmp/verify.osk")
  src=${src/"$pinned_mldsa"/$new_mldsa}
  printf '%s\n' "$src" >"$tmp/verify.osk"
  if [ "$pinned_mldsa" != "$new_mldsa" ] && cmp -s "$here/verify.osk" "$tmp/verify.osk"; then
    echo "build-verifier.sh: the ML-DSA key was not replaced" >&2
    exit 1
  fi
fi
"$oskac" build "$tmp/verify.osk" -o "$out" ||
  { echo "build-verifier.sh: oskac build of verify.osk failed" >&2; exit 1; }
