# `std.aead` is the only public AEAD interface, with AES-GCM-SIV as its default

## Status

Proposed.

## Decision

AES-256-GCM, and every authenticated encryption mode after it, reaches programs only through one generic `std.aead`, whose key type carries its length. There is no `std.aes256gcm` beside `std.aes128gcm`, and no private AES-256 core for TLS. `std.aead` waits for the fixed-size arrays and const generics ([ADR 0064](0064-fixed-size-arrays-and-const-generics-are-built-before-the-post-quantum-algorithms.md), spec #1255), and so does the `TLS_AES_256_GCM_SHA384` suite. The HMAC and HKDF tickets at the SHA-384 size do not depend on the arrays and can start first.

The **default AEAD**, the mode `std.aead` uses when a program names none, is AES-GCM-SIV ([RFC 8452](https://www.rfc-editor.org/rfc/rfc8452.html)). A repeated nonce under it leaks only that two messages were equal. AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305 stay available by name, with a caller nonce.

AES-GCM-SIV needs the whole message before it can finish, so streaming seals segments with another mode, such as AES-256-GCM with a counter nonce. The streaming spec settles that.

FIPS mode ([#569](https://github.com/aparsons/oska/issues/569)) refuses ChaCha20-Poly1305 and AES-GCM-SIV at check time. It has no FIPS default. A program in FIPS mode names AES-GCM and makes its nonce with a helper that follows the deterministic construction of SP 800-38D, a fixed field and an invocation counter. A program's stored bytes are the same inside and outside FIPS mode.

## Why

A generic interface turns a wrong key length into a compile error and gives AES, ChaCha20 and later modes one shape, as [ADR 0065](0065-ml-kem-and-ml-dsa-ship-all-their-parameter-sets-and-the-algorithm-is-swappable.md) does for ML-KEM and ML-DSA. A second public module per key size would be kept for good, so it was not added for a shorter wait. A repeated nonce is the most common mistake with GCM and ChaCha20-Poly1305, and a default that survives it fits a language that is meant to be hard to misuse. A refusal in FIPS mode shows up in the diagnostics. A silent switch of mode would make the stored format depend on the mode.

## Considered options

- **A new `std.aes256gcm` beside `std.aes128gcm`.** Smaller and sooner, but the key length stays a run-time check and the module outlives `std.aead`. Rejected by the maintainer.
- **A private AES-256 core for the TLS client now.** Gives TLS interoperability sooner and `std.aead` could wrap it later. Rejected by the maintainer, who chose to wait for `std.aead`.
- **XChaCha20-Poly1305 as the default.** Smaller to build, with safe random 192-bit nonces. Its draft, `draft-irtf-cfrg-xchacha-03`, was last revised on 2020-01-10, expired on 2020-07-13, and has been a "Dead IRTF Document" since 2023-05-02 ([datatracker](https://datatracker.ietf.org/doc/draft-irtf-cfrg-xchacha/history/)), so a pinned copy would be the only spec. Rejected by the maintainer.
- **No default.** Nothing new to build, and the repeated-nonce mistake stays one line away. Rejected.
- **A silent switch to AES-256-GCM with a library counter nonce in FIPS mode.** The same call in both modes, but the stored format depends on the mode and the counter must survive a crash and a restored backup. Rejected.

## Consequences

- AES-256-GCM, AES-GCM-SIV and the TLS suite wait for the arrays work. Until then, TLS offers AES-128-GCM and ChaCha20-Poly1305, as [ADR 0012](0012-tls-git-and-crypto-are-written-in-oska.md) says.
- The work is four specs: `std.aead` with the TLS suite, streaming and key wrap, store encryption with passphrase keys (PBKDF2-HMAC-SHA-384, then Argon2id), and hardware AES. Hardware AES gets its own record when it is written, because it makes the machine-code verifier trust a vendor's constant-time claim. It is planned only after spec 1 benchmarks the bitsliced code.
- AES-GCM-SIV needs POLYVAL, a variant of GHASH, and per-nonce key derivation. It has a 96-bit nonce and needs two passes. Whether Wycheproof covers it is unchecked.
- That ChaCha20-Poly1305, XChaCha20 and AES-GCM-SIV are not approved for FIPS mode is an inference from the research note, not read from SP 800-140C/D. #569 must confirm it.
- The research note is [2026-12-aes-256-gcm-and-stronger-encryption.md](../research/2026-12-aes-256-gcm-and-stronger-encryption.md).
