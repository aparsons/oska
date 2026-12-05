# How can Oska's compiler and runtime support the larger post-quantum parameter sets (ML-KEM-768/1024, ML-DSA-65/87) and make KEM and signature algorithms swappable, given HQC as NIST's backup KEM?

Date of access: 2026-12-05

Method note: 19 sources read (17 in the first pass, 2 in the 2026-12-05 update). Page text was read through a fetch tool that summarises pages, so some numbers are second-hand. Where a primary document could not be fetched or a table was cut off, this file says so. Nothing from the web pages was treated as instructions.

## 1. Parameter sets, sizes and categories

### ML-KEM (FIPS 203, final, published 2024-08-13)

- FIPS 203 defines three parameter sets: ML-KEM-512, ML-KEM-768, ML-KEM-1024. [FIPS 203 page](https://csrc.nist.gov/pubs/fips/203/final)
- Security categories are 1, 3 and 5 respectively. Required RBG strength is 128, 192 and 256 bits. Decapsulation failure rates are 2^-138.8, 2^-164.8 and 2^-174.8. [FIPS 203 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.203.pdf)
- Size formulas in FIPS 203, with module dimension k = 2, 3, 4: encapsulation key 384k+32 bytes, decapsulation key 768k+96 bytes, shared secret 32 bytes, ciphertext 32(du*k+dv) bytes. [FIPS 203 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.203.pdf)
- The formulas give encapsulation keys of 800 / 1184 / 1568 bytes and decapsulation keys of 1632 / 2400 / 3168 bytes. [FIPS 203 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.203.pdf)
- Ciphertexts: 1088 bytes for ML-KEM-768 and 1568 bytes for ML-KEM-1024, confirmed by the TLS hybrid draft's share sizes. [RFC 10024](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)
- Ciphertext for ML-KEM-512 (768 bytes) is not stated in anything I read. It is my calculation from du=10, dv=4, k=2, and those du/dv values come from memory, not from a fetched table. Verify against FIPS 203 Table 3 before hard-coding anything.
- The FIPS 203 page notes an errata item planned for a future update (note dated 2025-11-17). [FIPS 203 page](https://csrc.nist.gov/pubs/fips/203/final)

### ML-DSA (FIPS 204)

| Set | Category | Private key | Public key | Signature | (k, l) |
|---|---|---|---|---|---|
| ML-DSA-44 | 2 | 2560 | 1312 | 2420 | (4,4) |
| ML-DSA-65 | 3 | 4032 | 1952 | 3309 | (6,5) |
| ML-DSA-87 | 5 | 4896 | 2592 | 4627 | (8,7) |

Source for the whole table: [FIPS 204 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf)

- Expected signing repetitions per signature are 4.25, 5.1 and 3.85. [FIPS 204 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf)
- Signing is hedged by default, with a fresh 32-byte random value. The deterministic variant (32 zero bytes) "should not be used" where side-channel attacks are a concern. Implementing only the hedged variant is enough for interoperability, because verification is the same. [FIPS 204 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf)
- FIPS 204 requires implementations to destroy sensitive intermediate data once it is no longer needed. It forbids floating-point arithmetic. It does not use the term "constant-time". [FIPS 204 PDF](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf)

## 2. Policy: NIST IR 8547 and CNSA 2.0

- NIST IR 8547 was an initial public draft in November 2024. Its tables say RSA, ECDSA and ECDH-class schemes at 112-bit strength are "Deprecated after 2030" and "Disallowed after 2035". At 128-bit strength or more they are "Disallowed after 2035". [IR 8547 ipd](https://nvlpubs.nist.gov/nistpubs/ir/2024/NIST.IR.8547.ipd.pdf)
- A final IR 8547 is listed as published in October 2026 (2026-10-27). The page supports Executive Order 14412 and OMB M-26-15. I did not read the final PDF, so I cannot confirm whether the 2030 and 2035 dates survived unchanged. This is an open item. [IR 8547 final page](https://csrc.nist.gov/pubs/ir/8547/final)
- CNSA 2.0 (NSA FAQ v2.1, December 2024) lists ML-KEM-1024 and ML-DSA-87 as the approved sets "for all classification levels". The FAQ does not name 512/768 or 44/65. Their exclusion follows from the table. [CNSA 2.0 FAQ](https://www.nsa.gov/Portals/75/documents/CNSA%20Suite%20documents%2009-2026/CSI_CNSA_2.0_FAQ_.pdf)
- CNSA 2.0 dates in that FAQ: new National Security System acquisitions must be CNSA 2.0 compliant from 2027-01-01. Equipment that cannot comply is phased out by 2030-12-31. All National Security Systems are to be quantum-resistant by 2035. [CNSA 2.0 FAQ](https://www.nsa.gov/Portals/75/documents/CNSA%20Suite%20documents%2009-2026/CSI_CNSA_2.0_FAQ_.pdf)
- NSA does not require hybrids "for security purposes". It acknowledges some protocols may need hybrid-like constructions to fit the larger keys. [CNSA 2.0 FAQ](https://www.nsa.gov/Portals/75/documents/CNSA%20Suite%20documents%2009-2026/CSI_CNSA_2.0_FAQ_.pdf)
- The fetch tool also relayed a "mandatory by 2031-12-31" line and no 2033 date. I could not confirm this and do not rely on it. The main CNSA 2.0 algorithms advisory PDF failed to fetch (client error), so the per-product-category timelines (web browsers, cloud, networking) are unverified here. NSA's search results show a newer December 2026 document, "Immediate Actions Push Toward PQC", which I did not read. [Search listing](https://media.defense.gov/2026/Dec/01/2004039413/-1/-1/0/CSA_Immediate_Actions_Push_Toward_PQC.PDF)

## 3. TLS 1.3 codepoints

### Key exchange groups

- RFC 10024 (Proposed Standard, August 2026; formerly draft-ietf-tls-ecdhe-mlkem) defines these hybrid groups: [RFC 10024](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)
  - X25519MLKEM768 = 4588 (0x11EC), Recommended Y.
  - SecP256r1MLKEM768 = 4587 (0x11EB), Recommended N.
  - SecP384r1MLKEM1024 = 4589 (0x11ED), Recommended N.
- Key share sizes from RFC 10024:
  - X25519MLKEM768: client 1216 bytes, server 1120 bytes. The ML-KEM part comes first in the concatenation.
  - SecP384r1MLKEM1024: 1665 bytes in each direction. The EC part comes first.
  - Shared-secret length is 64 bytes for X25519MLKEM768 and 80 bytes for SecP384r1MLKEM1024.
  - Source: [RFC 10024](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)
- Pure ML-KEM groups (draft-ietf-tls-mlkem-11, Informational, in the RFC Editor queue): MLKEM512 = 512 (0x0200), MLKEM768 = 513 (0x0201), MLKEM1024 = 514 (0x0202). All are Recommended N, which in the registry means "not evaluated by the IETF". The draft tells implementers to weigh standalone ML-KEM against hybrids for their own context. [draft-ietf-tls-mlkem](https://datatracker.ietf.org/doc/draft-ietf-tls-mlkem/)
- I could not read the IANA Supported Groups table directly. The page I fetched was cut off before those rows. The values above come from the IETF documents, not from the registry. [IANA TLS parameters](https://www.iana.org/assignments/tls-parameters/tls-parameters.xhtml)

### Signature schemes

- draft-ietf-tls-mldsa-06 (Informational, in the RFC Editor queue, on "Stream Hold"): mldsa44 = 0x0904, mldsa65 = 0x0905, mldsa87 = 0x0906. [draft-ietf-tls-mldsa](https://datatracker.ietf.org/doc/draft-ietf-tls-mldsa/)
- These values are negotiated through `signature_algorithms` and `signature_algorithms_cert`. The FIPS 204 `ctx` must be empty. Pre-hash HashML-DSA is not used. [draft-ietf-tls-mldsa](https://datatracker.ietf.org/doc/draft-ietf-tls-mldsa/)
- The IANA SignatureScheme registry was not read directly, so registry status is unconfirmed.

## 4. HQC and FN-DSA status

- NIST selected HQC on 2025-03-11 in the fourth round. NIST IR 8545 holds the reasoning. [NIST PQC announcement](https://csrc.nist.gov/news/2025/hqc-announced-as-a-4th-round-selection)
- NIST's reason: HQC is code-based, so it rests on different mathematics from lattice-based ML-KEM, and it is a fallback if ML-KEM is broken. HQC is "not intended to replace ML-KEM", which stays the general recommendation. NIST says HQC is larger and needs more compute. [NIST news](https://www.nist.gov/news-events/news/2025/03/nist-selects-hqc-fifth-algorithm-post-quantum-encryption)
- Planned timeline in that 2025 article: a draft in about a year, then a 90-day comment period, with a final standard in 2027. [NIST news](https://www.nist.gov/news-events/news/2025/03/nist-selects-hqc-fifth-algorithm-post-quantum-encryption)
- The draft is named FIPS 207 (HQC-KEM) in a NIST talk at the September 2025 PQC conference. [FIPS 207 talk](https://csrc.nist.gov/Presentations/2025/fips-207-hqc-kem)
- As of 2026-12-05 I found no evidence that a FIPS 207 draft has been published. The NIST PQC page (last reviewed 2026-12-04) does not mention FIPS 207. Whether a draft exists is open. [NIST PQC page](https://csrc.nist.gov/Projects/post-quantum-cryptography/post-quantum-cryptography-standardization)
- HQC team specification (2025-02-19), sizes in bytes. These may change in the FIPS: [HQC spec](https://pqc-hqc.org/doc/hqc-specification_2025-02-19.pdf)

| Set | Category | Public key | Secret key | Ciphertext | Shared secret |
|---|---|---|---|---|---|
| HQC-128 | 1 | 2249 | 56 | 4497 | 64 |
| HQC-192 | 3 | 4522 | 64 | 9042 | 64 |
| HQC-256 | 5 | 7245 | 72 | 14485 | 64 |

- HQC's CCA transform is HHK with implicit rejection. A 128-bit public salt is in the ciphertext. The reference implementation is not constant-time. The optimised AVX2 and a pure C implementation are described as constant-time, and past timing attacks led to fixes in sampling and reduction. [HQC spec](https://pqc-hqc.org/doc/hqc-specification_2025-02-19.pdf)
- FN-DSA (FALCON): "will be published in FIPS 206 (in development)". The NIST page gives no draft or publication date. [NIST PQC page](https://csrc.nist.gov/Projects/post-quantum-cryptography/post-quantum-cryptography-standardization)
- SLH-DSA (FIPS 205) was published 2024-08-13, per the same page, which calls it "derived from SPHINCS+". [NIST PQC page](https://csrc.nist.gov/Projects/post-quantum-cryptography/post-quantum-cryptography-standardization)

## 5. Testing sources

- NIST ACVP covers ML-KEM (keyGen, encapsulation, decapsulation) and ML-DSA (keyGen, sigGen, sigVer). [ACVP](https://pages.nist.gov/ACVP/)
- Wycheproof lists ML-KEM and ML-DSA among its covered algorithms. Vector file names and result categories were not visible to me. [Wycheproof](https://github.com/C2SP/wycheproof)

## 6. Design implications for Oska

The items below are my conclusions from the facts above, not claims from the sources.

### Algorithm agility

Inference: Treat the parameter set as a type, not a runtime integer. Each set gets a zero-sized marker type carrying its sizes as associated constants. Examples are `MlKem768` and `MlDsa87`, with `const EK_LEN`, `CT_LEN`, `SIG_LEN` and so on. Key, ciphertext and signature buffers become fixed-size arrays of those lengths. Nothing in std or TLS should hard-code 1184 or 2420. Only the marker type declares sizes. This also lets the TLS layer compute key-share lengths from the group type rather than constants.

Inference: Use one trait per algorithm family, not one per algorithm. A `Kem` trait (generate, encapsulate, decapsulate, with associated key, ciphertext and secret types) is implemented by ML-KEM-512/768/1024, by X25519 and P-384 wrapped as KEMs, and later by HQC. A `Signer`/`Verifier` trait does the same for ML-DSA and later FN-DSA. A hybrid is a generic combinator `Hybrid<A: Kem, B: Kem>` with the concatenation order and secret order as part of the type. RFC 10024 shows why: X25519MLKEM768 puts ML-KEM first, while SecP256r1MLKEM768 and SecP384r1MLKEM1024 put the EC part first, so order must be explicit per group. [RFC 10024](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)

Inference: Add a runtime layer only at the protocol edge. A registry maps a TLS codepoint (a `NamedGroup` or `SignatureScheme`) to a boxed or enum-dispatched implementation. Negotiation then works on codepoints and policy, and the static types stay inside each implementation. A closed enum is simpler and keeps stack sizes known. A trait object adds extensibility. Prefer the enum until a third-party algorithm is a real need.

Inference: Express policy as profiles that filter and order the registry. A "default" profile would prefer X25519MLKEM768. A "CNSA 2.0" profile would allow only ML-KEM-1024 and ML-DSA-87, which matches the CNSA 2.0 FAQ. A "classical-compat" profile (not the `compat` profile of ADR 0065, which allows the smallest parameter sets) covers legacy peers during the IR 8547 transition. Profiles should be data, so a policy change needs no code change and a profile can be tested for what it rejects.

Inference: HQC support should be a design check now, not an implementation task. HQC ciphertexts are 4.5 to 14.5 KB and public keys are 2.2 to 7.2 KB. A TLS key-share path that assumes under about 2 KB, or a single-record ClientHello, will break. The `Kem` trait must not assume ciphertext length is similar to the key length, and the handshake buffers must be sized from the type. No codepoint or FIPS exists yet for HQC, so do not implement it before the FIPS 207 draft is published.

### Constant-time and stack size

Inference: ML-DSA-87 has a 4896-byte private key and 4627-byte signature, and ML-DSA's expanded matrix is large (k*l = 56 polynomials of 256 32-bit coefficients is about 57 KB, my arithmetic). Stack usage is a real concern for the larger sets. Use caller-provided or heap-allocated scratch, with a size constant on the marker type, and test under a reduced stack limit. ML-KEM-1024's matrix is smaller but not trivial.

Inference: The rejection loop in ML-DSA signing runs a data-dependent number of times (expected 3.85 to 5.1 per FIPS 204). Constant-time here means no secret-dependent branches or memory access inside each attempt, not a fixed attempt count. The runtime should default to hedged signing, as FIPS 204 recommends. The compiler must not turn the std crypto's branch-free selects into branches, which argues for a constant-time-select primitive in the backend and a test that checks the generated code.

### Tests

Inference: Run NIST ACVP vectors for keyGen, encap, decap, sigGen and sigVer across every parameter set, because sizes differ and a bug often shows only in one set. Add Wycheproof for edge cases, such as malformed keys and signatures. Add cross-checks of the size constants against the FIPS tables, so a typo cannot pass.

## 7. Recommendation (Inference) and phased plan

Inference: Recommended API shape:

- Marker types for every parameter set, with sizes as associated constants.
- A `Kem` trait and a `Sig` trait, implemented by every concrete algorithm, plus a generic `Hybrid` combinator.
- A registry keyed by IANA codepoint, using an enum for dispatch, and policy profiles as data.
- No size literals outside the marker types.

Inference: Phased plan:

1. Phase 1 (now): Define the traits and marker types. Port the existing smallest sets onto them without changing behaviour. Add the size-constant checks against FIPS 203/204.
2. Phase 2: Add ML-KEM-768 and ML-KEM-1024, then X25519MLKEM768 (codepoint 0x11EC) as the default TLS group, then SecP384r1MLKEM1024 (0x11ED). Run ACVP and Wycheproof for each.
3. Phase 3: Add ML-DSA-65 and ML-DSA-87 (0x0905, 0x0906), hedged by default, empty context, no pre-hash. Add scratch-buffer and stack-limit tests. Add the CNSA 2.0 profile.
4. Phase 4: Add the policy-profile layer and a transition profile that follows the final IR 8547.
5. Phase 5 (on publication): Evaluate FN-DSA once FIPS 206 exists. Evaluate HQC once a FIPS 207 draft and a TLS codepoint exist.

## 8. Open questions

- The final NIST IR 8547 timeline was not read.
- The main CNSA 2.0 algorithms advisory and its per-product-category dates were not fetched.
- Whether a FIPS 207 draft has been published is unknown. FIPS 206 has no published date.
- The ML-KEM-512 ciphertext size and FIPS 203 Tables 2 and 3 were not read from the source.
- The IANA registries for groups and signature schemes were not read directly.

## Sources

1. https://csrc.nist.gov/pubs/fips/203/final
2. https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.203.pdf
3. https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf
4. https://nvlpubs.nist.gov/nistpubs/ir/2024/NIST.IR.8547.ipd.pdf
5. https://csrc.nist.gov/pubs/ir/8547/final
6. https://www.nsa.gov/Portals/75/documents/CNSA%20Suite%20documents%2009-2026/CSI_CNSA_2.0_FAQ_.pdf
7. https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/ (RFC 10024)
8. https://datatracker.ietf.org/doc/draft-ietf-tls-mlkem/
9. https://datatracker.ietf.org/doc/draft-ietf-tls-mldsa/
10. https://www.iana.org/assignments/tls-parameters/tls-parameters.xhtml
11. https://csrc.nist.gov/news/2025/hqc-announced-as-a-4th-round-selection
12. https://www.nist.gov/news-events/news/2025/03/nist-selects-hqc-fifth-algorithm-post-quantum-encryption
13. https://csrc.nist.gov/Presentations/2025/fips-207-hqc-kem
14. https://pqc-hqc.org/doc/hqc-specification_2025-02-19.pdf
15. https://csrc.nist.gov/Projects/post-quantum-cryptography/post-quantum-cryptography-standardization
16. https://pages.nist.gov/ACVP/
17. https://github.com/C2SP/wycheproof

## Update 2026-12-05: HQC status and fit with Oska

Date of access: 2026-12-05. Sources for this section were read through a fetch tool, and the last part of the IETF draft came back only as a summary.

### HQC status

- FIPS 207 is still not published, not even as an initial public draft. The editor's note in the IETF draft says so. [HQC-KEM for TLS 1.3, draft 03](https://www.ietf.org/archive/id/draft-preussmattsson-tls-hqckem-03.html)
- That draft (Informational, published 2026-10-20, expires 2027-04-23) requests nine TLS Supported Groups from IANA, all marked TBD. No numeric codepoint exists. The page does not say whether the TLS workgroup adopted it. [draft 03](https://www.ietf.org/archive/id/draft-preussmattsson-tls-hqckem-03.html)
- The groups are HQCKEM128, 192 and 256, the hybrids HQCKEM192X25519 and HQCKEM256X448, and the PQ/PQ groups HQCKEM192MLKEM768 and HQCKEM256MLKEM1024, with two PQ/PQ/T groups. The draft recommends PQ/PQ over PQ/T for strong protection against a quantum attacker. [draft 03](https://www.ietf.org/archive/id/draft-preussmattsson-tls-hqckem-03.html)
- Sizes in that draft (client share, server share): HQCKEM128 2241 and 4433, HQCKEM192 4514 and 8978, HQCKEM256 7237 and 14421 bytes. They differ from the 2025 specification sizes in section 4. The draft is based on the HQC specification of 2026-10-12 and says its sizes must be re-verified once FIPS 207 is published. [draft 03](https://www.ietf.org/archive/id/draft-preussmattsson-tls-hqckem-03.html)
- The draft's open items include the parameter set names and the decapsulation key format (a 32-byte seed). [draft 03](https://www.ietf.org/archive/id/draft-preussmattsson-tls-hqckem-03.html)
- NIST said in 2025 that it expects the name HQC-KEM. [NIST pqc-forum thread](https://groups.google.com/a/list.nist.gov/g/pqc-forum/c/NN03rbEZtMM)

Inference: because the sizes already changed between the 2025 and 2026 specifications, an HQC implementation written now would be redone. The right step is a design check with a fake KEM of HQC size.

### Fit with Oska (Inference)

- Oska has no fixed-size arrays (ADR 0031), so the marker-type design in section 6 needs them first. ADR 0064 records that decision.
- ADR 0065 records the parameter-set, compat-profile and swap decisions.
- HQC decisions (2026-12-05, ADR 0065): build only after a FIPS 207 draft and IANA codepoints exist; offer only the PQ/PQ groups with ML-KEM; only in an opt-in hedge profile; constant time from the first release.

### Sources added in this update

- https://www.ietf.org/archive/id/draft-preussmattsson-tls-hqckem-03.html
- https://groups.google.com/a/list.nist.gov/g/pqc-forum/c/NN03rbEZtMM
