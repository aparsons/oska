# Should Oska increase the strength of its release signing key because of post-quantum cryptography risks, or because of other recent advances in attacks on cryptography (including AI-assisted cryptanalysis)?

Date of access: 2026-12-12

Scope: 18 external sources read (listed at the end). Oska facts come from `docs/agents/release.md`, ADRs 0053 and 0065, and `docs/research/2026-12-post-quantum-cryptography.md` (called "the PQ note"). Lines marked "Inference:" are my own conclusions. Questions the sources did not settle are marked **Open**.

## Answer

- Inference: Do not change the key now. A bigger Ed25519 key does not exist, and no credible result threatens Ed25519 or SHA-256 today.
- Inference: The real PQ risk is a forged release after a quantum computer exists, not "harvest now, decrypt later". It needs a key that outlives that date. Oska can rotate; the cost is that old installers must be downloaded again.
- Inference: AI-assisted cryptanalysis is not a reason. The one ECC paper found states a goal and reports no result.
- Inference: The best use of effort is a plan for rotation and for a second PQ signature, with a trigger list (section 4). Then protect the key against theft, which is the likelier loss.

## 1. Threat model

- **What Shor breaks.** Oska signs with an OpenSSH Ed25519 key. Its public half is pinned in the installers and in `verify.osk` ([release.md](../agents/release.md)). A quantum computer running Shor's algorithm solves the elliptic-curve discrete log, so it recovers the private key from the public key. Larger classical keys (Ed448, P-384, RSA 4096) rest on the same kind of problem and do not help. NIST IR 8547 deprecates EdDSA and ECDSA after 2030 and disallows them after 2035, as the PQ note records ([NIST IR 8547 PDF](https://nvlpubs.nist.gov/nistpubs/ir/2026/NIST.IR.8547.pdf)).
- **How far away.** Gidney (May 2025) estimates RSA-2048 can be factored in under a week with under one million noisy qubits ([arXiv 2505.15917](https://arxiv.org/abs/2505.15917)). A March 2026 paper by Babbush, Gidney, Boneh and others estimates ECDLP-256 with under 1,200 logical qubits and under 90 million Toffoli gates, or under 1,450 logical qubits and under 70 million. It says this could run in minutes on under half a million physical qubits, with 1e-3 physical error rates. The authors did not publish the circuits and gave a zero-knowledge proof instead ([arXiv 2603.28846](https://arxiv.org/abs/2603.28846), via the [Google Research page](https://research.google/pubs/securing-elliptic-curve-cryptocurrencies-against-quantum-vulnerabilities-resource-estimates-and-mitigations/)). Note that these are resource estimates, not a machine. **Open**: the size of the largest working machine today. I read no primary source on it.
- **Does "harvest now, decrypt later" apply?** No, for signatures. A signature has no secret payload to store. A forger needs the attack before the verifier checks. Past signatures stay valid evidence of the key they were made with.
- Inference: What matters is (a) how long the key stays pinned, (b) how long a signed artifact is trusted, and (c) how fast Oska can change the key. Oska's index lives 90 days at most, which limits replay of old indexes ([release.md](../agents/release.md)). The key itself is pinned in every downloaded installer, with no expiry. A user who installed in 2026 keeps trusting that key in 2036 unless they update. That is the exposure.
- Inference: A "Q-Day" forger also needs a delivery path (the site, a GitHub release, or a mirror). Verification by the pinned key is the main defence, so the pinned key is the target.

## 2. "Stronger key" options

| Option | What it is | Sizes (bytes) | Source |
|---|---|---|---|
| Ed25519 (today) | classical, breaks to Shor | not measured here | n/a |
| ML-DSA-44 / 65 / 87 | FIPS 204 lattice | pk 1312 / 1952 / 2592; sig 2420 / 3309 / 4627 | [RFC 9881](https://datatracker.ietf.org/doc/rfc9881/) |
| SLH-DSA 128s / 128f / 256s / 256f | FIPS 205 stateless hash-based | pk 32 / 32 / 64 / 64; sig 7856 / 17088 / 29792 / 49856 | [RFC 9909](https://datatracker.ietf.org/doc/rfc9909/) |
| LMS (SHA-256, W=8) | SP 800-208 stateful hash-based | pk 56; sig about 1452 (H10), about 1772 (H20) | [RFC 8554](https://www.rfc-editor.org/rfc/rfc8554) (my reading of its formulas) |
| Composite ML-DSA + Ed25519 | one key, one signature | sum of both | [RFC 10073](https://datatracker.ietf.org/doc/draft-ietf-lamps-pq-composite-sigs/) |

Notes on the table:

- RFC 9881's own ASN.1 module gives the ML-DSA-87 public key as 2602 bytes, against 2592 in its table ([RFC 9881](https://datatracker.ietf.org/doc/rfc9881/)). I used 2592. Check FIPS 204 before coding. The NIST FIPS 204 page has no sizes ([NIST FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)).
- FIPS 204 and 205 are final (August 2024), as in the PQ note.
- **LMS state.** RFC 8554 says a one-time key state used twice leaves no security guarantee, and tells developers to use the scheme only where state reuse is prevented ([RFC 8554](https://www.rfc-editor.org/rfc/rfc8554)). SP 800-208 approves LMS, XMSS, HSS and XMSS^MT ([NIST SP 800-208](https://csrc.nist.gov/pubs/sp/800/208/final)). Oska's re-sign runs unattended in CI from a secret, so state management would be hard. Inference: LMS is a poor fit for the current pipeline. The index is re-signed monthly, so a tree of height 10 (1,024 signatures) is enough, but a restored backup or a re-run workflow could reuse state.
- **CNSA 2.0.** The NSA FAQ approves LMS and XMSS for software and firmware signing, prefers LMS with SHA-256/192, and does not allow HSS or XMSS^MT. It says NSA expects some long-lived signatures to use them in 2025, before validated ML-DSA is widely available. It also says "validated ML-DSA is approved for all signing use cases" and that CNSA 2.0's parameter is ML-DSA-87 ([NSA CNSA 2.0 FAQ](https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF)). **Correction to the brief**: that FAQ does not contain "prefer by 2025, exclusively by 2030" for signing. It ties 2030 only to equipment transitions. The algorithms PDF failed to load, so the exact per-category dates are **Open**.
- **NIST IR 8547.** Deprecated after 2030, disallowed after 2035 for EdDSA and ECDSA, as in the PQ note. Hybrids and dual signatures are accepted if one part is NIST-approved ([NIST IR 8547 PDF](https://nvlpubs.nist.gov/nistpubs/ir/2026/NIST.IR.8547.pdf)). The PQ note also gives CNSA dates. Inference: Oska is not a US federal system, so these are guides, not duties.

### Tool support

- **OpenSSH.** The release notes say 10.4 (2026-07-06) added experimental composite ML-DSA-44 + Ed25519 keys (`ssh-keygen -t mldsa44-ed25519`). 10.6 (2026-10-06) enabled the hybrid `ssh-mldsa44-ed25519` signature algorithm. 10.6p2 (2026-11-05) allowed it as a CA signature algorithm. 10.1 removed experimental XMSS key support. No hash-based signature was added ([OpenSSH release notes](https://www.openssh.org/releasenotes.html)). The `ssh-keygen` man page lists `mldsa44-ed25519` and `mldsa87-p384` as `-t` key types ([ssh-keygen(1)](https://man.openbsd.org/ssh-keygen.1)).
  - **Open**: whether `ssh-keygen -Y sign` and `-Y verify` (the sshsig format) accept these keys. The release notes and man page do not say. I could not read `PROTOCOL.sshsig` (the host blocked it). Test it on a real 10.6 build before any plan relies on it.
  - Inference: a user's `ssh-keygen` on an older OS will not know the key type. Installers run `ssh-keygen -Y verify` on user machines, so a PQ requirement would break users with OpenSSH older than 10.6.
- **Sigstore.** A June 2025 Sigstore post says ML-DSA was chosen over SLH-DSA for smaller signatures, that ML-DSA is in the protobuf specs and in sigstore-go for user-supplied keys, and that the public-good services wait for vetted post-quantum support in Go. Open questions listed there: dual signatures, signature stripping, one bundle or two ([Sigstore blog, a lead](https://blog.sigstore.dev/post-quantum-2025/)). The post is 18 months old. **Open**: current Sigstore status.
- **minisign.** A fetch of the minisign page returned a summary that says it defaults to SLH-DSA and still supports Ed25519 ([minisign](https://jedisct1.github.io/minisign/)). This conflicts with what I expected, and I could not check the primary source code or release notes. Treat as **Open**.
- **Other language toolchains.** Not read. **Open**.
- **Oska's own tools.** ADR 0065 proposes all three ML-DSA sets and says the algorithm is swappable. Its Status is "Proposed" ([ADR 0065](../adr/0065-ml-kem-and-ml-dsa-ship-all-their-parameter-sets-and-the-algorithm-is-swappable.md)). The PQ note records that Oska plans to sign with pure ML-DSA. `verify.osk` uses `std.sshsig`, which today handles Ed25519.

## 3. Other recent advances and attacks

- **AI-assisted cryptanalysis: hype or result?** The one direct ECC paper I found is "Mage" (arXiv 2512.12483, v3 dated 2026-01-01). Its abstract states a goal of learning the link between public and private keys on secp256r1 with language-model architectures, and reports no success ([arXiv 2512.12483](https://arxiv.org/abs/2512.12483)). A May 2026 survey of 90 publications from 2021-2025 says cryptanalysis and hashing are heavily studied. It does not claim a break of Ed25519, SHA-256 or ECDLP in the abstract I read ([ePrint 2026/1006](https://eprint.iacr.org/2026/1006)). Two blog posts in the search results claim AI "broke RSA-2048". I did not follow them, since blogs are leads only. Inference: no credible AI result against Ed25519, SHA-256 or ECDLP was found. **Open**: I did not read full papers or search every venue.
- **SHA-256.** Release signing covers `SHA256SUMS`, so the hash matters. The best collision result I read is a 38-step collision (full SHA-256 has 64 steps), with a modified initial value, found by SAT plus computer algebra ([arXiv 2406.20072](https://arxiv.org/abs/2406.20072)). The search also listed a 39-step paper (arXiv 2611.38903) which I did not open. Inference: no practical collision on full SHA-256 is known from the sources I read. Grover gives only a square-root speed-up on preimage search, and I did not read a source for that, so treat it as background.
- **Ed25519 implementation attacks.**
  - Verification inconsistencies and malleability: different libraries disagree on edge cases, and batch and single verification can disagree ([ePrint 2020/1244](https://eprint.iacr.org/2020/1244)). Inference: Oska has two verifiers (`ssh-keygen` and `verify.osk`) that must agree. The test suite already requires the same verdict on its cases, but adds no malleable signature case that I saw. This is a cheap check to add.
  - "Double public key" oracle: because EdDSA is deterministic, a signing API that accepts the public key as input can leak the private key ([arXiv 2308.15009](https://arxiv.org/abs/2308.15009)). Inference: `ssh-keygen -Y sign` takes only a key file, so this does not apply to the CI step as described. A signing wrapper in Oska (ADR 0053 plans one) must not take the public key as a separate input.
  - Fault attacks on deterministic EdDSA are known ([Kudelski, FDTC 2017](https://research.kudelskisecurity.com/wp-content/uploads/2017/10/practical-fault-attack-against-eddsa_fdtc-2017.pdf), found by search, not read in full). They need physical access to the signer. Inference: a hosted CI runner is not in scope.
- **Key compromise is the real risk.** No primary source in this pass measured it. The facts are in Oska's own setup ([release.md](../agents/release.md)):
  - The key has no passphrase and lives in a GitHub environment secret.
  - The `release` environment has no required reviewers (decided 2026-11-10).
  - `main` can read the key for the monthly unattended re-sign.
  - Installers are pinned to one key with no revocation path other than a full re-download.
  Inference: theft of the secret, or a bad workflow change on `main`, is far likelier than a quantum computer or a new cryptanalysis result. Spending on key custody (an HSM or a hardware-backed key, reviewers on the environment, a branch rule on the workflow) buys more than a new algorithm.

## 4. What Oska could do, ranked

All rankings are Inference.

1. **Do nothing to the algorithm now; write a trigger list.** Cheapest, and there is no threat in the sources. Triggers, any one of which starts work:
   - A published, peer-reviewed attack on Ed25519 or SHA-256 (not a blog or a preprint with no verification).
   - A credible announcement of a quantum machine near the estimates above.
   - `ssh-keygen -Y sign` and `-Y verify` support for a PQ key in a stable OpenSSH, and that version widely deployed.
   - Oska's own ML-DSA verifier ships and passes test vectors (ADR 0065).
   - Any NIST or NSA date that Oska chooses to follow (2030 deprecation).
   - Any sign the key leaked.
2. **Improve key custody and the rotation path (do soon).** This addresses the likelier risk. It also makes any later change cheap. Items: a hardware-backed or passphrase-protected offline key for the monthly signing step, or at least required reviewers on the environment; a test that rotates the key end to end in the dry-run; a note on how fast a rotation can reach users.
3. **Make installers accept a key set, and pin a successor key early.** Today a rotation breaks every old installer, which `release.md` states ("Don't rotate it casually"). If the installer pins two keys (current and next, held offline), a later rotation needs no re-download. `verify.osk` and `site/oska-release.pub` need the same change (the test checks they match). Inference: this is the main agility cost, and it is a one-time change.
4. **Dual signing in the release index: Ed25519 plus a PQ signature.** The index is already a separate file with its own namespace (`oska-index`), and the monthly re-sign gives a regular point to add a second signature file. Plan: add `release-index.json.pq.sig` with ML-DSA-44 or 65; verifiers accept both and warn if the second is absent; installers require both after a set date. Dual signing is allowed by NIST IR 8547 if one part is approved. Costs:
   - ML-DSA-44: +2420 bytes per signature and a 1312-byte public key in each installer (pk and sig roughly 1.3 KB and 2.4 KB; base64 adds one third). ML-DSA-65: 1952 and 3309. ML-DSA-87: 2592 and 4627 (all [RFC 9881](https://datatracker.ietf.org/doc/rfc9881/)).
   - Installers are shell and use `ssh-keygen` and system tools. They cannot verify ML-DSA without OpenSSH 10.6 or later, if sshsig supports it (**Open**), or an extra binary. The Oska verifier can use `std` once ML-DSA exists (ADR 0065, Proposed).
   - Signing in CI needs OpenSSH 10.6 or later on the runner, or an Oska signer.
   - The composite key `mldsa44-ed25519` (OpenSSH, [release notes](https://www.openssh.org/releasenotes.html)) would give one key and one signature instead of two. Inference: that is simpler for pinning but still needs sshsig support, and it ties both parts to one failure (RFC 10073 notes it gives EUF-CMA, not SUF-CMA, in the PQ note's reading).
5. **Switch to a pure PQ signature** (ML-DSA-87 for CNSA 2.0, or SLH-DSA). Not before 2030-2031. SLH-DSA has the smallest key (32 or 64 bytes) and the most conservative assumptions, but signatures of 7.8 to 49.9 KB ([RFC 9909](https://datatracker.ietf.org/doc/rfc9909/)). That is large for an index fetched on every install.
6. **LMS/XMSS.** Rank last for Oska. It suits firmware roots of trust with a hardware signer (the CNSA FAQ says to keep state in an HSM). The unattended CI re-sign makes state reuse likely. The pk (56 bytes) and sig (about 1.5 to 1.8 KB) are small, which is attractive, but only if signing moves to a controlled device.

### How rotation and re-sign carry a change

- **Today.** Rotation is documented: new key as `RELEASE_SIGNING_KEY`, new `site/oska-release.pub`, re-sign old releases or delete them, delete and re-sign the index with `--previous-key`, continue the serial ([release.md](../agents/release.md)). Old installers and old `oskac` builds report `bad_index` and must be downloaded again.
- **Serial and expiry.** The serial only goes up and the index expires after 90 days, so the monthly re-sign is a ready carrier for a second signature file. Inference: the same job can add the PQ signature with no new schedule.
- **Pinned key.** `install.sh` and `install.ps1` are pinned by `pin.sh`, and `verify.osk` holds a literal copy that a test compares. Any algorithm change touches all three, `SECURITY.md`, the guide, and `security_policy.rs`.
- **Old releases.** `stage-site.sh` checks every release against the current key and stops the build on one failure. A PQ rollout must keep old releases verifiable (re-sign, or accept the old key for old tags). Inference: accept-both with a date is the least work.
- **ADR 0053** plans Ed25519 checkpoint signing in Oska stores, a different key and use. It does not decide release signing, and no ADR I found on signing covers algorithm agility for the release key. ADR 0065 covers swappable algorithms for Oska's `std`. Inference: a short ADR for release-key agility should follow if option 3 or 4 is chosen.

## Open questions

- Does `ssh-keygen -Y sign/verify` accept `mldsa44-ed25519`? (Test on OpenSSH 10.6.)
- What is minisign's real PQ status? The fetch summary and my expectation disagree.
- Current state of Sigstore, Go's `crypto`, and other toolchains' release signing.
- Largest quantum machine today, and any ECDLP-256 estimate other than the March 2026 paper.
- The CNSA 2.0 algorithms PDF per-category dates.
- Whether any AI-assisted cryptanalysis paper beyond the ones above claims a real result.

## Prompt-injection notes

None found in the pages read.

## Sources

1. https://arxiv.org/abs/2505.15917 (Gidney, RSA-2048)
2. https://arxiv.org/abs/2603.28846 (ECDLP-256 resource estimates)
3. https://research.google/pubs/securing-elliptic-curve-cryptocurrencies-against-quantum-vulnerabilities-resource-estimates-and-mitigations/
4. https://www.openssh.org/releasenotes.html
5. https://man.openbsd.org/ssh-keygen.1
6. https://datatracker.ietf.org/doc/rfc9881/ (ML-DSA sizes)
7. https://datatracker.ietf.org/doc/rfc9909/ (SLH-DSA sizes)
8. https://www.rfc-editor.org/rfc/rfc8554 (LMS)
9. https://csrc.nist.gov/pubs/sp/800/208/final
10. https://csrc.nist.gov/pubs/fips/204/final (no sizes on page)
11. https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.205.pdf (read in part; sizes came from RFC 9909)
12. https://media.defense.gov/2022/Sep/07/2003071836/-1/-1/0/CSI_CNSA_2.0_FAQ_.PDF
13. https://nvlpubs.nist.gov/nistpubs/ir/2026/NIST.IR.8547.pdf (via the PQ note)
14. https://datatracker.ietf.org/doc/draft-ietf-lamps-pq-composite-sigs/ (RFC 10073, via the PQ note)
15. https://arxiv.org/abs/2512.12483 (Mage)
16. https://eprint.iacr.org/2026/1006 (AI-aided cryptography survey)
17. https://arxiv.org/abs/2406.20072 (SHA-256 38-step)
18. https://eprint.iacr.org/2020/1244 (Ed25519 verification) and https://arxiv.org/abs/2308.15009 (EdDSA oracle)
19. https://blog.sigstore.dev/post-quantum-2025/ (lead) and https://jedisct1.github.io/minisign/ (unverified summary)
20. Repo: `docs/agents/release.md`, `docs/adr/0053`, `docs/adr/0065`, `docs/research/2026-12-post-quantum-cryptography.md`
