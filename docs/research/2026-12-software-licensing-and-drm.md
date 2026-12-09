# How could Oska support software licensing and DRM in an AI-first, secure-by-default way, and which parts are real protection and which are theater?

Date of access: 2026-12-09

## Summary

Two different problems hide under "licensing". Keep them apart in every ADR.

- **Inbound licence compliance** (the licences of the packages an Oska program uses) is fully solvable, because Oska controls the manifest, the lockfile and the compiler. It needs no secrecy and no trust in the user's machine.
- **Outbound licence enforcement** (stopping a customer from running a program they hold) cannot be solved on hardware the customer controls. This is the same physics as [binary hardening](2026-11-binary-hardening.md) and [embedded assets](2026-11-embedded-protected-assets.md): ADR 0024 and ADR 0060 already refuse to claim confidentiality there. Licence checks are honesty tools and friction, not locks.

Ranked recommendation (details in section 8):

1. **Build:** a required, machine-readable `license` SPDX expression in `oska.toml`, recorded in `oska.lock`, with a build-time policy gate (allow list, exceptions, clarifications) in the style of cargo-deny.
2. **Build:** `oskac licenses` (JSON and human) and an SBOM output (CycloneDX and SPDX) beside the existing authority and crypto reports (ADR 0062).
3. **Build:** an embedded licence-notice manifest in the binary, generated from the lockfile, so attribution duties (MIT, Apache-2.0, MPL, GPL source offers) are met by construction.
4. **Build:** a std library for verifying signed licence tokens offline (Ed25519 or ML-DSA signatures over a canonical payload), with a narrow `LicenseRead`-style capability and a pure verifier that takes the clock as an argument.
5. **Build, later:** optional online activation and revocation as an ordinary network capability, opt-in, with a documented data list.
6. **Build, later and only if asked:** hardware-attestation adapters (App Attest, Play Integrity, TPM quotes) as libraries, not language features.
7. **Do not build:** packers, anti-debug, VM-based protectors, whole-binary encryption, a hidden or default phone-home, a "kill switch", or any claim that a licence check "protects" code.

## 1. Facts about Oska that shape the answer

- Packages are git URLs with no registry and no build scripts; the lockfile records version, commit, SHA-256 and authority per package ([ADR 0010](../adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md), [ADR 0042](../adr/0042-the-manifest-names-dependencies-by-alias-and-the-lockfile-hashes-a-canonical-listing.md)). The lockfile is JSON written only by `oskac`, with a numbered `format`, so a `license` field needs a format bump like the one ADR 0042 made for `edition`.
- The hashed canonical listing covers every file of the package, so any `LICENSE` or `REUSE.toml` file is already hash-pinned. Inference: licence data derived from those files is as tamper-evident as the code.
- The compiler already emits a CycloneDX document for crypto and gates on a committed baseline ([ADR 0062](../adr/0062-the-compiler-emits-a-crypto-report-and-a-crypto-baseline-is-committed.md)). Inference: a licence report and a licence baseline fit the same pattern, and reuse its writer.
- Approval of authority covers a dependency's whole subgraph ([ADR 0041](../adr/0041-a-dependency-approval-covers-its-subgraph-and-packages-come-from-a-cache.md)). Inference: licence policy can use the same shape, one decision at the direct dependency, checked over the subgraph.
- `--harden` and `--obfuscate` are opt-in and independent ([ADR 0023](../adr/0023-compiled-programs-get-a-stack-canary-and-cfi-landing-pads.md), [ADR 0024](../adr/0024-oskac-build-obfuscate-is-an-opt-in-native-backend-pass.md)). `--embed-encrypt` takes its key from outside the binary; `--embed-obscure` bakes it in and is named so ([ADR 0060](../adr/0060-embedded-assets-are-a-checked-handle-and-obscure-is-not-encrypt.md)).
- Time is a pinned-zone snapshot with millisecond instants ([ADR 0043](../adr/0043-time-is-a-pinned-zone-snapshot-with-millisecond-instants-and-explicit-gap-and-fold.md)); network access goes through host-narrowed capabilities ([ADR 0025](../adr/0025-network-access-goes-through-host-narrowed-capabilities.md)); the store signs checkpoints kept outside the directory ([ADR 0053](../adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md)); ML-DSA ships with swappable algorithms ([ADR 0065](../adr/0065-ml-kem-and-ml-dsa-ship-all-their-parameter-sets-and-the-algorithm-is-swappable.md)). I did not re-read ADRs 0025, 0043, 0053 or 0065 for this note beyond their titles; check them before an ADR relies on details.

