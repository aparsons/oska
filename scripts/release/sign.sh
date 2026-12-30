#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Sign a release directory's SHA256SUMS with an SSH key.
#
#   scripts/release/sign.sh <release-dir> <private-key> <public-key>
#
# Writes <release-dir>/SHA256SUMS.sig with `ssh-keygen -Y sign` in the
# `oska-release` namespace, then checks the whole release with verify.sh.
# <public-key> is the key the site publishes: signing refuses a private key
# whose public half is not that key, so a release can never be signed by a
# key users cannot verify.
#
# With OSKA_MLDSA_SIGNER (a built scripts/release/mldsa-sign.osk),
# OSKA_MLDSA_PUBLIC (site/oska-release-mldsa.pub) and the secret MLDSA_SEED
# (the key's 32-byte seed as 64 hex digits) in the environment, it also writes
# SHA256SUMS.mldsa.sig, an ML-DSA-65 signature of the same file, beside the
# Ed25519 one (ADR 0061, ticket #1372). All three or none: a release run
# that has one but not the others fails rather than signing once. verify.sh
# cannot check that file (`ssh-keygen` reads no ML-DSA); verify.osk does.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)

die() {
  echo "sign.sh: $*" >&2
  exit 1
}

[ $# -eq 3 ] || die "usage: sign.sh <release-dir> <private-key> <public-key>"
dir=$1
private=$2
public=$3

[ -f "$dir/SHA256SUMS" ] || die "no $dir/SHA256SUMS"
[ -f "$public" ] || die "no public key at $public"

# Compare key type and key material; the comment may differ.
derived=$(ssh-keygen -y -f "$private" | awk '{print $1, $2}')
published=$(awk '{print $1, $2}' "$public")
[ "$derived" = "$published" ] ||
  die "the signing key does not match the published key $public"

rm -f "$dir/SHA256SUMS.sig" "$dir/SHA256SUMS.mldsa.sig"
ssh-keygen -q -Y sign -f "$private" -n oska-release "$dir/SHA256SUMS"
if [ -n "${OSKA_MLDSA_SIGNER:-}${OSKA_MLDSA_PUBLIC:-}${MLDSA_SEED:-}" ]; then
  [ -n "${OSKA_MLDSA_SIGNER:-}" ] && [ -n "${OSKA_MLDSA_PUBLIC:-}" ] && [ -n "${MLDSA_SEED:-}" ] ||
    die "ML-DSA signing needs OSKA_MLDSA_SIGNER, OSKA_MLDSA_PUBLIC and MLDSA_SEED, all three"
  [ -x "$OSKA_MLDSA_SIGNER" ] || die "OSKA_MLDSA_SIGNER=$OSKA_MLDSA_SIGNER is not an executable file"
  [ -f "$OSKA_MLDSA_PUBLIC" ] || die "no ML-DSA public key at $OSKA_MLDSA_PUBLIC"
  # The signer takes paths relative to its working directory: run it in the
  # release directory's parent, with a copy of the public key beside it.
  parent=$(cd "$dir/.." && pwd)
  name=$(basename "$(cd "$dir" && pwd)")
  signer=$(cd "$(dirname "$OSKA_MLDSA_SIGNER")" && pwd)/$(basename "$OSKA_MLDSA_SIGNER")
  copy=".oska-mldsa-public.$$"
  cp "$OSKA_MLDSA_PUBLIC" "$parent/$copy"
  # The seed goes in on standard input, never in an argument.
  (cd "$parent" && printf '%s\n' "$MLDSA_SEED" | "$signer" "$name" "$copy") ||
    { rm -f "$parent/$copy"; die "the ML-DSA signature failed"; }
  rm -f "$parent/$copy"
fi
"$here/verify.sh" "$dir" "$public"
