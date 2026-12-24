# How could Oska build a client and server for an "AI-proof, secure by default" TLS profile (STP-00), and what should Oska decide first?

Date of access: 2026-12-19

**Method limit.** `WebFetch` could not reach rfc-editor.org, datatracker.ietf.org or www.ietf.org (the session network blocks them), so no RFC text was read in full. External facts below come from search-result snippets of the named primary pages. Where a snippet did not carry the fact, it is marked **Unverified** and only my memory backs it. Open questions are listed at the end.

## 1. Do the cited standards say what STP-00 claims?

| Draft ref | Claim | Finding |
|---|---|---|
| [2] RFC 9846 | TLS 1.3, §7.5 exporters | **Mostly confirmed.** RFC 9846 (July 2026, Standards Track) obsoletes RFC 8446 and others and updates RFC 5705 [S1]. It is a minor revision of TLS 1.3 [S1]. The exporter sits in §7.5 in RFC 8446 [S3, via an Mbed TLS commit message]; **Unverified** that §7.5 keeps that number and text in 9846. |
| [3] RFC 10024 | PQ/T hybrid key agreement for TLS 1.3, used for X25519MLKEM768 | **Not confirmed; likely wrong.** A search for "RFC 10024" found no such document [S2]. The generic design draft `draft-ietf-tls-hybrid-design` was approved as an Informational RFC in Sept 2025 [S4], but no RFC number was seen. X25519MLKEM768 is defined by a different draft, `draft-ietf-tls-ecdhe-mlkem` (-05, 26 May 2026), which defines X25519MLKEM768, SecP256r1MLKEM768 and SecP384r1MLKEM1024 [S5]. Codepoint 0x11EC (4588) is reported by a third-party crate, not by the draft or IANA in my results [S5]. Inference: the draft should cite the group-defining document, and check whether that document is an RFC by now. The IANA TLS Supported Groups registry was not read. |
| [4] RFC 7301 | ALPN | Correct from memory. **Unverified** here. A token needs IANA registration for non-experimental use. |
| [5] RFC 5280 | X.509 path validation, revocation | Correct from memory. **Unverified** here. |
| [6] RFC 9525 | Service Identity in TLS | Correct number and title from memory. **Unverified** here. |
| [7] RFC 8949 §4.2.1 | Core deterministic encoding | Confirmed as the base of the CBOR CDE drafts [S6]. §4.2.1 is "elective", and its map-key ordering never applies, because STP-00 forbids maps [S6]. |
| [9] FIPS 204 | ML-DSA | Sizes (public key 1952, signature 3309, ML-DSA-65) are from my memory of FIPS 204 Table 2. A search did not confirm them [S8]. Library docs confirm that hedged signing is the default and a deterministic variant exists [S8]. |
| [10] FIPS 180-4 | SHA-384, 48 octets | Correct. **Unverified** here. |
| (not cited) RFC 9881 | ML-DSA in X.509 | Oct 2025, Standards Track. It covers certificates and CRLs, and only the pure variant [S7]. |
| (not cited) ML-DSA in TLS | | `draft-ietf-tls-mldsa-05` (July 2026, Informational) gives mldsa65 = 0x0905 and requires an empty context [S9]. It is still a draft. The draft's own TLS certificate stays Ed25519, so it does not need it. |
| (not cited) RFC 9266 | Channel bindings | Standards Track, July 2022. `tls-exporter` uses RFC 5705 / TLS 1.3 EKM; the draft versions used label `EXPORTER-Channel-Binding`, empty context, 32 bytes. The binding must not be used with renegotiation, and not to protect secrets [S10]. |

**Draft arithmetic.** I rechecked each number by hand, and all are consistent:
- aud ≤ 259 = 253 + ":" + 5 digits.
- The CHALLENGE payload is 1 + 1 + C(72) + sig(1 + 66 + 3312) = 3453, matching §8.2 (kid is `b16`, header 1 byte).
- The largest payload, 10407, is under the 16384 limit.
- D is 48 octets from SHA-384.

**Other label rule (Unverified).** I recall that RFC 5705 reserves labels beginning "EXPORTER" for IANA registration and sets aside "EXPERIMENTAL" for private use. If so, `EXPORTER-STP-draft-00` takes a reserved prefix without a registration. Check RFC 5705 §6 and the IANA "TLS Exporter Labels" registry.

## 2. What can "AI-proof" mean?

Inference: nothing cryptographic can tell a model from a person or a script. The draft says this itself (§1.2: "No security decision depends on classifying a caller as human, trustworthy or AI-generated"). The claim worth keeping is narrower: **a fully manipulated agent can use only the authority actually delegated, per operation, with an independent approver.** Call it "agent-bounded", not "AI-proof".

