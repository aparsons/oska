# TLS offers an ML-KEM hybrid by default, and the algorithm policy follows NIST IR 8547

An attacker can record TLS traffic today and decrypt it once a quantum computer exists, and only the key exchange has to resist that now. `std.tls` therefore offers the hybrid X25519MLKEM768 first and X25519 second, in the first release that has ML-KEM, with no opt-in. X25519 then P-256 stay the fallback order of ADR 0012 for a server that does not offer the hybrid. A manifest switch turns the hybrid off, so a middlebox that breaks on the larger handshake is never a dead end. The switch is provisional: it goes once the hybrid is proven in the field. The ML-KEM is written in Oska on secret integers ([ADR 0012](0012-tls-git-and-crypto-are-written-in-oska.md)), like the rest of `std`'s crypto.

This amends [ADR 0012](0012-tls-git-and-crypto-are-written-in-oska.md), whose key exchange was X25519 with a P-256 fallback. It also goes further than that record's stance on assurance: the ML-KEM has no external audit, and it is the default for every program that connects. The evidence that stands in for an audit, which this record also declines, is NIST's known-answer vectors, Project Wycheproof's edge cases, and a live interoperability job against servers that offer the hybrid. The hybrid keeps X25519, so a flaw in ML-KEM alone does not expose the traffic to an attacker without a quantum computer.

- **Policy.** A program's **algorithm policy** lists the algorithms it may use, with a warn date and a fail date for each quantum-vulnerable one. The default follows NIST IR 8547: RSA, ECDSA, EdDSA and finite-field and elliptic-curve Diffie-Hellman are deprecated after 2030 (the policy warns) and disallowed after 2035 (the policy fails). The `cnsa-2.0` profile follows CNSA 2.0: it requires ML-KEM-1024 and ML-DSA-87, and its dates come first, from 2027-01-01 for new systems and 2030-12-31 for retiring quantum-vulnerable ones.
- **Signatures.** This also amends [ADR 0053](0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md), whose checkpoints use Ed25519, and the release signing of ADR 0012. Oska signs its own artifacts (releases, checkpoints, attestations) with pure ML-DSA: ML-DSA-65, and ML-DSA-87 under `cnsa-2.0`. It also verifies composite signatures (RFC 10073), so it interoperates without making them the default. NSA does not require hybrids, and NIST expects them to be temporary.
- **FIPS mode.** FIPS mode (#569) admits X25519MLKEM768 and ML-KEM-768 and ML-KEM-1024, and rejects X25519 alone, because NIST IR 8547 intends to accept a hybrid when one component is approved. Oska is still not FIPS 140-3 validated.
- **Not yet.** HQC and FN-DSA wait for their final standards.

## Why

Key exchange is urgent because recorded traffic cannot be protected afterwards. Making the hybrid the default is the only way every program benefits without asking, and the hybrid is what makes a hand-written primitive an acceptable default.

## Considered options

- **Experimental and opt-in until the vectors and interoperability pass.** Rejected by the maintainer: most programs would stay exposed for a long time.
- **Default only after an external review.** Rejected: it reverses ADR 0012's choice of no external audit and delays protection the longest.
- **A hybrid signature for Oska's own artifacts, or Ed25519 for now.** Rejected: the hybrid doubles the code and the migration, and Ed25519 leaves long-lived signatures forgeable once a quantum computer exists.
- **CNSA 2.0 dates as the only default.** Rejected: the larger parameter sets are slower and break interoperability with servers that offer only the smaller ones.

## Consequences

- The ML-KEM is hand-written and unaudited, so a subtle bug that no vector covers goes unnoticed, as in ADR 0012. The key sizes and the handshake grow, which some middleboxes mishandle.
- The manifest has an algorithm policy and a switch for the hybrid. The compiler checks the policy ([ADR 0062](0062-the-compiler-emits-a-crypto-report-and-a-crypto-baseline-is-committed.md)).
- Key memory is wiped by the key type ([ADR 0063](0063-a-cryptographic-key-is-a-unique-value-that-is-wiped-when-dropped.md)).

## Amendment: how releases are signed with ML-DSA (ticket #1372)

Decided by Adam on three cards, 2026-12-29. It needs his yes on the pull request, as an amendment to an accepted record does.

- **A second signature file, the first kept.** A release carries `SHA256SUMS.sig` (an Ed25519 SSH signature, as before) and `SHA256SUMS.mldsa.sig`, a pure ML-DSA-65 signature (FIPS 204) of the same `SHA256SUMS`. The ML-DSA file is four text lines: a format name, the namespace `oska-release`, the SHA-256 of the public key, and the signature as hex. The namespace is the ML-DSA context, which keeps a release signature from passing for any other use of the key. The ML-DSA key is its own key, not derived from the Ed25519 one, so breaking one does not break the other. The shell installers and `verify.sh` run before Oska exists or use `ssh-keygen`, which cannot read ML-DSA, so they keep checking the Ed25519 signature only; the Oska verifier, `oskac self check` and `oskac self update` check both. A first install is therefore protected by Ed25519 alone until a post-quantum bootstrap exists, and the docs say so.
- **The key is a seed in the `release` environment.** The 32-byte seed is the secret `RELEASE_MLDSA_SEED` next to `RELEASE_SIGNING_KEY`, with the same approval gate, and the `sign` job signs with `scripts/release/mldsa-sign.osk`, built by the release's own attested `oskac` before the step that holds a secret. The public key line is committed as `site/oska-release-mldsa.pub` and pinned in `verify.osk` and the update checker. A hardware token or a signing service was refused for now: none signs ML-DSA at a usable price. The workflow change is a human merge.
- **A window of two dual-signed releases, then both are required.** Releases before v0.8.0 have only Ed25519. v0.8.0 and v0.8.1 carry both and may lack the ML-DSA file. From v0.8.2 on, the Oska verifier and the update checker refuse a release without a valid ML-DSA signature. A release that has the file always verifies it. The numbers are `mldsa_required_*` in the two programs.
- **Not in this amendment.** The signed release index (`oska-index`) and its monthly re-sign stay Ed25519, and so do the installers' own checks. SLH-DSA, composite signing and a hardware-held key are later decisions.
