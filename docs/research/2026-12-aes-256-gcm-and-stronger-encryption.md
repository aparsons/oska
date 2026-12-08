# How can Oska offer AES-256-GCM and other stronger encryption solutions?

Date of access: 2026-12-06

Scope: symmetric AEAD, at-rest and streaming encryption, and implementation. For ML-KEM, ML-DSA and the NIST IR 8547 timeline, see [2026-12-post-quantum-cryptography.md](2026-12-post-quantum-cryptography.md) and ADRs 0061 to 0065. Not repeated here.

Reading limits: 19 web sources were read. Where a fetch returned the wrong part of a page, or none of it, the claim is marked **Unverified** and listed under Open questions. "Inference:" marks my own conclusions. No page contained instructions aimed at an agent.

## Short answer

Inference: Oska is close. `std.aes128gcm` already has the hard parts (bitsliced S-box, constant-time GHASH, secret types). AES-256-GCM is a key-schedule change plus 4 extra rounds, so it is small work. The larger work is around it: SHA-384 and HKDF-SHA-384 for the TLS suite, a nonce-misuse-resistant or extended-nonce default for application code, a streaming (segmented) API, key wrapping, and a passphrase KDF. Hardware AES (AES-NI, ARMv8 Crypto) is a native-backend project that must keep the checker's no-secret-branch, no-secret-address guarantee.

## 0. What Oska has today

- `std.aes128gcm` (bitsliced, 12-byte nonce, one-shot `seal`/`open` over `Secret<Bytes>`, no audit site) and `std.chacha20poly1305` (32-byte key): headers in `crates/oska-check/src/std/aes128gcm.osk` and `chacha20poly1305.osk`.
- All-Oska crypto with secret integers and no external audit: [ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md). Its TLS scope lists AES-128-GCM and ChaCha20-Poly1305 with SHA-256, and SHA-384 for P-384 certificates.
- Module list and vectors: [hashing-and-signatures guide](../guide/hashing-and-signatures.md).

## 1. What AES-256-GCM needs beyond std.aes128gcm

**Key schedule and rounds.** AES-256 has Nk = 8 words and Nr = 14 rounds, against Nk = 4 and Nr = 10 for AES-128 (FIPS 197 Table 3, section 5) ([FIPS 197 upd1](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.197-upd1.pdf)). The expansion has one extra step: when Nk > 6 and i mod Nk = 4, w[i] = w[i-Nk] XOR SubWord(w[i-1]) (Algorithm 2, section 5.2, same source). A 256-bit expansion worked example is in Appendix A.3 (same source).
Inference: the bitsliced S-box, ShiftRows, MixColumns and GHASH are unchanged. The key schedule uses the S-box on secret words, so it must use the existing bitsliced path and never a table.

**GCM rules (SP 800-38D)** ([SP 800-38D](https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-38d.pdf)):
- GCM is the same for every AES key size; only the block cipher changes.
- IVs may be 1 to 2^64-1 bits, but the document recommends supporting only 96-bit IVs (sections 5.2.1.1, 8.2).
- Use one IV construction per key, deterministic or random, not both. A deterministic IV is a fixed field plus an invocation counter (suggested 32 + 64 bits at 96 bits). A random-bit-generator IV needs at least 96 random bits (section 8.2).
- Plaintext is at most 2^39-256 bits and AAD at most 2^64-1 bits (section 5.2.1.1).
- Tag lengths are 128, 120, 112, 104 or 96 bits; 64 and 32 only for special cases with Appendix C limits (section 5.2.1.2).
- The total number of authenticated-encryption invocations per key must not exceed 2^32 for the random construction and for non-96-bit deterministic IVs (section 8.3). This cap does not apply when only 96-bit deterministic IVs are used (section 8.3). The question's "2^64 limit" is the invocation-field space of a deterministic IV (an s-bit field allows 2^s invocations), not a separate rule.

Inference: Oska's current one-shot API takes the nonce from the caller. That is right for a deterministic counter (up to 2^64 per fixed field) but gives no help with the 2^32 random-nonce cap. Document both limits in the module header; the API cannot enforce them in a pure function.

