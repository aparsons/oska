# Releasing Oska

The maintainer runbook for cutting a release, checking it, and keeping the signing setup intact. Users install from https://oskalang.dev. How the installers behave is documented in `docs/guide/install.md`.

## How a release flows

```text
git tag vX.Y.Z on main ─▶ release.yml
  build      7 native builds: Linux gnu and musl on ubuntu-22.04 / -arm, macOS, Windows
             (check-linux-build.sh: gnu needs glibc ≤ 2.35, musl is static)
  assemble   build-vsix.sh: the VS Code extension, oska-vscode.vsix
             image.sh: the image from the two musl builds, its index digest in
             oskac-image-digest; SHA256SUMS: line 1 "# oska-release vX.Y.Z",
             then "<sha256>  <file>" per binary, for oskac-image-digest, for
             oskac.spdx.json (the SPDX SBOM, sbom.sh, from the tag's Cargo.lock)
             and for oska-vscode.vsix
             notes.sh: the release notes, release-notes.md beside the release
             (CHANGELOG.md's vX.Y.Z section and a footer); no section fails
  smoke-image  on ubuntu-24.04 / -arm: each musl build in alpine and in the image
             (smoke-image.sh: --version, oskac run and oskac build of hello.osk,
             oskac test of a one-test file)
  attest     tags only: build provenance for the binaries, oskac-image-digest
             and the vsix, its bundle oskac.intoto.jsonl added to SHA256SUMS;
             SHA256SUMS attested too (SHA256SUMS.intoto.jsonl, unlisted)
  sign       env "release": ssh-keygen -Y sign -n oska-release with RELEASE_SIGNING_KEY,
             and mldsa-sign (an Oska program) with RELEASE_MLDSA_SEED: a second
             signature, SHA256SUMS.mldsa.sig (see "The ML-DSA signature");
             then sign-index.sh: the next release index, -n oska-index, Ed25519 key
  publish    env "release": push-image.sh digest pushes the signed image to
             ghcr.io/aparsons/oskac by digest only, then GitHub Release
             vX.Y.Z with the index beside the files (the source pages.yml
             fetches), its body the notes assemble wrote, then dispatch
             pages.yml on main
  tag-image  env "release", after publish: push-image.sh tags tags the image
             :vX.Y.Z (and :latest), so no tag names an unpublished release
pages.yml ─▶ downloads every release, verify.sh each against site/oska-release.pub
             and the Oska verifier (verify.osk, built natively) too, both must accept,
             stages /releases/vX.Y.Z/ and latest.json, publishes the highest-serial
             index as /release-index.json, pins install.sh/.ps1 to the key and,
             once an index is published, to require it

monthly (1st, 05:17 UTC) or by hand on main ─▶ resign-index.yml
  sign       env "release": waits out any publishing Release or Pages run, then
             sign-index.sh with no tag: the live index re-signed, serial + 1,
             same latest, 90 more days
  publish    replaces the index on the GitHub Release it names, then
             dispatches pages.yml on main
```

On a pull request, `release.yml` does a dry run: the same builds and image smoke test, signed with a throwaway key (the index too, as if none were published), and nothing published or pushed. It builds the Oska verifier with the throwaway key (`scripts/release/build-verifier.sh`), since `stage-site.sh` needs `OSKA_VERIFY`.

## The release assets

`scripts/release/assemble.sh --list` lists the binaries, and a release ships exactly these binaries, each under its own key in `latest.json`'s `binaries` (the name without `oskac-` and `.exe`):

| Asset | Build | Checked in the build job |
|---|---|---|
| `oskac-linux-x86_64-gnu`, `oskac-linux-aarch64-gnu` | the glibc build, on `ubuntu-22.04` / `-arm` | no glibc symbol newer than `GLIBC_2.35` |
| `oskac-linux-x86_64-musl`, `oskac-linux-aarch64-musl` | the musl build, `--target <arch>-unknown-linux-musl` on the same runners | no `PT_INTERP` and no `DT_NEEDED`: static, so it runs on any Linux |
| `oskac-macos-x86_64`, `oskac-macos-aarch64` | on `macos-15-intel` / `macos-latest` | |
| `oskac-windows-x86_64.exe` | on `windows-latest` | |