Neighbouring designs, and what STP-00 duplicates:
- **DPoP, RFC 9449**: application-level proof that the client holds a key, sent with each HTTP request, to sender-constrain tokens [S11]. STP-00's holder proof duplicates this, bound to the TLS session instead of an HTTP request.
- **HTTP Message Signatures, RFC 9421**: signatures over message components [S11]. The dual-signed CBOR frames duplicate this.
- **Web Bot Auth** (`draft-ietf-webbotauth-httpsig-protocol`, -01 Oct 2026, Standards Track): bots sign requests with 9421 and publish keys in a JWKS directory [S12]. It identifies *who* the bot is; STP-00 has no public identity story (managed fleet only).
- **RFC 8705 (mTLS-bound tokens)** and **RFC 9334 (RATS)**: no snippet returned their text [S13]. From memory: 8705 binds tokens to a client certificate, and RATS defines attester / verifier / relying party. STP-00 uses a hardware-backed "broker" with no remote attestation of it. That is a gap RATS would fill.
- **MCP authorization** (spec 2026-07-28): OAuth 2.1 with RFC 8707 resource indicators, authorization optional [S14]. It gives token audience, not per-operation approval.
- **Macaroons / Biscuit**: no primary source consulted (open). Inference: STP-00's grant resembles a capability token with caveats in a fixed schema.

**What STP-00 truly adds (Inference):** (1) an approval signed over the digest D of exact grant + operation; (2) exactly-once semantics, with a durable ledger and an explicit "unknown outcome"; (3) post-quantum-plus-classical signatures at the application layer, independent of the certificate path; (4) one tiny fixed profile, easy to model. **It duplicates:** holder proof-of-possession, channel binding, and message signing. A cheaper design could use RFC 9421 or DPoP over plain TLS 1.3 with the same ledger and approval objects. The draft would need to argue for the custom framing.

## 3. Security-design gaps (all Inference unless sourced)

1. **Early data is moot, but the draft should say why.** It forbids PSK, resumption and early data (§2.1), so the regular exporter is the only one; fine. State that implementations MUST reject a `pre_shared_key`, `early_data` or a post-handshake `NewSessionTicket`.
2. **Signing before client authentication.** The server signs a CHALLENGE for any connecting peer. Each connection costs the server one ML-DSA-65 + Ed25519 signature, and a verifier four dual-signature verifications. The draft limits concurrency (§7.3) but gives no budget. Add a cheap pre-check, and a rule that the server signs only after a valid TLS handshake with the right ALPN.
3. **Dual-signature composition.** Both signatures cover the same M = E(["STP-00", role, x]), and both must verify (§3.3). This stops stripping one component, but there is no binding between the two keys beyond registry membership. Inference: that is acceptable if the registry is authoritative; the draft says it "requires independent cryptographic review". Pure ML-DSA with an empty context and a role string inside M gives domain separation; the leading CBOR array byte also cannot collide with a TLS CertificateVerify input, which starts with 64 spaces.
4. **Hedged signing.** FIPS 204 allows hedged and deterministic signing [S8]. Hedged is safer against fault attacks, but then fixtures cannot be reproduced bit for bit, and §8.2 only fixes D. Frame sizes are fixed under both. Tests should use the deterministic variant for fixtures, and the draft should say which an implementation uses.
5. **B omitted from frames.** B stays local and enters the signature input (§6.1), which is good. Cost: a B mismatch (a TLS-terminating proxy, wrong label) is indistinguishable from a bad signature. Diagnostics should say "channel mismatch" without printing B (§7.3 bans logging it).
6. **Revocation.** §2.1 requires "current revocation status", but names no mechanism. TLS 1.3 can carry an OCSP response in the certificate entry (RFC 8446 §4.4.2.1, **Unverified** here). Public OCSP is being withdrawn by some CAs (**Unverified**). Inference: for a managed fleet, short-lived certificates from a private CA, plus a pinned registry key, are simpler than OCSP. The draft must say which.
7. **Ed25519 TLS certificates.** Inference: public web CAs generally do not issue them (**Unverified**: check the CA/Browser Forum Baseline Requirements), so a private CA is required. The draft says "preconfigured trust", so it fits.
8. **Unknown outcome.** The draft handles it well: only codes 0 and 1, and a missing result means "unknown" (§6.2, §7.2). Gap: recovery by "independently authorized ledger lookup" is not defined, so there is no way to learn the outcome except retrying. The retry rule works only while the grant is valid (exp ≤ nbf+600 s), so outcomes after expiry are unreadable by design.
9. **Approval is session-independent.** A = [approver, D, until] has no B or C. This is deliberate (approval survives retries), but a stolen approval is usable by the holder for 60 s. Fine under the stated threat model.
10. **Role and cross-protocol confusion.** Roles are in M, and a registry maps each kid to one role. Inference: also bind the `kid` into M, and forbid one Ed25519 key in two roles or in the TLS certificate. The draft says "independently provisioned" but not "never the TLS key".
11. **TLS cipher profile.** TLS_AES_256_GCM_SHA384 alone is a deliberate restriction. RFC 8446's mandatory suite is AES-128-GCM (from memory, **Unverified**), so a fully standard TLS library will not offer only AES-256 by default. Oska must make the policy refuse everything else, not trust the library.