**TLS 1.3 suite `TLS_AES_256_GCM_SHA384`.** Inference from RFC 8446 as I know it: section 9.1 makes `TLS_AES_128_GCM_SHA256` mandatory and `TLS_AES_256_GCM_SHA384` and `TLS_CHACHA20_POLY1305_SHA256` recommended. Section 5.5 sets the AES-GCM limit at 2^24.5 full-size records per key before a KeyUpdate. **Unverified**: the fetch of [RFC 8446](https://datatracker.ietf.org/doc/html/rfc8446) did not return sections 5.5, 9.1 or Appendix B.4. Re-read them before quoting.
The suite's hash is SHA-384, so the key schedule uses HKDF-SHA-384 (HPKE also registers HKDF-SHA384 as KDF 0x0002, Nh = 48 ([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180.html))). Inference: ADR 0012 already needs SHA-384 for P-384 certificates, so `std.sha2` has it; what is new is the transcript hash, HKDF and HMAC at the 48-byte size inside the TLS client. A 256-bit key and a 48-byte secret are the only length changes.

## 2. CNSA 2.0 and NIST guidance: why AES-256

- CNSA 2.0 requires AES with 256-bit keys "for all classification levels", and SHA-384 or SHA-512 (SHA-3 is not approved as a general hash) ([NSA CNSA 2.0 FAQ](https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF)).
- Same source, quantum rationale: a cryptographically relevant quantum computer threatens public-key schemes; quantum methods are far less effective against symmetric ciphers, so AES stays secure with a large enough key. Timeline: new national-security-system acquisitions must be CNSA 2.0 compliant from 2027-01-01, with 2031-12-31 and 2035 end dates for specific transitions (same source).
- Inference (no source read): the usual argument for 256 bits is that Grover's search halves the effective key length, leaving AES-128 at about 64 bits of quantum-search work on paper, against about 128 for AES-256. Practical Grover attacks are much costlier than that, so the stronger argument is policy margin. Multi-user security is a second reason: with many keys under attack, the cost of breaking one falls with the user count, and a 256-bit key keeps a large margin. I did not read a primary source for either point. Treat them as open (see Open questions).
- Inference: for Oska, the main reason to add AES-256 is compliance (CNSA 2.0, and the FIPS mode in #569) and TLS interoperability with servers or policies that require it, not a break in AES-128.

## 3. Other AEADs and modes: status as of 2026-12

| Scheme | Status | FIPS-approved |
|---|---|---|
| AES-256-GCM | NIST SP 800-38D ([source](https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-38d.pdf)) | Yes (SP 800-38D is the approved mode) |
| XChaCha20-Poly1305 | Not an RFC. draft-irtf-cfrg-xchacha-03, 2020-01-10, expired 2020-07-13, "no formal standing" ([datatracker](https://datatracker.ietf.org/doc/html/draft-irtf-cfrg-xchacha)). 192-bit nonce via HChaCha20 subkey; random nonces safe for about 2^80 messages at a 2^-32 collision chance (same source) | No (Inference: ChaCha20 is not an approved NIST algorithm; no source read) |
| AES-GCM-SIV | RFC 8452, Informational, IRTF/CFRG, 2019-04. 96-bit nonce, 16 or 32-byte key, per-nonce key derivation, repeat nonce leaks only equality of messages ([RFC 8452](https://www.rfc-editor.org/rfc/rfc8452.html)) | No (Inference: not an SP 800-38 mode) |
| AES-SIV | RFC 5297, Informational (2008). 32, 48 or 64-byte key (two AES keys), nonce optional, usable for deterministic AEAD and key wrapping ([RFC 5297](https://www.rfc-editor.org/rfc/rfc5297.html)) | No (Inference: not an SP 800-38 mode) |
| AES-CCM | NIST SP 800-38C, final (2007-07-20); NIST's 2025-04-10 note says it plans a revision ([SP 800-38C](https://csrc.nist.gov/pubs/sp/800/38/c/upd1/final)) | Yes (Inference: approved SP mode) |
| AEGIS | Published as RFC 10032, Informational, IRTF stream, 2026-09 (was draft-irtf-cfrg-aegis-aead-18). Variants AEGIS-128L, -256, -128X, -256X; built from the AES round function ([datatracker](https://datatracker.ietf.org/doc/draft-irtf-cfrg-aegis-aead/)) | No (Inference) |
| Ascon-AEAD128 | NIST SP 800-232, final, 2025-08-13, with Ascon-Hash256, XOF128, CXOF128 ([NIST](https://csrc.nist.gov/pubs/sp/800/232/final)) | The page did not say whether it is FIPS-validated. Open |

Notes:
- RFC 8446 lists AES-CCM suites (Appendix B.4), and CCM needs the message length before it starts, so it is not single-pass. **Unverified**: the RFC fetch did not return B.4, and the SP 800-38C page did not state the nonce, tag or length rules.
- The AEGIS page I read states that AEGIS is assumed key-committing when the adversary does not control the AD, at about 2^64 work with a 128-bit tag and 2^128 with a 256-bit tag; a full commitment needs the AD hashed or moved into an HKDF `info` (same source). It is faster than AES-GCM on CPUs with AES instructions (same source). The X variants target VAES CPUs (same source). Security against timing depends on how the AES round is implemented (same source).
- Deoxys and other CAESAR candidates: not researched; I found no standardization in the sources I read. Open.

**Key commitment (invisible salamanders).** AES-GCM is "not compactly committing": one ciphertext can open to different messages under different keys, which broke Facebook Messenger's attachment franking ([Dodis, Grubbs, Ristenpart, Woodage, ePrint 2019/016](https://eprint.iacr.org/2019/016)). Their fix is a hash-based construction needing one SHA-256 or SHA-3 computation, and they prove GCM-speed schemes cannot achieve it (same source). Bellare and Hoang give committing variants of GCM and AES-GCM-SIV that add no ciphertext bytes ([ePrint 2022/268](https://eprint.iacr.org/2022/268)). The page I read did not describe "CTX" or its hash requirement. Open.
Inference: key commitment matters when one ciphertext may be tried against several keys (password-guessing oracles, multi-recipient files, moderation or franking). For plain TLS it does not. A committing wrapper (add a hash of the key and nonce to the tag, or derive a key-check value with HKDF) should be an option in the at-rest API, not in the TLS record layer.

## 4. At-rest, streaming, key wrapping, passphrases

- **AES-XTS.** NIST SP 800-38E, final 2010-01-18, approves XTS-AES (IEEE 1619-2007) for confidentiality of data on storage devices. It gives no authentication of the data or its source ([SP 800-38E](https://csrc.nist.gov/pubs/sp/800/38/e/final)). A draft Revision 1 is open for comment until 2026-10-16 (same source). The page did not state key sizes or the data-unit limit. Inference: XTS fits whole-disk or block-device encryption only; Oska's store should use an AEAD, not XTS.
- **Key wrapping.** NIST SP 800-38F, final 2012-12 (Rev. 1 draft exists) ([SP 800-38F](https://csrc.nist.gov/pubs/sp/800/38/f/final)). The page I read did not describe KW and KWP. Inference from background knowledge: KW and KWP are the approved ways to wrap an AES key under another AES key. AES-SIV also works as a key wrap with associated data ([RFC 5297](https://www.rfc-editor.org/rfc/rfc5297.html)). A simpler Oska-native option is to wrap a data key with the AEAD under a key-encryption key.
- **HPKE as the key-schedule wrapper.** RFC 9180 (Informational, 2022-02) derives `key`, `base_nonce` and `exporter_secret`; the per-message nonce is `base_nonce` XOR the big-endian sequence number, and the implementation must raise an error at the limit rather than reuse a nonce. AEAD IDs: 0x0001 AES-128-GCM, 0x0002 AES-256-GCM, 0x0003 ChaCha20Poly1305, 0xFFFF export-only ([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180.html)). Inference: the sequence-number rule is a ready-made safe nonce counter for a streaming API. HPKE needs a KEM, so it is for public-key envelope encryption, and X25519 exists in Oska. It would pair with the hybrid KEMs in the PQ note.
- **STREAM and segmented AEAD (age, Tink).** Not read in this session; Open. Inference from background knowledge: the construction encrypts fixed-size segments with a nonce made of a segment counter and a last-segment flag, so truncation and reordering are detected. Use a key derived per file from a random salt, so a file's nonces never collide across files.
- **Envelope encryption.** Inference: a per-object random data key encrypts the data; a key-encryption key wraps the data key; rotating the master key rewraps only the small wrapped keys. No primary source read.
- **Passphrases.** Argon2id (RFC 9106, Informational, 2021-09) must be supported by any conforming implementation. Recommended: t = 1, p = 4, m = 2 GiB; or t = 3, p = 4, m = 64 MiB when memory is limited; 128-bit salt, 256-bit tag ([RFC 9106](https://www.rfc-editor.org/rfc/rfc9106.html)). PBKDF2 (SP 800-132) was not fetched; Open. Inference: FIPS mode (#569) would need PBKDF2-HMAC-SHA-256 or -384, since Argon2 is not an NIST-approved function as far as I know (no source read); non-FIPS mode would default to Argon2id. Oska has HMAC, so PBKDF2 is small; Argon2id needs BLAKE2b and a large memory arena.
- **std.store.** Inference: encryption at rest needs (1) a random 256-bit data key per store, wrapped by a key derived from a passphrase (Argon2id) or a supplied key; (2) a per-record AEAD with the record id and format version in the AAD; (3) a nonce-misuse-resistant or extended-nonce mode, because store writers may crash and replay or run on multiple processes; (4) a key-rotation path; (5) optionally key commitment. I did not read the store's code.

## 5. Implementation concerns

**Software, constant time.** Table-based AES leaks through cache timing, and Intel's AES-NI paper says bitslicing is a known software countermeasure that costs performance ([Intel AES-NI white paper](https://www.intel.com/content/dam/doc/white-paper/advanced-encryption-standard-new-instructions-set-paper.pdf)).
Inference: the bitsliced cost scales with rounds, so AES-256 is about 14/10 = 1.4 times slower per block in the round function. The key schedule adds a few more S-box calls and is done once per message. GHASH cost does not change. I did not measure throughput; the Oska team should benchmark on both backends before quoting a number.

**Hardware.**
- Intel AES-NI: the six instructions are AESENC, AESENCLAST, AESDEC, AESDECLAST, AESIMC and AESKEYGENASSIST, for AES-128/192/256. The paper states they run in data-independent time with no lookup tables, which mitigates the known cache attacks; detection is CPUID.01H:ECX bit 25, and the OS must support SSE state. Pipelined hardware wants 4 or 8 blocks in flight ([Intel AES-NI white paper](https://www.intel.com/content/dam/doc/white-paper/advanced-encryption-standard-new-instructions-set-paper.pdf)). The paper did not mention PCLMULQDQ; its CPUID bit (CPUID.01H:ECX bit 1) and use for GHASH are **Unverified** here. Check the Intel SDM.
- Arm: AESE, AESD, AESMC, AESIMC and PMULL (64-bit polynomial multiply) come from the Armv8 Cryptographic Extension. **Unverified**: the Arm manual pages could not be read. Cite the Arm Architecture Reference Manual (DDI 0487) and its `ID_AA64ISAR0_EL1` AES field before relying on it.
- Inference: a native backend with its own codegen (ADR 0011) can emit these as intrinsic operations on secret values: they are single instructions with no secret-dependent branch or address, so they fit the checker's rule. The checker's machine-code verifier (guide, "the native backend checks that the machine code of the secret operations has no branch or memory address that depends on a secret") must learn the new opcodes and treat them as constant time on the cited vendor claim. Keep the bitsliced code as the fallback, and for the interpreter.
- Runtime detection (Inference; **Unverified** here, no primary source read): x86 uses CPUID; Linux on Arm uses HWCAP bits from `getauxval` or `/proc/cpuinfo`; macOS on Apple silicon uses `sysctlbyname` (`hw.optional.arm.FEAT_AES`, `FEAT_PMULL`); Windows uses `IsProcessorFeaturePresent` for Arm crypto and CPUID for x86. Cite OS documentation before implementing. Because the answer picks a code path, not a value, it must depend on the CPU only, never on a secret.
- AEGIS and AES-GCM are fastest with these instructions; AEGIS's own spec notes that its timing safety depends on the AES round implementation ([datatracker](https://datatracker.ietf.org/doc/draft-irtf-cfrg-aegis-aead/)).

**Known-answer tests.**
- NIST CAVP/ACVP AES-GCM vectors: **Unverified**, page not read. Cite the NIST CAVP page before use.
- [Wycheproof](https://github.com/C2SP/wycheproof) (now under C2SP, Apache-2.0): its README lists AES-GCM, AEGIS, AES-SIV and XChaCha20-Poly1305 coverage. It did not mention AES-GCM-SIV, AES-CCM or AES-KW; check the `testvectors_v1/` directory.
- RFC test vectors: RFC 5297 Appendix A (two AES-SIV examples) ([RFC 5297](https://www.rfc-editor.org/rfc/rfc5297.html)); FIPS 197 Appendix A.3 for the 256-bit key expansion ([FIPS 197](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.197-upd1.pdf)); RFC 8452 has its own appendix vectors (not read).
- Inference: the repo already runs Wycheproof and OpenSSL-sealed messages for AES-128-GCM; the same harness extends to 32-byte keys.

## 6. API design options (all Inference)

1. **`std.aes256gcm` as a sibling of `std.aes128gcm`.** Smallest change, same `seal`/`open` signature, 32-byte key, matches ADR 0012's module-per-cipher style and the TLS suite table. Duplicates code unless the AES core is a shared internal module.
2. **`std.aead` with a key-length-typed key.** One `seal`/`open` over a `Key<N>` where N selects 16 or 32 bytes (and the algorithm via a type parameter). It needs the fixed-size array and const-generics work ([ADR 0064](../adr/0064-fixed-size-arrays-and-const-generics-are-built-before-the-post-quantum-algorithms.md); spec #1255, titles only read). ADR 0065 already chooses "the algorithm is swappable" for ML-KEM and ML-DSA, so the same pattern fits. Wrong key length becomes a compile error, not a runtime `None`. Do this after const generics land; until then, option 1.
3. **Nonce-misuse-resistant default.** Inference: offer a high-level `std.seal` (or `std.aead.seal_random`) that picks a random 192-bit nonce with XChaCha20-Poly1305, or uses AES-GCM-SIV (RFC 8452) or AES-SIV, and keep the low-level GCM and ChaCha modules for protocols that fix the format (TLS). XChaCha20 has no RFC, so a draft-based default means pinning a documented version. AES-GCM-SIV is an RFC but only Informational and needs POLYVAL (a variant of GHASH, so the GF(2^128) code is largely reusable). Neither is FIPS-approved, so FIPS mode (#569) should default to AES-256-GCM with a counter nonce from the library.
4. **Streaming API.** Inference: a stateful `Sealer` / `Opener` holding the derived key, a segment counter and a final-segment flag; the HPKE sequence-number rule is the model. It must be a unique value that errors on counter exhaustion. A one-shot API cannot encrypt a file larger than memory, and GCM's single-message limit is 2^39-256 bits, about 64 GiB (SP 800-38D).
5. **Zero-on-drop keys (ADR 0063).** ADR 0063 defines a unique cryptographic key type, wiped on drop, whose bytes need `expose()` (an audit site). Inference: the new AEAD functions should take that key type by reference or by value (not `Secret<Bytes>`), so the expanded round keys (240 bytes for AES-256) are wiped too. The expanded schedule should live in a type with the same wipe guarantee. A `Sealer` holds the key and is wiped on drop. This is a change from today's `Secret<Bytes>` key parameter and would be a breaking change to the 128-bit module, or an additive overload.

## 7. Recommended order of work

1. `std.aes256gcm` (or a key-size parameter inside a private AES core), with the 14-round schedule, vectors from FIPS 197 A.3, SP 800-38D test cases, Wycheproof, and OpenSSL-sealed messages. Document the 2^32 and nonce rules in the header.
2. HKDF-SHA-384 and HMAC-SHA-384 checks in `std.hkdf`, then `TLS_AES_256_GCM_SHA384` in the TLS client, with a live interoperability run and the RFC 8446 section 5.5 record-count limit and KeyUpdate. Verify the section text first.
3. Benchmark bitsliced AES-128 against AES-256, then decide how much native-AES work is worth it.
4. XChaCha20-Poly1305 (small: HChaCha20 plus the existing code) and a random-nonce default; decide on AES-GCM-SIV after step 1 is stable.
5. Streaming API (segmented AEAD), using the zero-on-drop key (ADR 0063).
6. Key wrapping (AES-KW/KWP or AEAD-wrap), envelope encryption and PBKDF2; then Argon2id.
7. `std.store` encryption at rest, built on 4 to 6, with a committing option.
8. Hardware AES in the native backend with checker support, after the verifier is extended to the new opcodes. Move the generic `std.aead` after ADR 0064 lands.
9. Optional: AEGIS-256 (RFC 10032) and Ascon-AEAD128 (SP 800-232) on demand.

## Open questions

- RFC 8446 sections 5.5, 9.1 and Appendix B.4 were not readable in the fetch; re-read the RFC text to confirm the mandatory/recommended status and the 2^24.5 limit.
- Arm Cryptographic Extension instruction semantics and detection, PCLMULQDQ detection and GHASH use, and the OS detection APIs per platform were not verified from primary sources.
- NIST CAVP/ACVP AES-GCM vector locations and SP 800-132 PBKDF2 parameters were not read.
- Primary source for Grover and multi-user bounds on AES-128 versus AES-256 (for example a NIST statement) was not read.
- Is Ascon-AEAD128 accepted in FIPS 140 validations, and is any of XChaCha20, AES-GCM-SIV or AEGIS ever planned for NIST approval? The fetched pages did not say.
- Does the FIPS mode (#569) policy exclude non-approved AEADs, and which default does it want? Not read.
- Should the default high-level AEAD be XChaCha20-Poly1305 (draft, expired) or AES-GCM-SIV (Informational RFC)? Needs a maintainer decision and a stable spec pin.
- Is key commitment a requirement for std.store (for example for multi-key lookups)? CTX details were not confirmed.
- Does the checker's no-secret-address rule cover SIMD register spills and constant-time claims of AES instructions on every supported CPU? Depends on vendor documentation not yet read.
- STREAM/age/Tink construction details were not read from the primary spec.
- Deoxys and other non-standardized AEADs: not researched.

## Sources

1. FIPS 197 (updated): https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.197-upd1.pdf
2. NIST SP 800-38D: https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-38d.pdf
3. RFC 8446 (partly read): https://datatracker.ietf.org/doc/html/rfc8446
4. NSA CNSA 2.0 FAQ: https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF
5. RFC 8452 AES-GCM-SIV: https://www.rfc-editor.org/rfc/rfc8452.html
6. RFC 5297 AES-SIV: https://www.rfc-editor.org/rfc/rfc5297.html
7. draft-irtf-cfrg-xchacha-03: https://datatracker.ietf.org/doc/html/draft-irtf-cfrg-xchacha
8. AEGIS (RFC 10032, formerly draft-irtf-cfrg-aegis-aead): https://datatracker.ietf.org/doc/draft-irtf-cfrg-aegis-aead/
9. NIST SP 800-232 (Ascon): https://csrc.nist.gov/pubs/sp/800/232/final
10. Dodis et al., invisible salamanders, ePrint 2019/016: https://eprint.iacr.org/2019/016
11. Bellare and Hoang, committing AE, ePrint 2022/268: https://eprint.iacr.org/2022/268
12. Wycheproof (C2SP): https://github.com/C2SP/wycheproof
13. RFC 9180 HPKE: https://www.rfc-editor.org/rfc/rfc9180.html
14. RFC 9106 Argon2: https://www.rfc-editor.org/rfc/rfc9106.html
15. NIST SP 800-38E (XTS): https://csrc.nist.gov/pubs/sp/800/38/e/final
16. NIST SP 800-38F (key wrap): https://csrc.nist.gov/pubs/sp/800/38/f/final
17. NIST SP 800-38C (CCM): https://csrc.nist.gov/pubs/sp/800/38/c/upd1/final
18. Intel AES-NI white paper: https://www.intel.com/content/dam/doc/white-paper/advanced-encryption-standard-new-instructions-set-paper.pdf
19. Arm Architecture Reference Manual page (returned no content): https://support.arm.com/documentation/ddi0487/latest

Repo sources: docs/adr/0012, 0063, 0064, 0065 (titles), crates/oska-check/src/std/aes128gcm.osk and chacha20poly1305.osk (headers), docs/guide/hashing-and-signatures.md, docs/research/2026-12-post-quantum-cryptography.md (linked, not repeated).
