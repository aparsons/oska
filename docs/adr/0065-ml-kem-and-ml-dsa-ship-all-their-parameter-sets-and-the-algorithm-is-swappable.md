# ML-KEM and ML-DSA ship all their parameter sets, and the algorithm is swappable

## Status

Proposed.

## Decision

Oska ships all three **parameter sets** of ML-KEM (512, 768, 1024) and of ML-DSA (44, 65, 87). ML-KEM-512 and ML-DSA-44 are allowed only in the **compat profile**. The `default` profile, which prefers X25519MLKEM768, and the `cnsa-2.0` profile, which allows only ML-KEM-1024 and ML-DSA-87, reject them, and the crypto report flags each use.

Each parameter set is a type that owns its sizes, using the fixed-size arrays of [ADR 0064](0064-fixed-size-arrays-and-const-generics-are-built-before-the-post-quantum-algorithms.md). No length appears outside that type. One interface exists per algorithm family, one for key encapsulation and one for signatures, plus a generic hybrid with the order of its parts as part of the type. A TLS codepoint maps to an implementation through a closed enum at the protocol edge, and each **policy profile** is data.

HQC and FN-DSA are not implemented now. The interfaces are tested with a fake key encapsulation whose keys and ciphertexts have HQC sizes, which are several kilobytes, so no hard-coded size survives. Real implementations wait for a published FIPS draft and an assigned TLS codepoint.

## Why

Bigger sets give the strength that stricter policies ask for, and they cost little once sizes live in one type. The smallest sets stay reachable so that Oska can talk to a peer that offers nothing larger, but only by choice and in plain view. HQC is NIST's backup to ML-KEM. As of 2026-12-05 FIPS 207 is unpublished and its TLS groups are unassigned, and its sizes are still changing, so code written now would be redone. The fake key encapsulation proves the swap for the price of a test.

## Considered options

- **Only 768/65 or 1024/87.** Smaller, but the smallest sets stay out of reach for peers that need them. Rejected.
- **A runtime registry of trait objects.** More open, with a larger stack and heap cost. Rejected until a third-party algorithm is a real need.
- **Implement HQC now, behind a flag.** Proves the swap, but the standard is not final and the reference code is not constant time. Rejected.

## Consequences

Each set is checked against the NIST test vectors, so the work grows with the number of sets. The TLS key-share path sizes its buffers from the type. A later HQC or FN-DSA adds a type and a codepoint, and changes no interface. The research note `docs/research/2026-12-pq-parameter-sets-and-algorithm-agility.md` holds the sizes and sources. ADRs 0061 to 0063 in PR 1196 hold the earlier post-quantum decisions. This record adds to them and does not change them.
