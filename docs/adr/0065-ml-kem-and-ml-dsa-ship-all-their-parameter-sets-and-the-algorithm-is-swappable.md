# ML-KEM and ML-DSA ship all their parameter sets, and the algorithm is swappable

## Status

Accepted. Built in the post-quantum spec (#1358).

## Decision

Oska ships all three **parameter sets** of ML-KEM (512, 768, 1024) and of ML-DSA (44, 65, 87). ML-KEM-512 and ML-DSA-44 are allowed only in the **compat profile**. The `default` profile, which prefers X25519MLKEM768, and the `cnsa-2.0` profile, which allows only ML-KEM-1024 and ML-DSA-87, reject them, and the crypto report flags each use.

Each parameter set is a type that owns its sizes, using the fixed-size arrays of [ADR 0064](0064-fixed-size-arrays-and-const-generics-are-built-before-the-post-quantum-algorithms.md). No length appears outside that type.

**Proposed, not yet decided by Adam:** one interface per algorithm family, one for key encapsulation and one for signatures, plus a generic hybrid with the order of its parts as part of the type; a closed enum that maps a TLS codepoint to an implementation at the protocol edge; ML-DSA signing that is hedged (random) by default; and policy profiles that are data. They come from the research note, where they are marked as inference, and each can change at review.

HQC and FN-DSA are not implemented now. A test sends a fake key encapsulation whose keys and ciphertexts have HQC sizes, several kilobytes, through the TLS key-share path, so no hard-coded size survives. Real implementations wait for a published FIPS draft and an assigned TLS codepoint.

When that trigger fires, HQC is built under these rules:

- **Start.** Both a published FIPS 207 draft and assigned IANA codepoints must exist.
- **Groups.** Only the PQ/PQ groups that pair HQC with ML-KEM (HQC-192 with ML-KEM-768 and HQC-256 with ML-KEM-1024). Never HQC alone, and never with a classical algorithm.
- **Profiles.** Only a new opt-in `hedge` policy profile offers HQC. The `default` and `cnsa-2.0` profiles never do.
- **Constant time.** From the first release, with secret integers and a test of the generated code on every shipped backend. HQC does not ship until it passes.

## Why

Bigger sets give the strength that stricter policies ask for, and they cost little once sizes live in one type. The smallest sets stay reachable so that Oska can talk to a peer that offers nothing larger, but only by choice and in plain view. HQC is NIST's backup to ML-KEM. As of 2026-12-05 FIPS 207 is unpublished and its TLS groups are unassigned, and its sizes are still changing, so code written now would be redone. The fake key encapsulation proves the swap for the price of a test.

## Considered options

- **Only 768/65 or 1024/87.** Smaller, but the smallest sets stay out of reach for peers that need them. Rejected.
- **A runtime registry of trait objects.** More open, with a larger stack and heap cost. Not chosen in the proposal above; the closed enum is simpler until a third-party algorithm is a real need.
- **Offer HQC alone, or with X25519 or X448.** A lone HQC loses the lattice protection, and the classical pairings give no quantum protection if HQC breaks. Rejected.
- **Implement HQC now, behind a flag.** Proves the swap, but the standard is not final and the team's 2025 specification says the reference code is not constant time (see the research note). Rejected.

## Consequences

Each set is checked against the NIST test vectors, so the work grows with the number of sets. The TLS key-share path sizes its buffers from the type. A later HQC or FN-DSA adds a type and a codepoint, and changes no interface. The research note `docs/research/2026-12-pq-parameter-sets-and-algorithm-agility.md` holds the sizes and sources. ADRs 0061 to 0063 in PR 1196 hold the earlier post-quantum decisions. This record adds to them and does not change them.
