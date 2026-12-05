# A cryptographic key is a unique value that is wiped when dropped

ML-KEM and ML-DSA private keys are 2 to 5 KB, and they must not stay in memory after use. Values in Oska are copy-on-write and reference-counted ([ADR 0001](0001-value-semantics-with-reference-counting.md)), so a secret buffer can be copied without a word and an old copy can survive in freed memory. The prelude gains a **cryptographic key** type that can be neither copied nor shared. It is wiped when it goes out of scope. Reading its bytes needs `expose()`, and a copy needs a named call, and each is an audit site, so the audit list shows every place a key could leak.

## Why

The guarantee is that a key is wiped at once and held by one owner, not wiped eventually. That is the strongest answer and the one a CNSA 2.0 or FIPS user will ask for.

## Considered options

- **Wipe a `Secret<Bytes>` buffer when its last reference goes away.** Rejected by the maintainer: copy-on-write can leave several live copies, and the compiler can keep copies in registers or stack slots, so the guarantee is only "wiped eventually". It is smaller to build.
- **Promise nothing and document the gap.** Rejected: a secure-by-default language should not have this gap.

## Consequences

- A new ownership rule enters the language: a value that is moved, not copied. It reaches the checker, the interpreter and both native backends ([ADR 0014](0014-every-supported-platform-builds-and-runs-natively.md)), and the model in `formal/` must cover it first.
- The rule is the largest piece of work in the post-quantum plan. ML-KEM and ML-DSA keys can use it only once it exists, and until then the first release holds its keys in `Secret<Bytes>` and lists that in the crypto report as a known gap.