## 2. Protecting proprietary logic and data beyond what exists

What exists: stack canary and CFI pads, a five-transform obfuscation pass, embedded assets with external-key encryption. The honest model is the attacker controls the machine, so every item below raises cost only.

**Evidence on effectiveness.**

- General-purpose obfuscation cannot hide a program's function from a determined analyst in the black-box model (Barak et al., already cited in the hardening note: https://dl.acm.org/doi/10.1145/2160158.2160159). That result does not say practical obfuscation is useless; it says no guarantee exists.
- There is no agreed way to measure protection strength. A survey of 571 obfuscation papers found nine validity and reproducibility problems in how protections are evaluated (https://arxiv.org/abs/2307.07300). Inference: any vendor claim of "unbreakable" rests on weak evidence, and Oska should not make one.
- I read no peer-reviewed measurement of Denuvo, VMProtect or Themida in this session. Search results led to arXiv work on VM-protected code (https://arxiv.org/pdf/2601.20679, https://arxiv.org/pdf/2603.18355.pdf), which I did not read. Treat commercial-protector effectiveness as an open point; the repo's earlier finding that packers fall to memory dumping is background, not re-verified here.

**LLM-driven reverse engineering.**

- A study of seven commercial LLMs on assembly deobfuscation found results from autonomous success to total failure. Bogus control flow resisted least, flattening moderately, and instruction substitution plus combined techniques most; all models failed on the combined case. The authors conclude LLMs lower the expertise barrier but complex cases still need a human (https://arxiv.org/abs/2505.19887).
- A binary deobfuscation benchmark (BinDeObfBench) reports that reasoning models stay robust under heavy obfuscation and generalize across instruction sets and optimization levels (https://arxiv.org/abs/2604.08083).
- Inference: the two papers disagree in emphasis, and models improve quickly. Plan for the analyst's cost to fall over time. Layered transforms (the "combined" case) are the only configuration both papers show as resistant, which supports ADR 0024's decision to ship the full set together. It does not support promising secrecy.

**What would help, ordered by value for honesty and cost:**

1. **Keep secrets off the client.** Run the proprietary part as a service the customer calls, or ship only a model or data file whose key is supplied per customer through `--embed-encrypt` (ADR 0060). Inference: this is the only approach that changes the threat model instead of the attacker's cost, and Oska already has the pieces.
2. **Do not ship what is not needed:** no symbols, no debug info, no panic-message text beyond what the spec requires, and an `oskac` report that lists what string and type names a build leaves in the binary. Inference: because Oska writes the file, it can prove absence, which a post-link stripper cannot.
3. **Per-customer watermarking** (build-time unique constants or layout choices keyed by customer ID) to trace leaks. This detects and deters, does not prevent, and survives only until the marks are found. Needs a deterministic-build story, since Oska values reproducibility; a watermark makes builds differ by design, so it must be an explicit opt-in flag.
4. **Seed-varied obfuscation** so one deobfuscation recipe does not transfer between builds. Cheap given the backend owns codegen; conflicts with reproducible builds unless the seed is an input recorded in the build report.
5. **Split logic across the trust boundary** with a hardware key store where one exists (section 3), accepting that it varies by platform.

Not worth building: virtualization-based protectors (ADR 0024 already rejects the VM layer), anti-debugging, self-modifying code, or kernel-driver anti-tamper (see section 8).

## 3. Expiry, limited use, trials, feature flags

Yes, an Oska program can do all of these, honestly. The mechanism is a **signed licence token** checked by the program. What can be promised depends on who holds the clock and the state.

**Token format.** A claims-set with `exp`, `nbf`, `iat` and `jti` is defined for JWT (RFC 7519): `exp` means "not accepted on or after", `jti` helps stop replay, and implementers may allow a few minutes of clock skew (https://www.rfc-editor.org/rfc/rfc7519). For a compact binary signed object, COSE is the CBOR counterpart of JOSE; RFC 8152 is obsolete and replaced by RFC 9052 and RFC 9053 (https://www.rfc-editor.org/rfc/rfc8152). Inference: pick one format, not both. COSE with a canonical CBOR payload avoids JSON canonicalization problems and algorithm-confusion headers; a fixed algorithm per token version (no `alg` negotiation) is simpler and safer. This matches ADR 0065's swappable-algorithm story if the version number selects the algorithm.

**What a token can carry:** product ID, licensee ID (opaque), `nbf`/`exp`, feature set, a use or run limit, an optional device-binding value, and a key ID for rotation. Offline verification needs only the vendor's public key, which is public by design and can be embedded without a secrecy claim.

**Defeatable limits, stated plainly:**

| Control | What it gives | How it is defeated |
|---|---|---|
| Expiry date in a signed token | Honest customers get a clear end date | Set the system clock back; patch the check; patch the binary to skip it |
| Run count or trial days stored locally | Friction for casual users | Delete or restore the state file, snapshot a VM, patch the comparison |
| Trial in a signed local record with a monotonic high-water mark | Detects simple clock rollback on the same machine | Restore a backup of the record; run in a fresh VM |
| Feature flags in a token | Clean entitlement, no recompile | Patch the branch; if the feature's code is in the binary, it can be enabled |
| Hardware binding to a machine fingerprint | Stops casual copying of a token between machines | Spoof the fingerprint inputs; run in a VM that reports them |
| Online activation with server-side counting | Real limits on activations, revocation possible | Run a fake activation server; block the network and use a cracked build |
| Server-held feature (logic runs remotely) | Genuinely not copyable | Only by compromising the vendor |

Inference: the only rows that actually enforce anything are the last one and, partly, online activation for server-side resources. Everything that runs a check inside the customer's process is bypassed by patching the check, because the check is code on attacker-controlled hardware.

**Clock and rollback.** Offline, the program can only trust the local clock plus its own evidence. Reasonable and honest mitigations: keep a signed high-water mark of the latest time seen; refuse tokens whose `iat` is later than the clock; accept a bounded skew; report "clock appears to have moved back" as a distinct, user-visible state instead of a silent failure. Offer a longer grace period for clocks that cannot be trusted rather than bricking a legitimate user (a dead battery clock is common).

**Design rules that keep it honest:**

- The verifier is a **pure function** `verify(token, public_key, now) -> Result`, so a test can pin the clock and an agent can reason about it. Time enters as an argument; the capability that reads the clock stays separate.
- The result is a typed value (`Valid`, `Expired`, `NotYetValid`, `ClockSuspect`, `Revoked`, `Malformed`), never a boolean, so the program decides policy and the user can be told the reason.
- A program must never delete user data, encrypt user files, or refuse to export them when a licence ends. Expiry should end new work, not hold existing work hostage. Inference: this is an ethical line and also a support-cost line.
- Gate **features, not code paths that guard secrets**. A feature flag decides which code runs; it does not hide code. Document that.
- Online activation is **opt-in per product, described in the licence UI, and fails open to a grace period** if the server is unreachable.

**Revocation.** Offline tokens cannot be revoked until the program next sees a signed revocation list or a fresh short-lived token. Short expiry plus renewal is the standard trade: shorter tokens mean better revocation and more phone-home. The vendor chooses; Oska should surface the trade in docs, not hide it.

**Platform attestation** proves something about the device or the app instance to a server, not to the offline program:

- Apple App Attest creates a hardware-backed key in the Secure Enclave, has Apple certify it, then the server verifies attestations and assertions. Apple states plainly that an app cannot rely on its own logic for security checks "because a compromised app can falsify the results"; keys do not survive reinstall or device restore, and not every device supports it (https://developer.apple.com/documentation/devicecheck/establishing-your-app-s-integrity.md).
- Google Play Integrity returns app-recognition, device-integrity and licensing verdicts; the default quota is 10,000 requests a day, verdicts should not be cached, and it should be used alongside other anti-abuse signals, not alone (https://developer.android.com/google/play/integrity/overview).
- TPM and platform-key attestation: I did not read a TPM source in this session; treat it as an open item. Inference: all three bind to a vendor-run service and platform identity, so they fit a library layer, not the language.

## 4. Requiring machine-readable licence details for dependencies

Yes, and this is the strongest part of the proposal, because Oska's design (no registry, hash-pinned listing, no build scripts) already gives a tamper-evident source of truth.

**Standards to use.**

- SPDX licence expressions: operators `AND`, `OR`, `WITH`, and `+`; precedence `+`, `WITH`, `AND`, `OR`; `LicenseRef-` for licences off the list (https://spdx.github.io/spdx-spec/v2.3.1/SPDX-license-expressions/). SPDX is also an ISO standard (ISO/IEC 5962); I did not re-verify that here.
- Cargo's `license` field is read as an SPDX 2.3 expression against a pinned list version (3.20 on the page read), and `license-file` is the escape for non-standard terms; crates.io requires one of them (https://doc.rust-lang.org/cargo/reference/manifest.html#the-license-and-license-file-fields). Inference: Oska should copy this exactly, but pin one SPDX list version per edition, as ADR 0068 pins Unicode data.
- REUSE 3.3 asks for copyright and `SPDX-License-Identifier` per file (header, `.license` file, or `REUSE.toml`), full licence texts in `LICENSES/` named by SPDX ID, and deprecates `.reuse/dep5` (https://reuse.software/spec-3.3/). Inference: REUSE is the right per-file layer, but requiring it of every dependency is too strong. Make a package-level `license` mandatory and per-file REUSE data optional but honored when present.
- NTIA minimum SBOM data fields: supplier name, component name, version, other unique identifiers, dependency relationship, author of SBOM data, timestamp (https://www.ntia.gov/sites/default/files/publications/sbom_minimum_elements_report_0.pdf). CycloneDX is standardized as ECMA-424 (2nd edition, December 2025, describing v1.7) and covers licensing and cryptographic artefacts (https://ecma-international.org/publications-and-standards/standards/ecma-424/).
- The EU Cyber Resilience Act (Regulation 2024/2847) is the likely legal driver for SBOMs; the page I fetched held only metadata, so I did not read its text. Verify Annex I wording before an ADR cites it.

**Proposed requirements.**

- `oska.toml` gets a required `license` key (SPDX expression) for any package that is published, and optional `license-file` for `LicenseRef-` cases. A package with no valid expression is `E0xxx` at resolution. Inference: required-for-published but not for the root program keeps hobby code frictionless.
- `oska.lock` format 3 records each package's `license` as the declared expression, plus the SHA-256 of the licence text file. The lockfile stays one key per line (ADR 0042 rules).
- A **clarify** mechanism for dependencies with missing or wrong metadata, bound to file hashes so it expires when the files change. This is how cargo-deny does it (https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html).
- A policy file (or manifest table) with an allow list, per-package exceptions, and a confidence threshold for licence-text matching. Note cargo-deny's lessons: deny lists were removed in favor of deny-by-default, and GNU licences must be listed by exact version form, because `GPL-3.0` and `GPL-3.0-or-later` are different promises (same cargo-deny page).
- Compatibility checks should be advisory unless a policy states a rule. Inference: licence compatibility is a legal judgment, not a decidable property. Oska can flag well-known conflicts (for example an AGPL dependency in a program the policy marks as proprietary and distributed), not prove safety.
- Each of these produces stable error codes and JSON, in line with ADR 0062's style, so agents can act on them.

## 5. Report, enforce, or stay out of the way

**Build-time (yes).**

- `oskac licenses` prints the resolved graph: package, version, SPDX expression, text hash, source URL, policy verdict. JSON for agents, a table for people.
- `oskac build` fails on a policy violation when a policy exists, and warns when there is none. A committed **licence baseline** shows a licence change in a diff at review, exactly as the authority and crypto baselines do (ADR 0062). A dependency that changes from MIT to GPL in a patch release is caught at the one place a person reviews it.
- SBOM export (`oskac sbom --format cyclonedx|spdx`). The signed-release pipeline can attach it, and Sigstore (Fulcio certificates, Rekor transparency log, keyless signatures: https://docs.sigstore.dev/about/overview/) or in-toto attestations are the standard way to publish provenance. Inference: Oska already signs releases with `ssh-keygen` and a second verifier (see the hardening note); adopting Sigstore is a separate decision, not a licensing one.

**In the binary (yes, off by default for size, on for `--release`-style builds).**

- An embedded **notice manifest**: the licence texts and copyright lines of every linked package, readable through `std.embedded` (ADR 0060) and printed by a conventional `--licenses` flag. Attribution duties for MIT and Apache-2.0 are met this way. MPL 2.0 requires source for covered files and notice of how to get it when you distribute an executable (https://www.mozilla.org/en-US/MPL/2.0/); the manifest can carry the source URL and commit, which the lockfile already has.
- Embed the SBOM too, so a customer or auditor can read it from the file. Keep it free of build-machine paths and user names.
- Inference: the notice manifest must not be encrypted or obscured. It exists to be read.

**Runtime licence check API (yes, narrowly).**

- A `std.license` module: `verify(token, key, now)` is pure and needs no capability. Reading the token from a file or env, reading the clock, or contacting an activation server each need an ordinary capability (`FileRead` narrowed to one path, `Clock`, a host-narrowed `Net` per ADR 0025). Inference: no special "licence" authority is needed; a new authority kind should be avoided because it widens every baseline.

**Phone-home and telemetry.**

- Oska should never add a default network call to a compiled program or to `oskac`. A licence server contact is the **program author's** choice, visible in the authority report as a `Net` host, so the same review that catches any network use catches this.
- GDPR gives six lawful bases for processing personal data, including consent, contract and legitimate interests (https://gdpr-info.eu/art-6-gdpr/). Inference: a licence server that stores device IDs, IPs and usage times processes personal data. Activation can rest on contract or legitimate interest; usage telemetry beyond activation should be opt-in consent. I did not read Articles 5 or 7, or the ePrivacy rules on reading device information; check them before the spec says anything about consent wording.
- Data minimization rule for the std library: the activation request sends the token ID, product ID and a salted hash of the binding value, nothing else; the library documents this list in code and in `oskac licenses`.
- An offline mode must exist for every product feature the vendor sells as "works offline".

**Ethical and legal lines.**

- **User freedom.** Do not implement or encourage code that destroys user data, locks users out of their own files, or hides a time-limited licence. Do not build an Oska-wide remote kill switch for programs. The user owns the machine.
- **Copyleft interactions.** AGPL-3.0 section 13 targets remote network interaction; I could not fetch the page this session, so the exact words are unverified here (the GNU site returned an error for both AGPL and GPL pages). GPL-3.0 section 6 and its installation-information rule for user products, and the "no further restrictions" rule in section 10, are the provisions that matter for DRM: Inference: a GPL-licensed dependency linked into an Oska program with licence-check code that blocks modified versions would conflict with those provisions, so the policy gate should flag GPL or AGPL dependencies in programs that use `std.license` for enforcement. This is a flag for a lawyer, not a legal conclusion.
- **MPL 2.0** is file-level copyleft: source-form obligations attach to Covered Software, and a larger work may use other terms (https://www.mozilla.org/en-US/MPL/2.0/). The gate should treat MPL as allowed with a notice duty.
- **SSPL.** Section 13 requires releasing the Service Source Code, including management, UI, API, monitoring, backup and hosting software, for anyone offering the program as a service (https://www.mongodb.com/legal/licensing/server-side-public-license). That page did not state OSI status; commonly reported as not OSI-approved, but I did not verify that. **BSL** (source-available with a delayed change date) I did not read this session. Inference: both are "source-available", not open source. The policy file should have a category for them so that an allow list written for "open source" does not silently accept them. SPDX identifiers exist for them (`SSPL-1.0`, `BUSL-1.1`), which I did not verify against the list.
- **Export control.** Cryptography in a licence verifier is standard signature code; the large legal issues come with encryption of content. I did not research export rules. Open item.
- **Licensing Oska itself.** Oska is Apache-2.0 (per the hardening note). Compiled program output carries no Oska licence terms in this design; confirm that against the runtime libraries linked into every output before the notice manifest ships.

## 6. Prior art in brief

- **cargo-deny** checks licences with an allow list, deny-by-default, `exceptions`, `clarify` bound to file hashes, a match confidence threshold (default 0.8) and a `private` setting for unpublished crates (https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html). **cargo-about** generates licence information for a dependency graph from templates (https://embarkstudios.github.io/cargo-about/). I did not read **cargo-license**. Oska takes cargo-deny's model and builds it in, with the lockfile as the single source.
- **npm and pip** have licence metadata fields; I did not read their specs in this session. Background (unverified here): both permit free-text values and inconsistent data, which is the problem a required, validated SPDX field avoids.
- **Go** detects licences from files in module sources via the `pkg.go.dev` licence detector; not read here. It is the right precedent for hash-checked text matching without trusting declared metadata.
- **Java and .NET** licensing relies on commercial tools and platform features; not read. They show that obfuscation plus licence checks is a long-standing pattern, and that crackers routinely patch the check.
- **Keygen, Cryptlex, LicenseSpring** sell hosted activation, offline tokens, and entitlements; I read no vendor docs, only the general pattern. Their value is operating the server and support, not a stronger local check.
- **Widevine** is a DRM system with an encryption, license service and proxy architecture (https://developers.google.com/widevine/drm/overview). Its protection levels rely on hardware security (TEE) on the device; the page I fetched did not cover the levels, so I take that point from general knowledge, unverified. FairPlay was not read. Inference: serious DRM works only when the vendor controls the hardware root of trust, which a general-purpose compiler cannot supply.
- **Denuvo, VMProtect, Themida**: commercial protectors that use virtualization and anti-tamper. I found no peer-reviewed effectiveness data in the time spent (section 2). Inference: with no evidence of lasting protection, and with the cost to honest users (false positives, performance, antivirus alerts), they are a poor model for Oska.

## 7. What is security theater

- Any licence check inside the customer's process presented as protection. It is a speed bump.
- Anti-debugging and packers (already rejected by ADR 0024).
- Hiding a licence key or public key by obfuscation; a public key needs no hiding, and a secret key must not be in the binary at all.
- "Hardware binding" that hashes easily forged identifiers (MAC address, disk serial) and is presented as unforgeable.
- Encrypting the SBOM or notices.
- Treating a clean licence report as legal advice or as proof of compliance. This echoes ADR 0017: reports are self-assessments of what the tool saw.
- Telling users the binary is "protected" because `--obfuscate` ran. Use the ADR 0024 phrasing: it raises an analyst's cost.

## 8. Ranked list: build, defer, do not build

**Build first (inbound compliance; high value, low risk):**

1. Required SPDX `license` in the manifest; recorded in the lockfile (format bump); `E0xxx` errors; pinned SPDX list per edition.
2. Licence policy gate with allow, exceptions and clarify, plus a committed licence baseline (ADR 0062 pattern).
3. `oskac licenses` and SBOM export (CycloneDX per ECMA-424, SPDX).
4. Embedded notice manifest and SBOM in the binary, readable via `std.embedded`.

**Build next (outbound honesty, optional for authors):**

5. `std.license` token verifier: pure function, canonical signed payload, versioned algorithm, typed result, clock as an argument. A reference clock-rollback high-water-mark helper that is explicitly documented as bypassable.
6. Opt-in online activation as a library using ordinary host-narrowed `Net`, documented data list, grace period, no default endpoint.
7. Per-customer watermark flag and seed-varied obfuscation, each opt-in and recorded in the build report.

**Defer until asked:**

8. Platform attestation adapters (App Attest, Play Integrity, TPM) as separate libraries. Only a server verifies them, so they belong in service code.
9. Sigstore and in-toto attestation of builds and SBOMs, as a release-pipeline decision.

**Do not build:**

10. Packers, anti-debug, VM-based protectors, whole-binary encryption, kernel anti-tamper, a remote kill switch, hidden or default telemetry, automatic legal "compatibility verdicts", or a licence-enforcement authority kind in the baseline.

## 9. Suggested ADR and spec split

- **ADR A: Packages declare an SPDX licence, and the lockfile records it.** Manifest key, expression grammar, SPDX list pin, lockfile format bump, `E0xxx` codes. Amends ADR 0042.
- **ADR B: A licence policy gates the build, and a licence baseline is committed.** Allow list, exceptions, clarify, confidence threshold, categories (permissive, weak copyleft, strong copyleft, network copyleft, source-available, proprietary), advisory compatibility.
- **ADR C: The compiler emits an SBOM and an embedded notice manifest.** Formats, content rules (no paths or names), size, relation to ADR 0060 and ADR 0062.
- **ADR D: Licence tokens are verified by a pure std function.** Token format, algorithm per version, typed result, clock input, honest limits.
- **ADR E: Activation and phone-home are an author's opt-in, visible in the authority report.** Data minimization list, consent wording rules, offline-first grace.
- **Spec tickets:** `oskac licenses` command and JSON schema; lockfile format 3; clarify file format; the token test vectors (including clock edge cases); an `docs/` user guide that says in its first paragraph that a licence check does not protect code.
- **Research follow-ups (not ADRs):** commercial protector effectiveness; GPL and AGPL and DRM; export control; TPM attestation.

## 10. Open questions for the maintainer

1. Is the target "inbound compliance only" for the next milestone, with outbound licensing left to libraries? This note recommends yes.
2. Should `license` be mandatory for the root program, or only for packages other people will depend on?
3. One SPDX list version per edition, or track the current list with a lockfile-recorded version?
4. Token format: COSE with canonical CBOR, or JWT-style JSON? Which signature algorithm first (Ed25519, or ML-DSA from ADR 0065 to stay post-quantum)?
5. Is a per-customer watermark worth breaking byte-for-byte reproducible builds, given the build report records the seed?
6. Should the policy gate refuse GPL or AGPL dependencies for any program that links `std.license`, or only warn?
7. Which categories does Oska treat as "open source" (OSI list or FSF list), and where do SSPL and BSL go by default?
8. Who writes and owns the legal text in the docs (a lawyer's review) so that Oska makes no legal claims?
9. Does the project want a position on a remote kill switch or telemetry, written into the ADR as a refusal, so agents do not propose it?
10. What privacy data may the Oska project itself collect from `oskac` (answer today: none)?

## Prompt-injection notes

No fetched page contained instructions aimed at the research agent. Several fetches returned cached copies, error pages, or redirect stubs (the SPDX 2.3 stub, the GNU AGPL and GPL pages, EUR-Lex, a rate-limited arXiv call); none carried instructions.

## Sources read this session

- Oska files: `docs/research/2026-11-binary-hardening.md`, `docs/research/2026-11-embedded-protected-assets.md`, ADRs 0010, 0023, 0024, 0041, 0042, 0060, 0062 (titles only for 0025, 0043, 0053, 0065, 0068).
- https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html
- https://embarkstudios.github.io/cargo-about/
- https://doc.rust-lang.org/cargo/reference/manifest.html#the-license-and-license-file-fields
- https://spdx.github.io/spdx-spec/v2.3.1/SPDX-license-expressions/
- https://reuse.software/spec-3.3/
- https://www.ntia.gov/sites/default/files/publications/sbom_minimum_elements_report_0.pdf
- https://ecma-international.org/publications-and-standards/standards/ecma-424/
- https://www.rfc-editor.org/rfc/rfc7519
- https://www.rfc-editor.org/rfc/rfc8152
- https://www.mongodb.com/legal/licensing/server-side-public-license
- https://www.mozilla.org/en-US/MPL/2.0/
- https://developer.apple.com/documentation/devicecheck/establishing-your-app-s-integrity.md
- https://developer.android.com/google/play/integrity/overview
- https://developers.google.com/widevine/drm/overview
- https://docs.sigstore.dev/about/overview/
- https://gdpr-info.eu/art-6-gdpr/
- https://arxiv.org/abs/2505.19887
- https://arxiv.org/abs/2604.08083
- https://arxiv.org/abs/2307.07300
- Leads not read: https://arxiv.org/pdf/2601.20679, https://arxiv.org/pdf/2603.18355.pdf, https://dl.acm.org/doi/10.1145/2160158.2160159 (cited via the existing hardening note).
- Failed or empty fetches: GNU AGPL-3.0 and GPL-3.0 pages, EUR-Lex CRA text.
