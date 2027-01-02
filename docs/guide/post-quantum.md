# Post-quantum cryptography

A quantum computer large enough to run Shor's algorithm breaks RSA, elliptic-curve key exchange and elliptic-curve signatures. Two threats follow. An attacker can record encrypted traffic today and read it later (harvest now, decrypt later), so key exchange has to resist quantum attack first. Signatures matter once someone can forge them, so they have a longer runway. Oska ships the NIST algorithms for both: ML-KEM for key exchange ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)) and ML-DSA for signatures ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)). [ADR 0061](../adr/0061-tls-offers-ml-kem-by-default-and-the-algorithm-policy-follows-nist-ir-8547.md) records the defaults.

## What you get without doing anything

`std.tls` offers the hybrid `X25519MLKEM768` first and X25519 second ([RFC 10024](https://www.rfc-editor.org/rfc/rfc10024)). The shared secret is safe if either X25519 or ML-KEM-768 holds, so a flaw in the newer algorithm cannot make a connection weaker than it was. The cost is a larger first message: 1,216 bytes of ML-KEM key instead of 32 bytes of X25519. `tls.TlsConfig.default()` does this; there is nothing to enable. See [TLS](tls.md).

To turn the hybrid off, write `tls_hybrid = false` under `[crypto]` in `oska.toml`. X25519 alone is then all a connection offers, and the algorithm policy below dates it.

## The algorithms

| Module | Algorithms | Parameter sets |
| --- | --- | --- |
| `std.mlkem` | ML-KEM, key encapsulation | 512, 768, 1024 |
| `std.mldsa` | ML-DSA, signatures | 44, 65, 87 |
| `std.kem` | the `Kem` trait and `Hybrid<A, B>`, which joins any two key-encapsulation mechanisms | any |
| `std.hybrid` | `X25519MLKEM768`, the TLS hybrid, as functions | one |
| `std.composite` | verify ML-DSA plus a classical signature (RFC 10073) | six |

A value of one parameter set is never accepted where another is expected: the sets have different types, and their lengths are part of those types. Every implementation passes the NIST ACVP vectors and the Wycheproof vectors on both backends.

Private keys are **use-once values** ([ADR 0082](../adr/0082-a-type-can-be-use-once-and-a-key-is-the-first-use-once-type.md)): they cannot be copied, they are wiped when they go out of scope, and the signing functions borrow one with `ref`. Reading a key's bytes with `expose()` is an audit site.

A signature, checked and made again:

```oska
use std.mldsa

fn sign_and_check(seed: Array<U8, 32>, random: Random, message: Bytes) -> Result<Bool, mldsa.MlDsaError> {
    let pair = mldsa.keygen_65(seed)?
    let signature = mldsa.sign_65(pair.private_key, message, "example".to_bytes(), random)?
    Ok(mldsa.verify_65(pair.public_key, message, "example".to_bytes(), signature))
}
```

`sign_65` is hedged: it takes the `Random` capability and mixes 32 fresh bytes into each signature, so two signatures of one message differ. Because it takes a capability, the authority report of `oskac check` lists `Random` for a program that signs this way, and `oskac crypto` marks the algorithm with `oska:capability`. `sign_65_deterministic(key, message, context)` takes no capability and always gives the same signature for the same key, message and context; use it only where signatures must repeat or there is no `Random`. `sign_65_with_randomness` takes the 32 bytes from the caller and is for known-answer vectors. The 44 and 87 sets have the same three functions. Take the seed of `keygen_65` from `Random`, never from a constant. The context string keeps a signature made for one purpose from passing as another.

## Choosing what a program may use: `[crypto] policy`

The compiler knows which algorithms a program can reach from `main` and its tests, and judges them against a **profile** you choose in `oska.toml`:

```toml
[crypto]
policy = "default"   # or "cnsa-2.0", or "compat"
```

| Profile | Quantum-vulnerable algorithms (RSA, ECDSA, Ed25519, X25519) | Smallest sets (ML-KEM-512, ML-DSA-44) |
| --- | --- | --- |
| `default` | noted from 2031-01-01, an error from 2036-01-01 (NIST IR 8547) | refused (`E0458`) |
| `cnsa-2.0` | noted from 2027-01-01, an error from 2031-01-01 | refused; only ML-KEM-1024 and ML-DSA-87 allowed |
| `compat` | as `default` | allowed, and flagged in the crypto report |

The date is the system clock; `oskac check --today 2031-06-01` (or `OSKA_TODAY`) tests a future date. There are no waivers: the profile is the only lever, so a program that needs an old algorithm after its date says so by choosing `compat`. `E0459` is a quantum-vulnerable algorithm past its date.

## The crypto report

`oskac crypto` prints a CycloneDX 1.6 CBOM, a bill of materials of every algorithm and parameter set the program can reach, each with its NIST quantum security level and its call site. Commit a baseline and compare:

```sh
oskac crypto --update-baseline=crypto-baseline.json
oskac crypto --baseline=crypto-baseline.json
```

The second command exits with 3 when an algorithm is added, removed or changed. Review the change, then update the baseline. See [`oskac crypto`](cli-reference.md#oskac-crypto).

## FIPS mode

`oskac check --fips` (or `fips = true` under `[crypto]`) refuses X25519 where it is used without ML-KEM (`E0460`): a hybrid, ML-KEM-768 and ML-KEM-1024 pass. This is a check on the algorithms, not a FIPS 140-3 validation; Oska is not validated, and the messages say so. Self-tests and a compliance report are tracked in spec #569.

## Stores

A store's checkpoint can be signed with ML-DSA-65 or ML-DSA-87 (which `cnsa-2.0` requires) instead of Ed25519; see [signing a checkpoint with ML-DSA](store.md#signing-a-checkpoint-with-ml-dsa).

## Releases

From v0.8.0, which is not out yet, Oska's own releases carry a second signature, `SHA256SUMS.mldsa.sig`, a pure ML-DSA-65 signature of `SHA256SUMS` beside the Ed25519 SSH signature. The key is published as `https://oskalang.dev/oska-release-mldsa.pub`. `oskac self check` and `oskac self update` check it, and so does the Oska release verifier (`scripts/release/verify.osk`); `ssh-keygen`, the shell installers and `verify.sh` cannot, and keep checking the Ed25519 signature. Releases before v0.8.0 have only the Ed25519 signature; v0.8.0 and v0.8.1 carry both; from v0.8.2 on a release without a valid ML-DSA signature is refused. The maintainer's side is in `docs/agents/release.md`.

## What is not built yet

- A post-quantum bootstrap for the first install: the installers run before any Oska exists, so they trust the Ed25519 signature alone.
- Signing with a composite signature: Oska verifies them (RFC 10073) but does not make them.
- HQC and FN-DSA are not included ([ADR 0065](../adr/0065-ml-kem-and-ml-dsa-ship-all-their-parameter-sets-and-the-algorithm-is-swappable.md)).
