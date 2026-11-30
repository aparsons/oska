#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests the zone data of std.time (spec #937, ticket #942): the committed
# module equals what scripts/zone-data/generate.py gives for the pinned
# tzdata.zi, so a hand edit fails; the generator is reproducible and reads
# no network; the module names its release and the SHA-256 of its input;
# and `oskac --version` names the same release (checked by the Rust tests).

set -euo pipefail
cd "$(dirname "$0")/../.."

fail=0
ok() { printf 'ok   %s\n' "$1"; }
bad() {
  printf 'FAIL %s\n' "$1"
  fail=1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

input=$(ls scripts/zone-data/tzdata*.zi)
count=$(printf '%s\n' "$input" | wc -l | tr -d ' ')
if [ "$count" = 1 ]; then ok "one pinned tzdata.zi: $input"; else bad "expected one pinned tzdata*.zi, found $count"; fi

module=crates/oska-check/src/std/tzdata.osk
python3 -I scripts/zone-data/generate.py "$input" >"$work/generated.osk"

if cmp -s "$work/generated.osk" "$module"; then ok "the committed zone data equals the generator's output"; else
  bad "the committed zone data differs from the generator's output (diff follows)"
  diff "$work/generated.osk" "$module" | cut -c1-200 | head -10
fi

# A hand edit must be caught: change one digit of the committed data.
sed '0,/^        "/s/^        "\(.\{40\}\)/        "\1 /' "$module" >"$work/edited.osk"
if cmp -s "$work/generated.osk" "$work/edited.osk"; then bad "a hand edit was not noticed"; else ok "a hand edit differs from the generator's output"; fi

release=$(sed -n '1p' "$input" | sed 's/^# version //')
sum=$(sha256sum "$input" | cut -d' ' -f1)
if sed -n 3p "$module" | grep -q "release $release (tzdata.zi), SHA-256 $sum\\."; then ok "the module names release $release and the SHA-256 of its input"; else bad "line 3 of $module should name release $release and SHA-256 $sum"; fi
if grep -q "^    \"$release\"$" "$module"; then ok "version() returns $release"; else bad "version() does not return $release"; fi

if grep -Eq 'urllib|socket|requests|http' scripts/zone-data/generate.py; then bad "the generator mentions the network"; else ok "the generator reads no network"; fi

# The longest zone line stays under the lookup window of std.time.
longest=$(awk -F'\\\\n' '{ for (i = 1; i <= NF; i++) if (length($i) > m) m = length($i) } END { print m + 0 }' "$module")
window=$(sed -n 's/^const MAX_LINE: Int = \([0-9]*\)$/\1/p' crates/oska-check/src/std/time.osk)
if [ "$longest" -lt "$window" ]; then ok "the longest zone line ($longest bytes) fits the lookup window ($window)"; else bad "a zone line of $longest bytes exceeds the lookup window of $window"; fi

exit "$fail"