## 4. Oska implementation plan

### What exists (repo, 2026-12-19)
- `std.tls` is a **TLS 1.3 client only**. ADR 0012 excludes a server, 0-RTT, resumption and client certs. Ciphers: AES-128-GCM and ChaCha20-Poly1305. Groups: X25519 and P-256. Ed25519 `CertificateVerify` is accepted. A `std.tls` test server exists, **loopback tests only, ECDSA P-256 signing, not shipped** (`crates/oskac/tests/tls/server.osk`).
- `std.x509` builds and verifies chains (including Ed25519 keys and the server-auth EKU). No OCSP; I saw no revocation checking.
- No TLS **exporter**, no **CBOR**, no **ML-KEM**, no **ML-DSA**, no **SHA-3**, no AES-256 in `std/`.
- `std.hkdf` and `std.hmac` expose SHA-256 only; SHA-384 exists in `std.sha2` (`sha384`). ADR 0070 says HMAC/HKDF at SHA-384 can start before the arrays work, but `std.aead` and `TLS_AES_256_GCM_SHA384` wait for fixed-size arrays (ADR 0064, spec #1255).
- ADRs 0061 and 0065 (Proposed) make the hybrid default, written in Oska with all ML-KEM / ML-DSA sets; ADR 0063 makes keys a unique, wiped type. ADRs 0078 to 0080 already settle signed policy, trusted approver, and fail-closed agent profiles (STP-00's approver echoes ADR 0079).

### What each side needs
- **Client:** AES-256-GCM, HKDF-SHA-384, the exporter, X25519MLKEM768, a way to *only* offer one suite/group/ALPN, the deterministic-CBOR subset, Ed25519 and ML-DSA-65 sign + verify, a durable store for G/O/op_id.
- **Server:** everything above plus a TLS 1.3 server role (certificate/key loading, Ed25519 `CertificateVerify`, ML-KEM encapsulation, no tickets), ML-DSA signing, a **serializable durable ledger** with exactly-once commit (§7.1), and rate limits.

### Staged build order (Inference)
1. **Decisions** (below), then ADRs.
2. HMAC/HKDF-SHA-384; deterministic CBOR subset (small, pure, fuzzable) as `std.cbor`.
3. Arrays (#1255), `std.aead` with AES-256-GCM, key type (ADR 0063).
4. TLS exporter in the client engine (RFC 8446 §7.5 derivation from `exp master`) with RFC 8448 traces extended and a "TLS-Exporter" check against the second implementation.
5. ML-KEM-768 and the hybrid group; ML-DSA-65 (ADR 0065).
6. Pin the client to the STP profile (`TlsConfig` that refuses all else).
7. TLS server role, built from the test server, with Ed25519 and the hybrid.
8. STP application layer: frames, signatures, state machine; then the ledger-backed service.
9. Formal model before the implementation ticket opens (see below).

### Test strategy
- RFC 8448 traces for the key schedule and exporter inputs; the draft's `STP-00-vectors.json` (the main session verifies the signatures); NIST ACVP and Project Wycheproof for ML-KEM, ML-DSA and Ed25519 (ADR 0061 names them as the stand-ins for an audit).
- Differential tests against a mature second stack (OpenSSL/BoringSSL or Go) for the handshake and exporter.
- A TLA+ model of the §6 state machine and §7 ledger (concurrent retries, T14/T15), and a Lean/TLA+ step per `docs/agents/formal.md`; TLA+ passes before an implementation ticket opens (ADR 0019). A new language feature (fixed arrays, key type) also needs the model in the same PR.
- Parser fuzzing for the frame reader; split-at-every-byte tests (T07).

### Top 5 decisions for Adam
1. **Adopt the draft, or build a thinner design on RFC 9421/DPoP over standard TLS?** (§2). It sets the scope of every later decision.
2. **Is STP an `std` library or an application of it?** Putting a server and ledger in `std` widens authority; ADR 0012 says "no server" today, so this reverses it.
3. **Which certificate and revocation model?** Private CA plus short-lived Ed25519 certs, or OCSP stapling.
4. **ML-DSA signing mode and who audits the composition** (hedged or deterministic; the draft asks for independent review).
5. **Order of work:** AES-256-GCM / arrays / key type first (#1255 and ADR 0064) or the exporter first. The exporter is small and independent.

## Open questions
- Is "RFC 10024" real, and what does it say? Which RFC or draft defines X25519MLKEM768, and what does IANA list?
- Exact RFC 9846 §7.5 text; RFC 5705 label rules; RFC 9525/7301 titles.
- Macaroons and Biscuit primary sources; RFC 8705 and RFC 9334 text.
- FIPS 204 sizes confirmed from the standard.

## Sources
- S1 RFC 9846: https://www.rfc-editor.org/rfc/rfc9846.html (via search snippet)
- S2 Search for "RFC 10024" (no document found), `draft-ietf-tls-hybrid-design`: https://datatracker.ietf.org/doc/draft-ietf-tls-hybrid-design/writeup/
- S3 Mbed TLS TLS-Exporter commit (RFC 8446 §7.5): https://git.trustedfirmware.org/plugins/gitiles/mirror/mbed-tls/+/44042f0a57aafd3e9d2fd80354114eb66c5dae97%5E%21/library/ssl_tls13_keys.h
- S4 Hybrid-design approval: https://mailarchive.ietf.org/arch/msg/ietf-announce/BjFYcZNLJ8Szo9klYOGPDfJrHx8/
- S5 `draft-ietf-tls-ecdhe-mlkem-05`: https://www.ietf.org/archive/id/draft-ietf-tls-ecdhe-mlkem-05.txt; codepoint note: https://docs.rs/mlkem-tls/0.2.0/src/mlkem_tls/lib.rs.html
- S6 CBOR CDE: https://datatracker.ietf.org/doc/draft-ietf-cbor-cde
- S7 RFC 9881: https://www.rfc-editor.org/rfc/rfc9881.html
- S8 ML-DSA hedged/deterministic: https://arm-software.github.io/psa-api/crypto/1.3/ext-pqc/api/mldsa.html
- S9 `draft-ietf-tls-mldsa-05`: https://www.ietf.org/archive/id/draft-ietf-tls-mldsa-05.html
- S10 RFC 9266: https://www.rfc-editor.org/info/rfc9266
- S11 RFC 9449 https://rfc-editor.org/rfc/rfc9449.html; RFC 9421 https://rfc-editor.org/rfc/rfc9421.html
- S12 Web Bot Auth: https://datatracker.ietf.org/doc/html/draft-ietf-webbotauth-httpsig-protocol
- S13 RFC 8705 https://www.rfc-editor.org/info/rfc8705; RFC 9334 AUTH48 thread: https://mailarchive.ietf.org/arch/msg/auth48archive/k7PCBT0t2wYZzQwNDIHHqlndl54/
- S14 MCP authorization: https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization
- Repo: ADRs 0012, 0036, 0061, 0062, 0063, 0065, 0070, 0078, 0079, 0080; `crates/oska-check/src/std/{tls,x509,sha2,hkdf,hmac,ed25519}.osk`; `docs/agents/formal.md`; the STP-00 draft and its vectors file, as uploaded to the thread on 2026-12-19 (not committed).

## Verification of the supplied fixture

Checked 2026-12-19 with a throwaway Python script (cryptography 50.0.1 for Ed25519 and ML-DSA-65, a 40-line CBOR encoder, hashlib). Nothing from the script is committed.

| Check | Result |
|---|---|
| All three frames: length prefix equals payload size (3453, 10407, 3483), payload is one CBOR item, and re-encoding it with the draft's deterministic rules gives identical bytes (so no nonminimal integer or extra data) | Pass |
| `E([aud])` equals `exporter_context` | Pass |
| `H(E([G, O]))` equals `D` (SHA-384) | Pass |
| `H(E(Q))` equals `Q_hash`, and the result's first field equals it | Pass |
| Result has code 0 and receipt equal to `D` | Pass |
| Ed25519 half of all five signatures (service challenge, grant, holder, approval, service result) over `E(["STP-00", role, x])` with the synthetic `B` | Pass |
| ML-DSA-65 half of the same five signatures, empty context, pure | Pass |
| Negative control: each ML-DSA signature over the message plus one extra byte | Rejected |
| Key sizes: Ed25519 signature 64, ML-DSA-65 signature 3309, public key 1952 | Match the draft |

Inference: the fixture is internally consistent and a second implementation can use it as a first target. It does not cover the TLS handshake or exporter (B is synthetic), any of tests T02 to T17, or the ledger. The draft itself says a full TLS transcript fixture and negative vectors are still missing (§10.1). I did not check the ML-DSA signatures against a second independent library, only against the OpenSSL-backed one in `cryptography`.
