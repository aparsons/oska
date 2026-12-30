#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Verify a signed release directory.
#
#   scripts/release/verify.sh <release-dir> <public-key>
#
# Checks, in order, that:
#   1. SHA256SUMS.sig is a signature of SHA256SUMS by <public-key> in the
#      `oska-release` namespace (`ssh-keygen -Y verify`);
#   2. the first line of SHA256SUMS is `# oska-release <tag>`, where <tag>
#      is the name of <release-dir>, so a signed release moved to another
#      tag's directory is refused, and every other line is a SHA-256 digest
#      and a file name;
#   3. every file SHA256SUMS lists is present with that digest;
#   4. the directory holds nothing else, except SHA256SUMS.intoto.jsonl, the
#      provenance attestation of SHA256SUMS itself, which the list cannot
#      name (its digest would change the list) and which is allowed by name;
#      any other attestation bundle (oskac.intoto.jsonl) is listed like a
#      binary. SHA256SUMS.mldsa.sig, the ML-DSA-65 signature (ADR 0061), is
#      allowed by name too and is NOT checked here: `ssh-keygen` reads no
#      ML-DSA, so only verify.osk checks it;
#   5. oskac-image-digest, if the release has one (releases before the
#      container image do not), is exactly one line `sha256:<64 hex>`: the
#      digest of the image index users pull by, and the one the release
#      run checks the pushed image against.
# Exits non-zero, naming the problem, if any check fails.

set -euo pipefail

die() {
  echo "verify.sh: $*" >&2
  exit 1
}

[ $# -eq 2 ] || die "usage: verify.sh <release-dir> <public-key>"
dir=$1
public=$2

for f in SHA256SUMS SHA256SUMS.sig; do
  [ -f "$dir/$f" ] || die "no $dir/$f"
done
[ -f "$public" ] || die "no public key at $public"

allowed=$(mktemp)
trap 'rm -f "$allowed"' EXIT
printf 'oska-release namespaces="oska-release" %s\n' "$(cat "$public")" >"$allowed"

ssh-keygen -Y verify -f "$allowed" -I oska-release -n oska-release \
  -s "$dir/SHA256SUMS.sig" <"$dir/SHA256SUMS" >/dev/null ||
  die "$dir/SHA256SUMS.sig is not a valid signature by $public"

tag=$(basename "$(cd "$dir" && pwd)")
signed=$(head -n 1 "$dir/SHA256SUMS")
[ "$signed" = "# oska-release $tag" ] ||
  die "$dir/SHA256SUMS is signed for '${signed#\# oska-release }', not for $tag"
if tail -n +2 "$dir/SHA256SUMS" | grep -Evq '^[0-9a-f]{64}  [A-Za-z0-9._-]+$'; then
  die "$dir/SHA256SUMS has a line that is not a SHA-256 digest and a file name"
fi

(cd "$dir" && sha256sum --check --strict --quiet SHA256SUMS) ||
  die "a file in $dir does not match SHA256SUMS"

listed=$(tail -n +2 "$dir/SHA256SUMS" | awk '{print $2}' | LC_ALL=C sort)
present=$(find "$dir" -mindepth 1 -maxdepth 1 ! -name SHA256SUMS ! -name SHA256SUMS.sig ! -name SHA256SUMS.mldsa.sig ! -name SHA256SUMS.intoto.jsonl \
  -printf '%P\n' | LC_ALL=C sort)
[ "$listed" = "$present" ] ||
  die "$dir holds files that SHA256SUMS does not list"

digest_file=$dir/oskac-image-digest
if [ -e "$digest_file" ] || [ -L "$digest_file" ]; then
  [ -f "$digest_file" ] && [ ! -L "$digest_file" ] ||
    die "$digest_file is not a regular file"
  # Compare the whole file, so a second line or a missing newline counts.
  digest=$(head -c 72 "$digest_file")
  [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] && [ "$(wc -c <"$digest_file")" -eq 72 ] &&
    [ "$(tail -c 1 "$digest_file" | od -An -c | tr -d ' ')" = '\n' ] ||
    die "$digest_file is not one line 'sha256:<64 hex digits>'"
fi
