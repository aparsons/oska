#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Pin a new ML-DSA-65 release key (ADR 0061, ticket #1372).
#
#   scripts/release/pin-mldsa-key.sh <public-key-file>
#
# <public-key-file> holds the one line `oska-mldsa65 <hex> oska-release` that
# scripts/release/mldsa-keygen.osk prints first. The script writes it to
# site/oska-release-mldsa.pub and into the pinned literal of verify.osk and
# of the update checker (crates/oskac/update/checker.osk), each of which must
# pin exactly one such line already. Then run scripts/release/test.sh and
# commit the three files in a pull request: a change of a pinned key is a
# human merge.

set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)

die() {
  echo "pin-mldsa-key.sh: $*" >&2
  exit 1
}

[ $# -eq 1 ] || die "usage: pin-mldsa-key.sh <public-key-file>"
[ -f "$1" ] || die "no file $1"
line=$(tr -d '\n' <"$1")
[[ $line =~ ^oska-mldsa65\ [0-9a-f]{3904}\ oska-release$ ]] ||
  die "$1 is not one line 'oska-mldsa65 <3904 hex digits> oska-release'"

for file in "$here/verify.osk" "$root/crates/oskac/update/checker.osk"; do
  [ -f "$file" ] || die "$file is missing"
  old=$(sed -n 's/^    "\(oska-mldsa65 [^"]*\)"$/\1/p' "$file")
  [ "$(printf '%s\n' "$old" | grep -c .)" -eq 1 ] || die "$file does not pin exactly one ML-DSA key line"
  src=$(<"$file")
  # Unquoted on the right of an assignment, for the bash of macOS (3.2), which
  # keeps quotes there as text. The key line holds no `&`.
  src=${src/"$old"/$line}
  printf '%s\n' "$src" >"$file"
done
printf '%s\n' "$line" >"$root/site/oska-release-mldsa.pub"
echo "pin-mldsa-key.sh: pinned $(printf '%s' "$line" | awk '{print $2}' | cut -c1-16)... in site/oska-release-mldsa.pub, verify.osk and the update checker"