Every row also checks that `uname -m` is the processor its name says, and that the binary prints its version. `scripts/release/check-linux-build.sh gnu|musl <binary>` does the two Linux checks; run it by hand on a downloaded Linux asset to check it again. `SHA256SUMS` lists all seven, `oskac-image-digest` (see [The container image](#the-container-image)), `oskac.spdx.json` (see [The SBOM](#the-sbom)), `oska-vscode.vsix` (see [The VS Code extension](#the-vs-code-extension)) and, on a tag, the provenance bundle `oskac.intoto.jsonl`, so the signature covers each. ADR 0022 records why Linux has two builds. `scripts/release/check-linux-build-test.sh` tests both checks.

**A breaking rename.** Releases before the two builds shipped `oskac-linux-x86_64` and `oskac-linux-aarch64`. From the first release with them, those files are gone, and `latest.json`'s `binaries` has no `linux-x86_64` or `linux-aarch64` key: it has `linux-x86_64-gnu`, `linux-x86_64-musl`, `linux-aarch64-gnu` and `linux-aarch64-musl` in their place (the macOS and Windows keys are unchanged). Anything that reads the old keys or downloads the old names breaks, an installer saved from before the rename included (`download_failed`); the v0.7.0 notes in the [changelog](../../CHANGELOG.md) say so (under Unreleased until v0.7.0 ships).

## The SBOM

Each release ships `oskac.spdx.json`, an SPDX 2.3 JSON document (data license CC0-1.0, as SPDX requires) that lists every package of the `Cargo.lock` of the tagged commit, the lock `cargo build --locked` builds from. `SHA256SUMS` lists it, so the `oska-release` signature covers it. It is a document, not a binary: `latest.json`'s `binaries` does not list it and the installers never download it. `stage-site.sh` publishes it with the release at `/releases/vX.Y.Z/oskac.spdx.json`.

- **Written by `scripts/release/sbom.sh <tag> Cargo.lock`**, which `assemble.sh` runs, with awk and `jq` only: no network, no extra tool and no third-party action. It describes `oskac`; each other package has its version, its crates.io download location and the checksum Cargo recorded, a `pkg:cargo` locator, and `DEPENDS_ON` edges as the lock has them. The workspace's own crates declare `Apache-2.0`; any other package declares `NOASSERTION`, since the lock holds no license. It lists the lock, so it includes crates only tests or build scripts use. Today every package is a workspace crate.
- **Same bytes for the same input.** The creation time is `SOURCE_DATE_EPOCH` (the tag's commit time, as for the image), and the document namespace names the tag.
- **Fails closed.** `sbom.sh` refuses a missing or empty lock, no `oskac` package, a dependency the lock does not resolve to exactly one package, a bad tag and an unset `SOURCE_DATE_EPOCH`; `assemble.sh` then writes no release. A release never ships without it.
- **Checked in the dry run.** The `assemble` job's "Check the SBOM" step, on every event and before signing, requires the `SHA256SUMS` line, SPDX 2.3, this tag's namespace, one package per lock entry, and `oskac` as the one described package.
- **Verified like every listed file.** `verify.sh` and the Oska verifier need no special case: they accept it because the signed list names its digest, and refuse a changed copy, one the list does not name, and (the Oska verifier) a symlink. `scripts/release/test.sh` has a test for each.
- **Check one by hand:** it is in the list `sha256sum --ignore-missing -c SHA256SUMS` checks (see [Verify an image by its digest](#verify-an-image-by-its-digest) for the signature), and `jq '.packages | length' oskac.spdx.json` must equal `grep -c '^\[\[package\]\]' Cargo.lock` at the tag.

## The VS Code extension

Each release ships `oska-vscode.vsix` (spec #1223, ADR 0067), the extension in `editors/vscode`.

- **A pre-release tag `vX.Y.Z-rc.N` builds the same extension at version `X.Y.Z`,** marked pre-release for VS Code (`vsce package --pre-release`), because a `.vsix` version has no pre-release part; `check-vsix.sh` checks it against the base version.
- **Built by `scripts/release/build-vsix.sh <tag> <out>`** in the `assemble` job before `assemble.sh`: it copies the extension files, runs `npm ci --ignore-scripts` against the pinned lockfile, and runs `@vscode/vsce package` (pinned in `editors/vscode/package-lock.json` like every npm package, ADR 0067; its install scripts do not run, and it only packs). `scripts/release/vsix-normalize.py` then rewrites the zip with sorted entries, the `SOURCE_DATE_EPOCH` time and fixed modes, so two builds of one tag give the same bytes. The package version is the tag's.
- **Not yet installed in VS Code.** No run so far installed the output in VS Code. Do it once by hand before anyone relies on it. `npm audit` reports a moderate `minimatch` advisory in vsce's tree; it affects the build machine only, and nothing of it ships in the `.vsix`.
- **Signed and attested like a binary.** `assemble.sh` copies it and `SHA256SUMS` lists it; the `attest` job attests it with the binaries and checks the attestation before signing. `stage-site.sh` does not list it in `latest.json`'s `binaries` (the installers never download it).
- **Checked by `scripts/release/check-vsix.sh <release-dir> [<public-key>]`**, in the dry run and the `sign` job: listed once with its current digest, a zip with the `.vsix` parts, no name that leaves the archive, no symlink, the tag's version, its `main` file present, and the `oska.server.path` setting in the `application` scope. With a key it also runs `verify.sh`.
- **No marketplace token.** `release.yml` publishes nothing to a marketplace and holds no token for one; a test fails if it names one. Publishing there is a human step, later.
- **Verify one by hand:** download `oska-vscode.vsix`, `SHA256SUMS` and `SHA256SUMS.sig` from the release, check the signature as in [Verify an image by its digest](#verify-an-image-by-its-digest), then `sha256sum --ignore-missing -c SHA256SUMS`. Provenance: `gh attestation verify oska-vscode.vsix --repo aparsons/oska`.

## The second check: the Oska verifier

`scripts/release/verify.osk` is an Oska program that does what `verify.sh` does, with `std.sshsig` and `std.sha2` instead of `ssh-keygen` and `sha256sum`: the SHA256SUMS signature in namespace `oska-release` by the release key, the first line `# oska-release <tag>` matching the directory's name, every other line a 64-hex digest, two spaces and a file name, each listed file's SHA-256, no unlisted file, and `oskac-image-digest` (if there) exactly one `sha256:<64 hex>` line. If the directory holds `release-index.json` and its `.sig`, it also verifies the index in namespace `oska-index` and reports its fields (it does not judge expiry or serial: that is the installers').

- **Pinned key.** The release key is a literal in `verify.osk` (`release_key`); `scripts/release/test.sh` fails unless it is the line of `site/oska-release.pub`. Changing the key means changing both.
- **Shared with the update checker.** The ML-DSA check and its window are the block between `// BEGIN shared` and `// END shared`, the same in `verify.osk` and `crates/oskac/update/checker.osk` (Oska has no include, and a single file cannot import a module). Change both; `crates/oskac/tests/release_shared_source.rs` fails when they differ.
- **Authority.** `main` takes `FsRead`, narrows it once, and has `Stdout`; `oskac check scripts/release/verify.osk` shows no other capability and no audit site, and a test requires that. It cannot write or connect.
- **Run it.** `oskac build scripts/release/verify.osk -o verify-release`, then `OSKA_VERIFY=$PWD/verify-release scripts/release/verify-oska.sh <release-dir> [--format=json]`. Built natively it hashes the seven binaries in seconds. Exit 0 verified, 1 refused. `--format=json` prints `{"ok":false,"code":...}` with the stable codes `bad_signature`, `wrong_tag`, `bad_line`, `checksum_mismatch`, `extra_file`, and `bad_image_digest`, `bad_index`, `unreadable`, `usage`.
- **In the Pages build.** `pages.yml` builds it with the `oskac` it just built and sets `OSKA_VERIFY`. `stage-site.sh` runs it after `verify.sh` on every release (as downloaded, index included) and stops on a refusal, on a missing or unusable `OSKA_VERIFY`, and on any difference in what the two report about the index (`verify-index.sh` and the verifier must read the same serial, expiry and tag). A failure of either check is the same failure: do not publish; treat a disagreement as a bug in one of them, or as a sign of tampering, and find out which before touching either. Never make one check skip when the other passes.
- **Tests.** `scripts/release/test.sh` runs each verifier case (good release, wrong key, tampered binary, moved tag, bad line, extra file, image digests, an index, a release signed in `oska-index`) through both verifiers and requires the same verdict, tests the text and JSON output, and has an attack test: with an `ssh-keygen` and a `sha256sum` that accept everything, `verify.sh` alone passes a tampered release, and the Oska verifier and `stage-site.sh` refuse it. It builds the verifier with `$OSKAC`, or else `cargo build -p oskac`.
- **Where it is stricter or different from `verify.sh`.** It refuses a listed file or `oskac-image-digest` that is a symlink, and a release directory given as a symlink (its directory capability follows none); it exempts `release-index.json` and its `.sig` from "unlisted" but refuses either alone, or a list that names `release-index.json` without its `.sig`; and its index parser refuses string escapes and repeated keys that `jq` would accept.
- **Installers.** They keep `ssh-keygen` and the system SHA-256 tool, because they must run before any Oska is installed.

## The container image

Each release publishes `ghcr.io/aparsons/oskac:vX.Y.Z`, and for a stable release `:latest`: an OCI image index with one image per Linux processor, each holding only the musl build at `/oskac` and an empty `/tmp`, run as user 65532 (ADR 0022).

- **Built from the release's own musl builds.** `assemble.sh` runs `scripts/release/image.sh` on `oskac-linux-x86_64-musl` and `oskac-linux-aarch64-musl`, with `SOURCE_DATE_EPOCH` set to the commit time of the tag, and writes the digest of the image index, one line `sha256:<hex>`, to `oskac-image-digest`. `SHA256SUMS` lists that file, so the `oska-release` signature covers the image. `verify.sh` refuses a digest file that is not exactly that one line. It is not a binary: `latest.json`'s `binaries` does not list it, and the installers never download it.
- **Smoke-tested before signing.** The `smoke-image` job, on `ubuntu-24.04` and `ubuntu-24.04-arm` (22.04's skopeo cannot load into Docker), runs `scripts/release/smoke-image.sh`: each musl build in `alpine` (pinned by digest) and in the image as Docker picks it for that processor, `oskac --version`, `oskac run` and `oskac build` of `examples/hello.osk`, the executable it built, and `oskac test` of a one-test file. `sign` waits for it.
- **Pushed only after signing, and only the signed bytes; tagged only once published.** `scripts/release/push-image.sh` verifies the signed release against `site/oska-release.pub`, and refuses the OCI layout `assemble` wrote unless its index is the signed digest and every blob matches its digest. It pushes those exact bytes with `skopeo copy --all --preserve-digests` and the workflow's own `GITHUB_TOKEN`, by digest, and reads that back: if the registry does not serve the signed digest, it fails before any tag names it. It runs twice. In `publish`, before the GitHub Release is created, `push-image.sh digest` pushes by digest only, with no tag. In `tag-image`, which needs `publish` and so runs only once the GitHub Release exists, `push-image.sh tags` does the same checks and push again, then tags `vX.Y.Z`, and `latest` only when the signed release index beside the release names this release, so `latest` never moves back, as the index never does (see [The release index](#the-release-index)); each tag is read back too. So a release that fails to publish leaves at most an untagged image, and no public tag ever names a release that was not published. Only `publish` and `tag-image` have `packages: write`; `scripts/release/test.sh` fails if another job gets it, or if a tag is pushed before `gh release create`. They use the runner's own `skopeo` and install nothing.
- **If a push fails.** In `publish`, before the GitHub Release exists, nothing is published: fix it and run the failed jobs again (a re-run pushes the same bytes), or, if the fix changes the release, delete the git tag and tag again (see [Cutting a release](#cutting-a-release)). In `tag-image`, the release is already published and its image can be pulled by digest; only the tags are missing. Run the failed jobs again: that re-runs `tag-image` alone, with the same signed bytes. Never delete the git tag of a published release to tag it again: that would move `:vX.Y.Z` to other bytes. Fix forward with a new patch release instead.
- **The package's visibility.** The first push creates the package private. Once, in the package's settings on GitHub, make it public, and check that it is linked to this repository with "Actions" access for it. Nothing in the repo can check this.

### Verify an image by its digest

Users pull by digest, never by tag, and a tag can move. To check that a digest is the one a release signed:

```
v=vX.Y.Z
curl -fsSO "https://oskalang.dev/releases/$v/SHA256SUMS" -O "https://oskalang.dev/releases/$v/SHA256SUMS.sig" \
  -O "https://oskalang.dev/releases/$v/oskac-image-digest"
curl -fsS https://oskalang.dev/oska-release.pub -o oska-release.pub
ssh-keygen -l -E sha256 -f oska-release.pub    # must print the fingerprint below
printf 'oska-release %s\n' "$(cat oska-release.pub)" > allowed
ssh-keygen -Y verify -f allowed -I oska-release -n oska-release -s SHA256SUMS.sig < SHA256SUMS
head -n 1 SHA256SUMS                          # must be: # oska-release vX.Y.Z
sha256sum --ignore-missing -c SHA256SUMS      # oskac-image-digest: OK
digest=$(cat oskac-image-digest)
docker run --rm -v "$PWD:/w" -w /w "ghcr.io/aparsons/oskac@$digest" --version
```

`ssh-keygen -l` must print `SHA256:PjwTDycs560g1ktWC/gdznamSkzm4xH+OAdfntNaW4o`, the key's fingerprint (see [Repository configuration](#repository-configuration-it-depends-on)): the site serves the key, so a site that serves another key and signs with it would otherwise pass. Or use `site/oska-release.pub` from a clone. Pulling `ghcr.io/aparsons/oskac@<digest>` makes Docker check every byte against that digest. To see that a tag points at it: `skopeo inspect --raw docker://ghcr.io/aparsons/oskac:$v | sha256sum` prints the same hex.

To check that the image holds exactly the signed binaries, rebuild it from them: download `oskac-linux-x86_64-musl` and `oskac-linux-aarch64-musl` into the same directory, then, in a clone of the repo checked out at the tag, so `image.sh` is the one that built the release (a later one may write other bytes),

```
git checkout "$v"
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$v") \
  scripts/release/image.sh oskac-linux-x86_64-musl oskac-linux-aarch64-musl "$(mktemp -d)/image"
```

It must print the digest in `oskac-image-digest`.

## The release index

`/release-index.json` tells the installers which release is the latest. They trust it because it is signed, unlike `latest.json`, which stays unsigned, unchanged and informational. Without it, whoever could change `latest.json` could hold users on an old, genuine release.

```json
{
  "schema": 1,
  "serial": 4,
  "issued": "2026-11-13T10:00:00Z",
  "expires": "2027-02-11T10:00:00Z",
  "latest": {"tag": "v0.4.0", "version": "0.4.0"}
}
```

- **Signed with the release key, in its own namespace.** `/release-index.json.sig` is an `ssh-keygen -Y sign -n oska-index` signature, so an index signature never passes for a release signature (`oska-release`), or the reverse.
- **`serial` only goes up.** `sign-index.sh` reads the live index, verifies it, and signs its serial + 1 (1 if none is published). The largest serial is 999999999999999 (15 digits), in `verify-index.sh`, `sign-index.sh` and both installers alike. `latest` is the live index's, or the release's tag if that is a newer stable release, so it never moves back. The signing step refuses a key whose public half is not `site/oska-release.pub`, as `sign.sh` does.
- **It expires 90 days after it is signed.** Installers warn when fewer than 30 days remain, and refuse an expired index (`stale_index`), so a freeze lasts at most 90 days. `--version X` never reads the index, so a named release still installs.
- **Installers refuse a lower serial than the one they last accepted** (`rollback_refused`), which the install receipt records as `index_serial`.
- **Where it lives.** The release run attaches the index to the tag's GitHub Release. `stage-site.sh` takes every index out of its release directory before verifying the release, so a release directory still holds only what `SHA256SUMS` lists. It verifies every index, and stops the build if one does not verify, if two different ones have the same serial, or if the one with the highest serial names a release that is not published. It publishes the one with the highest serial and warns (a `::warning::` annotation) when it expires within 30 days.
- **An expired index does not stop the Pages build.** `stage-site.sh` still publishes it, with a `::warning::` that it has expired, so the rest of the site deploys, and the installers stay pinned to require it. They refuse it with `stale_index`, so only installing the latest release fails, and `--check` with it: `--version X` and `--uninstall` work as before. The Pages run's smoke job then fails at the install step until the index is re-signed (below).
- **Pinning.** When `stage-site.sh` publishes an index, `pin.sh --require-index` pins the installers to require it, as they are pinned to the key. From then on, installers take the latest release only from the verified index and report `index_verified: true`. Before the first index exists, they read `latest.json` and report `index_verified: false`, so the change needed no rollout window.

### The monthly re-sign

Releases can be months apart, so `resign-index.yml` re-signs the index on the 1st of every month, unattended, with the release key. A live index is then never more than about a month old, and the 30-day warning never fires while the workflow works.

- **The key now signs without a person present.** Besides a `v*` tag push, a scheduled or dispatched run on `main` reads `RELEASE_SIGNING_KEY`. It can sign only what `sign-index.sh` signs: the live index, verified first, with its serial + 1 and the same `latest`. It names no new release, and it refuses to sign over an index that does not verify. Only its `sign` job reads the key; the `publish` job, which uploads, has no access to it. `scripts/release/test.sh` fails if any job outside the `release` environment reads the key, or if a third job starts reading it.
- **What it does.** It waits (up to 6 minutes) while a Release or Pages run is under way (a pull request's dry run does not count, since it publishes nothing), since either could publish an index with the serial it is about to sign. Then it signs, replaces `release-index.json` and its signature on the GitHub Release that the index names (`gh release upload --clobber`), and dispatches `pages.yml`. With no index published yet it signs nothing and says so.
- **Run it by hand** when an index expires within 30 days, or has expired, and the workflow has not run since: `gh workflow run resign-index.yml --ref main`. Any other ref is refused.

**If the workflow fails,** the index keeps its current expiry, so there are about 60 days before installs fail. Read the failed run:

- *A Release or Pages run is under way:* run it again once that run has finished.
- *The `sign` job is refused by the environment* ("not allowed to deploy to release"): the `release` environment no longer admits `main` (see [Repository configuration](#repository-configuration-it-depends-on)).
- *`the RELEASE_SIGNING_KEY secret is not set`, `does not match the published key`, or `does not verify`:* the key or the live index is wrong. Do not re-run it until you know why; a live index that does not verify may mean the site was altered.
- *The Pages run it dispatched fails* with `the release indexes in ... differ but both have serial N`: a release run signed at the same time from the same live index. Delete `release-index.json` and its `.sig` from the older of the two GitHub Releases, dispatch `pages.yml`, then run `resign-index.yml` again.

If the workflow cannot run at all before the index expires, re-sign it by hand from the offline backup of the key, then dispatch `pages.yml`. Otherwise "install latest" fails with `stale_index` for everyone:
```
scripts/release/sign-index.sh release-key site/oska-release.pub https://oskalang.dev out
gh release upload vX.Y.Z out/release-index.json out/release-index.json.sig --clobber
```
`vX.Y.Z` is the release that `out/release-index.json` names (`jq -r .latest.tag`). Shred the plaintext key afterwards.

Check the live index by hand:

```
curl -fsSO https://oskalang.dev/release-index.json -O https://oskalang.dev/release-index.json.sig
printf 'oska-index namespaces="oska-index" %s\n' "$(cat site/oska-release.pub)" > allowed_index
ssh-keygen -Y verify -f allowed_index -I oska-index -n oska-index -s release-index.json.sig < release-index.json
jq . release-index.json
```

`scripts/release/verify-index.sh <dir> site/oska-release.pub` does the same checks, and the format check too, on a directory holding both files.

## The release notes

Each GitHub Release's body is its version's section of `CHANGELOG.md`, then a footer: the download page `https://oskalang.dev/releases/vX.Y.Z/`, the release key's fingerprint, the image as `ghcr.io/aparsons/oskac@sha256:…` and the version's anchor on `https://oskalang.dev/changelog.html`. `scripts/release/notes.sh <tag> CHANGELOG.md site/oska-release.pub [oskac-image-digest]` prints it.

- **A body over 120,000 bytes is cut.** GitHub refuses a release body of more than 125,000 characters (HTTP 422, "body is too long"), which stopped the `v0.7.0-rc.1` run in `publish`, after `assemble` had passed. `notes.sh` now drops the section's last top-level bullets (never those under `### Security fixes`, never part of a bullet or a code block) until the body fits, adds one line that says how many are left out and links `/changelog.html`, and fails if it cannot fit. `assemble` runs it, so the dry run checks the size. Keep each release's section short enough that nothing is cut, since a reader of the GitHub page sees only the start.
- **A pre-release uses its base version's section:** `vX.Y.Z-rc.N` takes `## vX.Y.Z`.
- **Computed, not typed.** The fingerprint comes from `site/oska-release.pub` and the digest from the signed `oskac-image-digest`. Relative links in the section point at the tag's files on GitHub.
- **Before signing.** `assemble` writes it to `release/release-notes.md`, beside `release/vX.Y.Z/`: `SHA256SUMS` does not list it and it is not uploaded as an asset. No section, an empty one, or a digest file that is not one `sha256:<hex>` line fails the run before `sign`, and the pull request's dry run the same way.
- **Kept on `main`.** Each `/releases/vX.Y.Z/` page links its version's anchor on `/changelog.html`, built from `main`, so the Pages link check fails the deploy when a published tag has no `## vX.Y.Z` section there.
- **Set once.** `publish` passes it to `gh release create --notes-file`, so it never goes through a command line. No workflow rewrites a body; a fix to old notes reaches `/changelog.html` at the next Pages deploy, and the GitHub body only by hand (`gh release edit vX.Y.Z --notes-file …`, with the output of `notes.sh`).
- **Not signed.** The signature covers `SHA256SUMS`, not the notes.

## Repository configuration it depends on

Nothing in the repo can check these settings, so verify them before a release.

- **Secret `RELEASE_SIGNING_KEY`:** an ed25519 OpenSSH private key with no passphrase. Its public half is `site/oska-release.pub`, fingerprint `SHA256:PjwTDycs560g1ktWC/gdznamSkzm4xH+OAdfntNaW4o`. It should live in the `release` environment, not at repository level.
- **Environment `release`:** deployment limited to tags matching `v*` and the branch `main`. No required reviewers (decided 2026-11-10). `main` is admitted only so that `resign-index.yml` can re-sign the index unattended ([#202](https://github.com/aparsons/oska/issues/202)); GitHub cannot admit one workflow, only refs, so every workflow on `main` could now name the environment. That is bounded by `main` changing only through reviewed pull requests, and by `scripts/release/test.sh`, which allows the key in exactly two jobs: `release.yml`'s `sign` and `resign-index.yml`'s `sign`.
- **Ruleset "Release tags":** on `refs/tags/v*`, it restricts creation, update and deletion, and only repository admins may bypass it.
- **Package `ghcr.io/aparsons/oskac`:** public, linked to this repository, with "Actions" access for it, so the release's `GITHUB_TOKEN` can push to it (see [The container image](#the-container-image)). It does not exist until the first release that pushes the image.
- **Environment `github-pages`:** deployment from `main` only. Pages uses `build_type=workflow`, the custom domain `oskalang.dev`, and enforced HTTPS.
- **Runners:** `ubuntu-22.04-arm` and `macos-15-intel` must stay available to this repo. It is public, so GitHub-hosted runners, macOS included, cost nothing. The PR dry run shows they are.

## Cutting a release

1. **Bump `[workspace.package] version` in `Cargo.toml`** to `X.Y.Z` in a normal PR, refreshing `Cargo.lock`, and set the same `version` in `plugins/oska/.claude-plugin/plugin.json` (the Claude Code plugin; `agent_setup` fails when the two differ). In the same PR, rename `## Unreleased` in `CHANGELOG.md` to `## vX.Y.Z` and put `Released YYYY-MM-DD.` under it, the planned tag date; correct the date in a later PR if the tag is later. The Release dry run fails when `CHANGELOG.md` has no section for the version, or an empty one (`scripts/release/notes.sh`). The section must stay on `main` after the release: each `/releases/vX.Y.Z/` page links `/changelog.html#vXYZ`, and the Pages link check fails the deploy when `CHANGELOG.md` on `main` has no `## vX.Y.Z` section for a published tag. Merge the PR once `scripts/check.sh` passes and the PR checks are green, including the Release dry run.
   - **The root store.** `std.x509` carries a pinned copy of Mozilla's roots. Before the bump, update it to the NSS release tag that the Firefox release you follow ships with, as [the x509 guide](../guide/x509.md#updating-the-roots) says, and run `bash scripts/x509-roots/verify.sh` (it needs the network) to check that the committed module is exactly what the generator makes from that tag. Add a line to `CHANGELOG.md` when the roots change.
   - **A pre-release** `vX.Y.Z-rc.N` sets the version to `X.Y.Z-rc.N`, but its notes stay under the base heading `## vX.Y.Z`, the section `notes.sh` and the release pages read; `crates/oskac/tests/changelog.rs` requires that section for a pre-release version. The bump for the first pre-release of `X.Y.Z` renames `## Unreleased` to `## vX.Y.Z`, dated for that pre-release. A later pre-release, or `X.Y.Z` itself, moves any lines added under a new `## Unreleased` since then into `## vX.Y.Z`, removes that `## Unreleased`, and sets the date to the new tag's.
   - **Open pull requests that add changelog lines.** Once the bump is on `main`, merge `main` into each open PR that touches `CHANGELOG.md`, or check where its lines land. The union driver puts a line that PR added under `## Unreleased` under the released `## vX.Y.Z` instead, with no conflict; move it back under a new `## Unreleased`.
2. **Tag the merge commit:**
   ```
   git checkout main && git pull --ff-only
   git tag -a vX.Y.Z -m "oska vX.Y.Z" && git push origin vX.Y.Z
   ```
   The push reports "Bypassed rule violations". That is the admin bypass of the tag ruleset working as intended.
3. **Watch the tag's Release run** until build, assemble, smoke-image, attest, sign, publish and tag-image are all green. Nothing is published before `publish` creates the GitHub Release; before that, `publish` has at most pushed the image by digest, with no tag. If a job fails before the GitHub Release exists, delete the tag, fix the problem, and tag again. Once it exists, never delete the tag: if only `tag-image` failed, run the failed jobs again; for anything else, fix forward with a new patch release (see [If a push fails](#the-container-image)). Every release job is bounded by `timeout-minutes` (build 20, smoke-image 15, the others 10), so a stuck one turns red by itself. A cancelled run is not a failed release: a superseded dry run on a pull request is cancelled on purpose, and a tag's run is never cancelled by a later push.
4. **Watch the Pages run that `publish` dispatches.** Its smoke job must end with `ok: https://oskalang.dev installs oskac X.Y.Z, and it runs`. Once an index is published, the line before it must read `the install verified release index serial N, which names X.Y.Z`. Its build job logs `published release index serial N`. A `::warning::` that the index expires within 30 days means the monthly re-sign has not run: see [The monthly re-sign](#the-monthly-re-sign).
   - The warning `no release is published` means the deploy ran before GitHub listed the new release ([#89](https://github.com/aparsons/oska/issues/89)).
   - Run `gh workflow run pages.yml --ref main` and check again.
   - A link check failure on `changelog.html#vXYZ` from a `/releases/vX.Y.Z/` page means `CHANGELOG.md` on `main` has no `## vX.Y.Z` section (or its heading changed): add or restore it in a PR, then run `gh workflow run pages.yml --ref main`.
   - A `::warning::` that the index has expired, with the smoke job failing on `stale_index`, means the monthly re-sign has not run: run it now (see [The monthly re-sign](#the-monthly-re-sign)).
5. **Name the new release in the docs** in a normal PR: "The latest release is **vX.Y.Z**" in `docs/guide/install.md` and `docs/guide/index.md`, which `crates/oskac/tests/front_door.rs` holds to the same version. The release's notes are already in `CHANGELOG.md` (step 1); nothing else is written after a release. For the first release with the two Linux builds, "Verify a release by hand" must download `oskac-linux-x86_64-gnu` in place of `oskac-linux-x86_64` once it names that release.

## Checking a published release

- `curl -fsS https://oskalang.dev/latest.json` reports `"version": "X.Y.Z"`, `"tag": "vX.Y.Z"` and the key's `"signing_key_fingerprint"`.
- `/releases/vX.Y.Z/` serves `SHA256SUMS`, `SHA256SUMS.sig`, the 7 binaries (see [The release assets](#the-release-assets)), `oskac-image-digest`, `oskac.spdx.json` (valid JSON, `spdxVersion` `SPDX-2.3`, and its SHA-256 is in `SHA256SUMS`; see [The SBOM](#the-sbom)), and from v0.7.0 `oska-vscode.vsix` (its SHA-256 is in `SHA256SUMS` too; see [The VS Code extension](#the-vs-code-extension)), `oskac.intoto.jsonl` and `SHA256SUMS.intoto.jsonl`.
- `ghcr.io/aparsons/oskac:vX.Y.Z` is the signed digest (see [Verify an image by its digest](#verify-an-image-by-its-digest)), and so is `:latest` for a stable release.
- Verify the signature against the committed key:
  ```
  printf 'oska-release %s\n' "$(cat site/oska-release.pub)" > allowed
  ssh-keygen -Y verify -f allowed -I oska-release -n oska-release -s SHA256SUMS.sig < SHA256SUMS
  ```
- Check the build provenance (from v0.7.0). Download a binary and run `gh attestation verify <binary> -R aparsons/oska`. It must print `Verification succeeded!` and name `release.yml` at the tag. Then download `SHA256SUMS` and run the same command on it. The release must hold `oskac.intoto.jsonl`, listed in `SHA256SUMS`, and `SHA256SUMS.intoto.jsonl`, which the list cannot name (`verify.sh` allows it by name). The attest job runs the same check on every binary and on `SHA256SUMS` (step "Verify the attestations") before `sign` and `publish`, so a failure there leaves no GitHub Release: delete the tag, fix, and tag again. Threads cannot push tags, so that step has not run live; watch it on the first tag with attestations, and run the check by hand once from outside the workflow.
- Run a real install into a scratch home:
  ```
  curl -fsSL https://oskalang.dev/install.sh | OSKA_HOME=$(mktemp -d) sh -s -- --json
  ```
  It must print `"ok": true`, `"checksum_verified": true` and `"signature_verified": true`, and, once an index is published, `"index_verified": true`. The installed `oskac --version` must print `oskac X.Y.Z`.
- Check the index by hand (see [The release index](#the-release-index)): it verifies, its `latest.version` is `X.Y.Z`, its serial is one above the previous one, and it expires in about 90 days. `sh -s -- --check --json` reports the same with `"index_verified": true`.

## The ML-DSA signature

Every release is signed twice: `SHA256SUMS.sig`, an Ed25519 SSH signature that the installers and `verify.sh` check, and `SHA256SUMS.mldsa.sig`, a pure ML-DSA-65 signature (FIPS 204) that the Oska verifier checks. The maintainer decided the design on 2026-12-29 (ticket #1372, [ADR 0061](../adr/0061-tls-offers-ml-kem-by-default-and-the-algorithm-policy-follows-nist-ir-8547.md)).

- **The file.** Four lines: `oska-mldsa-sig-v1`, `namespace: oska-release`, `key: <SHA-256 of the public key, hex>`, `signature: <3309 bytes, hex>`. The signature covers the bytes of `SHA256SUMS`, and the namespace `oska-release` is the ML-DSA context, so it cannot pass for a signature of anything else. `SHA256SUMS` does not list it (as it does not list `SHA256SUMS.sig`); `verify.sh` allows it by name and does not check it, because `ssh-keygen` reads no ML-DSA.
- **The key.** `site/oska-release-mldsa.pub` holds one line, `oska-mldsa65 <3904 hex digits> oska-release`. `verify.osk` pins that line as a literal and a test (`test_the_oska_verifier_pins_the_committed_ml_dsa_release_key`) fails unless they agree. The private key is a 32-byte seed in the secret `RELEASE_MLDSA_SEED` of the environment `release`, with one offline copy kept by the maintainer.
- **Signing.** The `sign` job builds `scripts/release/mldsa-sign.osk` with the release's own attested `oskac`, before the step that holds a secret, then `sign.sh` runs it with the seed on standard input (never in an argument). The signer derives the key pair from the seed, refuses unless its public key is `site/oska-release-mldsa.pub`, signs hedged with 32 random bytes, checks its own signature and only then writes the file. The release dry run does the same with a throwaway key made by `mldsa-keygen.osk`.
- **Checking by hand.** `verify-release <dir>` (the Oska verifier) prints `ML-DSA-65 signature: ok` for a release that has the file. `oskac self check` does the same for the release it downloads.
- **The window.** Releases before v0.8.2 need only the Ed25519 signature (v0.7.0 and older have no ML-DSA one; v0.8.0 and v0.8.1 carry both). From v0.8.2 on the Oska verifier refuses a release without a valid ML-DSA signature (`mldsa_required_*` in `verify.osk`). If the release before v0.8.2 is not v0.8.1, change those three numbers before cutting it so that two releases are dual-signed first. A release that has the file always verifies it, in or out of the window.
- **What stays Ed25519.** The shell and PowerShell installers, which run before any Oska exists and use `ssh-keygen`, and the release index (`-n oska-index`) with its monthly re-sign. They check only the Ed25519 signature, so a first install is protected by Ed25519 alone until a post-quantum bootstrap exists. Say so in any release note that touches them.

### Provisioning the key (once, before the first dual-signed release)

The key committed in `site/oska-release-mldsa.pub` is a placeholder made on 2026-12-29 whose seed was thrown away. The `sign` job fails on it (the signer refuses a seed whose public key is not the committed one), so a release cannot go out signed by nobody. To replace it:

1. Build `oskac` from main, since a released `oskac` before this change cannot build the key tools: `git clone https://github.com/aparsons/oska && cd oska && cargo build --release -p oskac`. The binary is `target/release/oskac`.
2. Build the generator: `target/release/oskac build scripts/release/mldsa-keygen.osk -o /tmp/mldsa-keygen`.
3. Make the key in a private directory: `umask 077 && mkdir -m 700 ~/mldsa-key && cd ~/mldsa-key && /tmp/mldsa-keygen > key.txt && head -n 1 key.txt > public.txt && sed -n 2p key.txt > seed.txt` (the umask and the folder mode keep every file private to you). `public.txt` is the public key line, `seed.txt` the secret seed.
4. Check that the seed makes that public key. Build the signer with `target/release/oskac build scripts/release/mldsa-sign.osk -o /tmp/mldsa-sign`, then `mkdir t && echo x > t/SHA256SUMS && /tmp/mldsa-sign t public.txt < seed.txt && rm -r t`. It prints `mldsa-sign: signed t with key ...`; a mismatch prints `the seed's public key is not the one in the public key file`.
5. Store the seed without showing it: `gh secret set RELEASE_MLDSA_SEED --env release -R aparsons/oska < seed.txt`, or paste the second line of `key.txt` at Settings, Environments, `release`, Add environment secret. Keep one offline copy of `seed.txt`. A trailing newline is fine: the signer reads one line.
6. In the checkout: `scripts/release/pin-mldsa-key.sh ~/mldsa-key/public.txt` writes `site/oska-release-mldsa.pub` and the pinned lines of `verify.osk` and `crates/oskac/update/checker.osk` (it needs a real file, not `<(...)`).
7. Delete the secret files: `rm ~/mldsa-key/key.txt ~/mldsa-key/seed.txt` once the offline copy is safe.
8. Run `bash scripts/release/test.sh`, commit the three files in a pull request (a change to a pinned key is a human merge) and merge. The next release is signed with both keys.

The stored secret cannot be read back. The `sign` job runs the check of step 4 itself and refuses a seed whose public key is not the committed one, before anything is published, so a wrong secret fails the job and releases nothing.

To rotate the key, repeat the steps with a new key. A verifier built before the rotation does not accept a release signed with the new key, as with the Ed25519 key (see [The signing key](#the-signing-key)).

## The signing key

- **Don't rotate it casually.** Every downloaded installer has the public key built in, so after a rotation those copies refuse new releases. Users have to re-download the installer.
- **Backups:** a passphrase-encrypted copy of the private key is kept offline by the maintainer. Nothing in the repo or on the site holds it.
- **To rotate:**
  1. Generate a new ed25519 key with no passphrase, in memory.
  2. Set it as the `release` environment's `RELEASE_SIGNING_KEY`.
  3. Commit its public half as `site/oska-release.pub`. The Pages build then publishes it and re-pins the installers.
  4. Shred the plaintext.
  5. Make a new encrypted backup.
  6. Announce the new fingerprint, and update it in this file, `SECURITY.md` and `docs/guide/install.md`. `crates/oska-run/tests/security_policy.rs` fails until every copy matches the committed key. `latest.json`'s `signing_key_fingerprint` is computed from the key by `stage-site.sh`.

  Releases already published stay signed by the old key. `stage-site.sh` checks every GitHub Release against the current key and stops the whole Pages build on the first one that fails. So before committing the new public key, re-sign each old release's `SHA256SUMS` with the new key, or delete those GitHub Releases.

  The same goes for the release index. Delete `release-index.json` and `release-index.json.sig` from every GitHub Release, then sign the next index with the new key, continuing the serial of the live index, which the old key signed:
  ```
  scripts/release/sign-index.sh --previous-key old-release.pub new-key new-release.pub https://oskalang.dev out
  gh release upload vX.Y.Z out/release-index.json out/release-index.json.sig
  ```
  `vX.Y.Z` is the newest stable release. Installers already pinned to the old key refuse the new index with `bad_index`; like their copies of the old key, they have to be downloaded again. An `oskac` built before the rotation reports `bad_index` from `self check` and `self update` for the same reason: the fix is to re-run the installer (downloaded again), which pins the new key.
