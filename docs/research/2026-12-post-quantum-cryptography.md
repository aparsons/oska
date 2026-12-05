# How can the Oska programming language and compiler best support and implement post-quantum cryptography (PQC), and make its use easy to verify and audit?

Date of access: 2026-12-03

Scope: 20 sources read (listed at the end). Every external claim has a link to the page that owns it. Lines marked "Inference:" are my own conclusions. Oska context comes from `docs/adr/0012`, `0017` and `0029` and from `GLOSSARY.md` (secret integers, audit sites, constant-time, classification). Questions the sources did not settle are marked **Open**.

## 1. Standards state

- **FIPS 203 (ML-KEM)**: final, 2024-08-13; parameter sets ML-KEM-512, -768, -1024. NIST noted on 2025-11-17 an issue to be corrected in a future revision ([NIST FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)).
- **FIPS 204 (ML-DSA)**: final, 2024-08-13; minor errata planned ([NIST FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)). RFC 9881 names the levels ML-DSA-44, -65, -87 ([RFC 9881](https://datatracker.ietf.org/doc/rfc9881/)).
- **FIPS 205 (SLH-DSA)**: final, 2024-08-13; stateless hash-based, based on SPHINCS+ ([NIST FIPS 205](https://csrc.nist.gov/pubs/fips/205/final)).
- **HQC**: selected 2025-03-11 as a second KEM; NIST will draft a standard, and the final comes about two years after the draft ([NIST HQC announcement](https://csrc.nist.gov/news/2025/hqc-announced-as-a-4th-round-selection)). A 2026 NIST slide deck still lists the HQC draft as "underway" and says no KEM on-ramp is planned ([NIST PQC project slides, 2026](https://csrc.nist.gov/csrc/media/presentations/2026/mpts2026-3b1/images-media/mpts2026-3b1-slides-nist-pqc-moody.pdf)).
- **FN-DSA / FIPS 206 (Falcon)**: the same 2026 slides list it as "Draft FIPS 206", "under development", "(hopefully soon)", with no date ([same slides](https://csrc.nist.gov/csrc/media/presentations/2026/mpts2026-3b1/images-media/mpts2026-3b1-slides-nist-pqc-moody.pdf)). My fetch of the FIPS 206 page itself failed. **Open**: whether a draft is public today.
- **NIST IR 8547**: final on 2026-10-27 (the 2024 draft is obsoleted) ([NIST IR 8547 final](https://csrc.nist.gov/pubs/ir/8547/final)). It deprecates quantum-vulnerable RSA, ECDSA, EdDSA, finite-field and elliptic-curve DH after 2030 and disallows them after 2035. Prioritized federal systems must adopt PQC key establishment by 2030-12-31 and signatures by 2031-12-31. NIST intends to accommodate hybrid key establishment and dual signatures if at least one component is NIST-approved, and expects hybrids to be temporary ([NIST IR 8547 PDF](https://nvlpubs.nist.gov/nistpubs/ir/2026/NIST.IR.8547.pdf)).
- **CNSA 2.0**: ML-KEM-1024 for key establishment, ML-DSA-87 for signatures, LMS/XMSS for firmware and software signing (NSA prefers LMS with SHA-256/192), AES-256, SHA-384/512. NSA does not require hybrids. Dates in the FAQ version I read: new national security system acquisitions compliant from 2027-01-01, non-compliant equipment phased out by 2030-12-31, algorithms mandated by 2031-12-31, 2035 target for all systems ([NSA CNSA 2.0 FAQ](https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF)). **Open**: the per-category table (browsers, networking, OS) did not load; the algorithms PDF failed to fetch, and other NSA documents dated 2025-2026 appeared in search but were not read.

Inference: Oska's first-class algorithm set should be ML-KEM-768/1024, ML-DSA-65/87, SLH-DSA and LMS/XMSS verification, with HQC and FN-DSA as placeholders until final. The 2030/2035 dates give a concrete default policy clock.

## 2. Protocols

- **TLS hybrid key exchange**: RFC 10024 (Proposed Standard, August 2026) defines X25519MLKEM768 (0x11EC, the only one marked Recommended), SecP256r1MLKEM768 (0x11EB) and SecP384r1MLKEM1024 (0x11ED), and obsoletes the Kyber draft codepoints. Servers must validate the encapsulation key; clients check ciphertext length; X25519 must pass the all-zero check. It leaves hybrid security analysis to RFC 9954. Client key share is 1216 bytes and server share 1120 bytes for X25519MLKEM768 ([RFC 10024 page](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)).
- **Pure ML-KEM in TLS** (MLKEM512/768/1024, 0x0200-0x0202): draft-ietf-tls-mlkem is in the RFC Editor queue, Informational, all groups "Recommended: N" ([datatracker](https://datatracker.ietf.org/doc/draft-ietf-tls-mlkem/)).
- **X.509**: RFC 9881 covers ML-DSA in certificates and CRLs ([RFC 9881](https://datatracker.ietf.org/doc/rfc9881/)). **Open**: ML-KEM and SLH-DSA in X.509, and ML-DSA/ML-KEM in CMS, COSE and JOSE, were not verified from primary pages in this pass.
- **Composite signatures**: RFC 10073 (November 2026) combines ML-DSA with RSA-PSS, RSA-PKCS1, ECDSA, Ed25519 or Ed448 as one key and one signature. It gives EUF-CMA, not SUF-CMA, and is not recommended where that is unacceptable ([RFC 10073 page](https://datatracker.ietf.org/doc/draft-ietf-lamps-pq-composite-sigs/)).
- **HPKE**: draft-ietf-hpke-pq-05 (WG document, July 2026) defines ML-KEM and hybrid KEMs (MLKEM768-X25519 and others); no AuthEncap/AuthDecap ([datatracker](https://datatracker.ietf.org/doc/draft-ietf-hpke-pq/)).
- **SSH**: OpenSSH 10.0 (2025-04-09) made mlkem768x25519-sha256 the default key agreement. OpenSSH 10.1 (2025-10-06) warns on a non-PQ key agreement, option `WarnWeakCrypto`, on by default ([OpenSSH release notes](https://www.openssh.org/releasenotes.html)).
- **Library defaults**: rustls enables `prefer-post-quantum` by default, putting X25519MLKEM768 first with the aws-lc-rs provider; its `fips` feature selects FIPS 140-3 cryptography. The page does not say how to read the negotiated group ([rustls docs](https://docs.rs/rustls/latest/rustls/)).
- **Code signing, git, sigstore**: **Open**. I did not read a primary source. Only the CNSA LMS/XMSS firmware-signing guidance above applies.

Inference: ADR 0012 gives Oska's TLS client X25519 with a P-256 fallback and no PQ group. The smallest high-value step is to offer X25519MLKEM768 first, as rustls and OpenSSH already do. This depends on a constant-time ML-KEM in `std`, and on a larger ClientHello (about 1.2 KB of key share).

## 3. Implementation risks

- **Reference implementations are not all production-grade.** liboqs says it is for research and prototyping and does not recommend relying on it in production; it lists mlkem-native as its primary ML-KEM and points to ALGORITHMS.md for constant-time status ([liboqs README](https://github.com/open-quantum-safe/liboqs/blob/main/README.md)).
- **Side channels.** RFC 10024 urges side-channel-resistant implementations, especially against remote attackers, and notes that encapsulation randomness is visible to the peer, so a weak RNG matters ([RFC 10024 page](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)).
- **Validation.** CAVP/ACVP tests an implementation black-box against generated cases; algorithm validation is a prerequisite for CMVP module validation under FIPS 140 ([NIST CAVP](https://csrc.nist.gov/projects/cryptographic-algorithm-validation-program)). That page does not list ML-KEM, ML-DSA or SLH-DSA, and does not say when PQC testing began. **Open**: ACVP coverage and CMVP certificates for PQC. CNSA says commercial LMS/XMSS verifiers need CAVP validation ([CNSA FAQ](https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF)).
- **Sizes.** The only sizes I verified are the TLS key shares above (about 1.1-1.7 KB). Key and signature sizes for ML-DSA and SLH-DSA were not read from FIPS text. **Open**.
- **Oska's own position** (from ADR 0012 and the glossary): `Secret<U8/U32/U64>` already makes the checker reject branches, indexes, division and shifts on secrets, and `expose()` is an audit site. The ADR says the crypto is unaudited and that assurance rests on test vectors and interoperability, and that timing safety holds for native code only.

Inference: ML-KEM and ML-DSA fit secret integers: NTT, polynomial arithmetic and compression use fixed-width arithmetic. Two known hard spots are rejection sampling in ML-DSA (public after the decision, so it needs a scoped declassification) and the FO-transform re-encryption comparison and implicit rejection in ML-KEM (needs `ct_eq` and `ct_select`; the ADR already provides them). Zeroization is a gap: Oska values are reference-counted with copy-on-write (ADR 0001), so a secret buffer may be copied. Oska needs a non-copyable, zero-on-drop key type. **Open** (not in the sources): exact wipe guarantees on each backend.

## 4. Agility, inventory, CBOM, audit

- **CBOM**: CycloneDX's `cryptographic-asset` component type covers algorithms, protocols, certificates, keys, tokens and secrets ([CycloneDX 1.6 JSON reference](https://cyclonedx.org/docs/1.6/json/)). `cryptoProperties.assetType` is algorithm, certificate, protocol or related-crypto-material. Algorithm properties include `primitive`, `parameterSetIdentifier`, `nistQuantumSecurityLevel` (0 to 6), `classicalSecurityLevel`, `cryptoFunctions` and `certificationLevel` (for example FIPS 140 level). Protocol properties carry type (tls, ssh, ipsec, ike...), version and cipher suites ([same reference](https://cyclonedx.org/docs/1.6/json/)). The CBOM page ties this to quantum-readiness assessment ([CycloneDX CBOM](https://cyclonedx.org/capabilities/cbom/)).
- **Downgrade visibility**: OpenSSH 10.1 shows a precedent: warn the user when a connection negotiates without PQ protection ([OpenSSH release notes](https://www.openssh.org/releasenotes.html)). TLS downgrade protection in RFC 10024 relies on the transcript ([RFC 10024 page](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)).
- **Attestation**: ADR 0017 requires that Oska's reports are labelled self-assessments, never "audit" or "attestation", with findings by risk rating. A CBOM or PQC report must follow that wording ([ADR 0017](../adr/0017-compliance-reports-are-self-assessments.md)).

Inference: Oska already has the pieces an audit needs: capabilities name every network sink (ADR 0025), audit sites are listed by tooling, and the authority report exists. Because the compiler sees every algorithm call and every `expose()`, it can emit a CBOM from static facts rather than scanning binaries. It cannot see runtime negotiation, so runtime evidence (negotiated group, certificate signature algorithm) must be recorded separately and joined to the static CBOM.

## 5. AI-first angle

No source in this pass studied agent use of crypto APIs. The points below are inferences from Oska's existing design.

Inference:
- A machine-readable policy file (algorithm allow/deny lists, minimum NIST level, deprecation date, hybrid required or not) read by the compiler, with the same schema usable by the runtime, so an agent edits data and not code.
- Structured diagnostics with stable codes for weak algorithm, quantum-vulnerable algorithm past its date, and policy widening, as the checker already does for secrets (E0351, E0354).
- Deterministic defaults: one recommended suite per use (KEM, signature, hash), chosen by name such as `std.pq.kem.default()`, so an agent never picks parameters. No raw "algorithm: String" parameters.
- Agent-safe APIs: keys are secret, non-copyable types; algorithm identity is a type, not a string; capability ceilings (ADR 0029) stop key material reaching logs or `std.llm`; weakening policy needs a reviewer-approved widening, as with classification ceilings.

## Inference: recommended Oska features, ranked

1. **Constant-time ML-KEM-768/1024 in `std`, on `Secret` integers, with KAT and ACVP-style vectors** (smallest base for everything else; extends ADR 0012 assurance).
2. **X25519MLKEM768 first in the TLS client's key exchange**, with a policy option to require PQ and a clear failure when the server cannot (OpenSSH 10.1 is the user-experience model).
3. **Algorithm policy file plus compiler check**: a build fails if code uses a quantum-vulnerable algorithm for new key establishment or signing beyond the policy date; stable error codes and JSON output.
4. **CBOM emitter** (CycloneDX 1.6 `cryptographic-asset`) from the compiler's static call graph, listing algorithm, parameter set, NIST quantum level and call site; alongside the authority report, labelled a self-assessment.
5. **Non-copyable zero-on-drop key type** and a `ct_eq` tag/MAC comparison API; no way to print or serialise a key without an audit site.
6. **ML-DSA-65/87 verify, then sign, with X.509 per RFC 9881**; **LMS/XMSS verify** for release and firmware signatures; SLH-DSA later.
7. **Composite (RFC 10073) and hybrid signatures** where interoperability demands; default pure ML-DSA for new Oska-only systems, subject to the maintainer's view (NSA does not require hybrids; NIST expects them to be temporary).
8. **Runtime evidence**: a connection object that reports negotiated group and signature algorithm as a typed value, joined to the CBOM for downgrade detection.
9. **HPKE with ML-KEM** once the draft is stable; **HQC and FN-DSA** after final standards.

Open questions:
- Should the policy clock default to NIST IR 8547 (2030/2035) or CNSA 2.0 dates? They differ.
- Does ACVP or CMVP now cover ML-KEM/ML-DSA, and does Oska want a FIPS 140-3 path at all, given ADR 0012 rejects reliance on external libraries and the crypto is unaudited?
- How are secrets zeroized under copy-on-write values (ADR 0001) on each backend (ADR 0014)?
- Signature sizes, CMS/COSE/JOSE profiles and git/sigstore PQ signing were not verified here.
- Should an unaudited hand-written ML-KEM be shipped as a default, or marked experimental until an external review? ADR 0012 declined an external audit.

## Decisions taken

Adam settled the open questions above on 2026-12-04, and ADRs 0061 to 0063 record them: the hybrid is on by default in TLS, the policy follows NIST IR 8547 with a `cnsa-2.0` profile, Oska signs with pure ML-DSA, the audit is a CBOM crypto report with a baseline, keys are a unique zero-on-drop type, and FIPS mode admits the hybrid.

## Sources

1. https://csrc.nist.gov/pubs/fips/203/final
2. https://csrc.nist.gov/pubs/fips/204/final
3. https://csrc.nist.gov/pubs/fips/205/final
4. https://csrc.nist.gov/news/2025/hqc-announced-as-a-4th-round-selection
5. https://csrc.nist.gov/pubs/ir/8547/final
6. https://nvlpubs.nist.gov/nistpubs/ir/2026/NIST.IR.8547.pdf
7. https://csrc.nist.gov/csrc/media/presentations/2026/mpts2026-3b1/images-media/mpts2026-3b1-slides-nist-pqc-moody.pdf
8. https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF
9. https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/ (RFC 10024)
10. https://datatracker.ietf.org/doc/draft-ietf-tls-mlkem/
11. https://datatracker.ietf.org/doc/rfc9881/
12. https://datatracker.ietf.org/doc/draft-ietf-lamps-pq-composite-sigs/ (RFC 10073)
13. https://datatracker.ietf.org/doc/draft-ietf-hpke-pq/
14. https://cyclonedx.org/capabilities/cbom/
15. https://cyclonedx.org/docs/1.6/json/
16. https://www.openssh.org/releasenotes.html
17. https://csrc.nist.gov/projects/cryptographic-algorithm-validation-program
18. https://docs.rs/rustls/latest/rustls/
19. https://github.com/open-quantum-safe/liboqs/blob/main/README.md
20. Repo context (not external): `GLOSSARY.md`, `docs/adr/0012`, `0017`, `0029`; page fetched but not usable: https://csrc.nist.gov/pubs/ir/8547/ipd (draft, obsoleted)
