#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The commands that made the fixtures in this directory (#258). No test runs
# this script or ssh-keygen: the outputs are committed, and the `oskac self
# check` tests read them through the loopback TLS test server. The key is a
# throwaway made for the tests only, and its private half is never committed.
#
#   test_key.pub            the key the test build of `oskac` pins
#   exe/genuine, exe/modified
#                           stand-ins for the running `oskac` (the test
#                           build takes its executable from OSKAC_TEST_EXE)
#   site/<case>/            what the site serves: release-index.json(.sig)
#                           in the namespace oska-index, and
#                           releases/v<X.Y.Z>/SHA256SUMS(.sig) in
#                           oska-release, one directory per case
#   site/update*/           the same, for `oskac self update` (#259), with
#                           the binary the release lists, `oskac-fixture`,
#                           a script that prints `oskac X.Y.Z`: update is the
#                           good site (releases 0.5.0, 0.6.0 and 0.7.0, the
#                           latest), the others differ in one way each
#   test_mldsa_key.pub      the ML-DSA-65 key line the test build pins (ADR
#                           0061, ticket #1372); site/mldsa_*/ hold releases
#                           v0.8.0 to v0.8.2 signed with both keys, or not
#
# Needs OSKAC, an oskac binary: it builds scripts/release/mldsa-keygen.osk and
# mldsa-sign.osk, which make and use the throwaway ML-DSA key.
set -euo pipefail
cd "$(dirname "$0")"
root=$(git rev-parse --show-toplevel)
oskac=${OSKAC:?set OSKAC to an oskac binary}
tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT

rm -rf site exe test_key test_key.pub test_mldsa_key.pub
ssh-keygen -q -t ed25519 -N '' -C oska-test-key -f test_key
"$oskac" build "$root/scripts/release/mldsa-keygen.osk" -o "$tools/mldsa-keygen" >/dev/null
"$oskac" build "$root/scripts/release/mldsa-sign.osk" -o "$tools/mldsa-sign" >/dev/null
mldsa_keys=$("$tools/mldsa-keygen")
printf '%s\n' "$mldsa_keys" | sed -n 1p > test_mldsa_key.pub
mldsa_seed=$(printf '%s\n' "$mldsa_keys" | sed -n 2p)
mkdir -p exe
printf 'a stand-in for the running oskac, as released\n' > exe/genuine
printf 'a stand-in for the running oskac, as released, then edited\n' > exe/modified
sum=$(sha256sum exe/genuine | cut -d' ' -f1)

# index <dir> <serial> <issued> <expires> <latest> <namespace>
index() {
  mkdir -p "$1"
  printf '{"schema": 1, "serial": %s, "issued": "%s", "expires": "%s", "latest": {"tag": "v%s", "version": "%s"}}\n' \
    "$2" "$3" "$4" "$5" "$5" > "$1/release-index.json"
  ssh-keygen -Y sign -q -f test_key -n "$6" "$1/release-index.json"
}

# release <dir> <version>
release() {
  mkdir -p "$1/releases/v$2"
  printf '# oska-release v%s\n%s  oskac-fixture\n' "$2" "$sum" > "$1/releases/v$2/SHA256SUMS"
  ssh-keygen -Y sign -q -f test_key -n oska-release "$1/releases/v$2/SHA256SUMS"
}

for name in ok soon expired wrong_namespace tampered_index bad_checksums; do
  case $name in
    soon) expires=2030-01-10T00:00:00Z ;;
    expired) expires=2020-01-01T00:00:00Z ;;
    *) expires=2099-01-01T00:00:00Z ;;
  esac
  ns=oska-index
  [ "$name" = wrong_namespace ] && ns=oska-release
  index "site/$name" 5 2019-12-01T00:00:00Z "$expires" 0.7.0 "$ns"
  release "site/$name" 0.6.0
  release "site/$name" 0.7.0
done
# A signed index changed after signing, and a signed SHA256SUMS changed after
# signing.
sed -i 's/"serial": 5/"serial": 6/' site/tampered_index/release-index.json
sed -i "s/$sum/$(printf '%064d' 0)/" site/bad_checksums/releases/v0.6.0/SHA256SUMS

# ---- oskac self update (#259) -------------------------------------------
# binary <dir> <version> <reported>: releases/v<version>/oskac-fixture, a
# script that prints `oskac <reported>`, and a signed SHA256SUMS listing it.
binary() {
  mkdir -p "$1/releases/v$2"
  printf '#!/bin/sh\necho "oskac %s"\n' "$3" > "$1/releases/v$2/oskac-fixture"
  chmod 755 "$1/releases/v$2/oskac-fixture"
  bsum=$(sha256sum "$1/releases/v$2/oskac-fixture" | cut -d' ' -f1)
  printf '# oska-release v%s\n%s  oskac-fixture\n' "$2" "$bsum" > "$1/releases/v$2/SHA256SUMS"
  rm -f "$1/releases/v$2/SHA256SUMS.sig"
  ssh-keygen -Y sign -q -f test_key -n oska-release "$1/releases/v$2/SHA256SUMS"
}

update_site() {
  index "site/$1" 5 2019-12-01T00:00:00Z 2099-01-01T00:00:00Z 0.7.0 oska-index
  binary "site/$1" 0.5.0 0.5.0
  binary "site/$1" 0.6.0 0.6.0
  binary "site/$1" 0.7.0 0.7.0
}
update_site update
# A release whose binary was changed after SHA256SUMS was signed.
update_site update_bad_digest
printf '#!/bin/sh\necho "oskac 0.7.0"\n# tampered\n' > site/update_bad_digest/releases/v0.7.0/oskac-fixture
# A properly signed and hashed binary that reports another version.
update_site update_wrong_version
binary site/update_wrong_version 0.7.0 0.9.9
# A SHA256SUMS changed after it was signed.
update_site update_bad_sums
sed -i "s/$(sha256sum site/update_bad_sums/releases/v0.7.0/oskac-fixture | cut -d' ' -f1)/$(printf '%064d' 0)/" site/update_bad_sums/releases/v0.7.0/SHA256SUMS

# ---- ML-DSA-65 (ADR 0061, ticket #1372) ----------------------------------
# mldsa_sign <release-dir>: SHA256SUMS.mldsa.sig with the throwaway key.
mldsa_sign() {
  printf '%s\n' "$mldsa_seed" | "$tools/mldsa-sign" "$1" test_mldsa_key.pub >/dev/null
}
mldsa_site() {
  index "site/$1" 5 2019-12-01T00:00:00Z 2099-01-01T00:00:00Z "$2" oska-index
  release "site/$1" "$2"
}
# Both signatures, at the first release that must have both.
mldsa_site mldsa_ok 0.8.2
mldsa_sign site/mldsa_ok/releases/v0.8.2
# The Ed25519 signature only, inside the window and at its end.
mldsa_site mldsa_window 0.8.0
mldsa_site mldsa_missing 0.8.2
# A signature that was changed after signing (one hex digit).
mldsa_site mldsa_bad 0.8.2
mldsa_sign site/mldsa_bad/releases/v0.8.2
sig=site/mldsa_bad/releases/v0.8.2/SHA256SUMS.mldsa.sig
first=$(sed -n 's/^signature: \(.\).*/\1/p' "$sig")
if [ "$first" = 0 ]; then sed -i 's/^signature: 0/signature: 1/' "$sig"; else sed -i "s/^signature: $first/signature: 0/" "$sig"; fi

rm test_key # the private half is never committed
