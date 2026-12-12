#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Check the VS Code extension of a release directory (spec #1223, ADR 0067).
#
#   scripts/release/check-vsix.sh <release-dir> [<public-key>]
#
# <release-dir> is named for its tag (vX.Y.Z). Checks that:
#   1. oska-vscode.vsix is a regular file that SHA256SUMS lists once, with the
#      digest the file has now, so a changed file fails;
#   2. it is a zip with the .vsix parts (`[Content_Types].xml`,
#      `extension.vsixmanifest`, `extension/package.json`), no name that leaves
#      the archive, and no symlink;
#   3. its package.json and its manifest carry this tag's version, its main
#      file is in it, and its `oska.server.path` setting has the `application`
#      scope (user settings only);
#   4. with <public-key>, the release verifies as verify.sh checks it: the
#      signature of SHA256SUMS, and every listed file.
# Provenance is checked by the release workflow's attest job, which attests this
# file with the binaries and verifies the attestation before anything is signed.
# Exits non-zero, naming the problem, if any check fails. No token is read.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)

die() {
  echo "check-vsix.sh: $*" >&2
  exit 1
}

[ $# -eq 1 ] || [ $# -eq 2 ] || die "usage: check-vsix.sh <release-dir> [<public-key>]"
dir=$1
tag=$(basename "$(cd "$dir" && pwd)")
[[ $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+)(-[0-9A-Za-z.]+)?$ ]] || die "$dir is not named for a release tag vX.Y.Z or vX.Y.Z-rc.N"
version=${BASH_REMATCH[1]}
vsix=$dir/oska-vscode.vsix

[ -f "$vsix" ] && [ ! -L "$vsix" ] || die "no regular file $vsix"
[ -f "$dir/SHA256SUMS" ] || die "no $dir/SHA256SUMS"
[ "$(grep -c '^[0-9a-f]\{64\}  oska-vscode\.vsix$' "$dir/SHA256SUMS")" = 1 ] ||
  die "SHA256SUMS does not list oska-vscode.vsix exactly once"
listed=$(sed -n 's/^\([0-9a-f]\{64\}\)  oska-vscode\.vsix$/\1/p' "$dir/SHA256SUMS")
actual=$(sha256sum "$vsix" | cut -d' ' -f1)
[ "$listed" = "$actual" ] || die "oska-vscode.vsix has SHA-256 $actual, SHA256SUMS lists $listed"

python3 - "$vsix" "$version" <<'PY' || exit 1
import json, sys, zipfile
path, version = sys.argv[1:]
def die(message):
    sys.exit(f"check-vsix.sh: {message}")
try:
    archive = zipfile.ZipFile(path)
except zipfile.BadZipFile:
    die("oska-vscode.vsix is not a zip")
names = archive.namelist()
for part in ("[Content_Types].xml", "extension.vsixmanifest", "extension/package.json"):
    if part not in names:
        die(f"the .vsix has no {part}")
for info in archive.infolist():
    if info.filename.startswith("/") or ".." in info.filename.split("/"):
        die(f"the .vsix holds {info.filename}, which leaves the archive")
    if (info.external_attr >> 28) == 0xA:
        die(f"the .vsix holds a symlink, {info.filename}")
if archive.testzip() is not None:
    die("a member of the .vsix is damaged")
package = json.loads(archive.read("extension/package.json"))
if package.get("version") != version:
    die(f"package.json has version {package.get('version')}, the tag's is {version}")
manifest = archive.read("extension.vsixmanifest").decode()
if f'Version="{version}"' not in manifest:
    die(f"extension.vsixmanifest does not carry version {version}")
main = package.get("main", "").removeprefix("./")
if f"extension/{main}" not in names:
    die(f"the main file {main} is not in the .vsix")
setting = package["contributes"]["configuration"]["properties"]["oska.server.path"]
if setting.get("scope") != "application":
    die("oska.server.path does not have the application scope: a workspace could choose the program")
PY

if [ $# -eq 2 ]; then
  "$here/verify.sh" "$dir" "$2"
fi
