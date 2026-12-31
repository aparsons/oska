# Fixed-size arrays and const generics are built before the post-quantum algorithms

## Status

Accepted. Built in the post-quantum spec (#1358). It reopens the "fixed-size arrays" item that [ADR 0031](0031-list-gets-set-pop-and-truncate-and-no-fixed-arrays-iterators-tuples-or-literals-yet.md) put off, and ADR 0031 named FFI and packed buffers as the reasons to reopen it.

## Decision

Oska gets a fixed-size array type and length parameters, a length in a type, before the post-quantum algorithms of [ADR 0065](0065-ml-kem-and-ml-dsa-ship-all-their-parameter-sets-and-the-algorithm-is-swappable.md) are built. A key, a ciphertext, a signature and a shared secret each have a type whose length is part of the type. Mixing the sizes of two parameter sets is then a compile error, not a run-time check.

## Why

Every parameter set of ML-KEM and ML-DSA has its own key, ciphertext and signature lengths, and a wrong-length buffer in cryptographic code is a bug that must not reach a run. A `Bytes` with a `requires` on its length checks this at run time. A length in the type checks it once, when the program is checked, and the same feature serves hash states, FFI and packed buffers, the uses that ADR 0031 said would reopen the question. Adam chose the general feature over a narrow length-indexed `Bytes` on 2026-12-05.

## Considered options

- **A narrow length-indexed `Bytes` only.** Smaller, and enough for every post-quantum buffer. Rejected: it would be a second way to write a length once general arrays exist.
- **Build the algorithms first on `Bytes` with `requires` and migrate later.** Soonest, but it risks an API change in a security module. Rejected.
- **One module per parameter set.** Rejected: the code is copied for each set and the copies drift.

## Consequences

The post-quantum build waits on a spec for this feature. That spec changes the checker, the interpreter and all five native back ends, and it must extend the Lean model of [ADR 0018](0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md), which refuses lists today, or state why arrays stay outside it. It needs a step-count rule that both backends share ([ADR 0021](0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)) and a decision on `docs/design.md`, which has no room for it now.

## Note: syntax and Lean

[ADR 0071](0071-an-array-is-written-array-t-n-and-its-length-is-a-sum-or-product-of-constants-and-length-parameters.md) records the surface syntax (`Array<T, N>`), the length rule, the heap policy for large arrays, and why arrays stay outside Oska Core and the Lean model, which settles the Lean question left open under Consequences. The title says "const generics"; the term used since is **length parameter** (`GLOSSARY.md`).
