# A store checkpoint is signed with Ed25519 and kept outside the store directory

> Amended: a checkpoint may be signed with ML-DSA-65; see [the amendment](#amendment-a-checkpoint-may-be-signed-with-ml-dsa-65-ticket-1373-adr-0061) below.

ADR 0040 chains the records of a store, but a hash chain cannot see a log cut at a record boundary, or an older copy of the directory put back: both lose acknowledged writes and open reports no error. A store now also writes a **checkpoint**, the pair of a sequence number and the head hash at that sequence, signed with Ed25519 (ADR 0012). The signing key and the checkpoint file belong to a separate **checkpoint capability**, not to the directory capability, so a copy of the store directory alone cannot be rolled back without detection.

- **Open.** Open reads the checkpoint through the checkpoint capability. The checkpoint's sequence must be at most the store's sequence, and the hash at that sequence must match the chain. A store that is shorter than its checkpoint, or that differs at the checkpoint's sequence, is refused with a store error, never repaired in silence.
- **Required for new stores.** A new store must be created with a checkpoint capability, and every open of it must present one. A store made before this record opens without one and reports "rollback protection off" in `store.describe` and in the authority report, until it is upgraded. No store is ever refused only because it is old.
- **Same record, two small changes.** A store header carries a format version, and open refuses a version it does not know. A batch is one append and one sync, so it is atomic and is the group commit for the single writer. Their details belong to the spec, and both go through the TLA+ model first (ADR 0040).
- **The model comes first.** `formal/tla/StoreLog.tla` gains the checkpoint, and an invariant that an acknowledged write below the checkpoint is never lost, before the engine changes.

## Why

The checkpoint is the only fix that closes rollback, and it needs a witness that the attacker of the directory cannot rewrite. A signature lets a verifier check a checkpoint without holding the store key. `std.ed25519` can verify today but cannot sign and cannot make keys, so the spec must choose where signing lives: in the checkpoint capability on the host side, or in a new signing function in `std.ed25519` that follows the constant-time rules of ADR 0012.

## Options considered

- **A MAC with the store key, kept in the directory.** Rejected: it catches a cut log, but a restore of an older directory restores an older checkpoint with it.
- **Leave the anchor to the caller.** Rejected: the default would stay unprotected, and Oska is secure by default.
- **Required for every store at once.** Rejected: it would break every existing caller of open for one release of benefit, since few stores exist yet.

## Consequences

- `Store.open` and `Store.create` take a checkpoint capability. The authority report lists it as a capability the program holds (ADR 0008).
- Signing is not built yet (see Why), so the checkpoint tickets are blocked on that choice.
- A lost signing key means a store can no longer be opened with protection on. The spec must say how a person replaces it on purpose, which is a widening that needs review.
- The mirror mode, the parity mode that the research note describes, is not part of this decision. It was dropped for now.
- This amends ADR 0040 and does not replace it.

## Amendment: a checkpoint may be signed with ML-DSA-65 (ticket #1373, ADR 0061)

A checkpoint is still a sequence number and a head hash, signed, and the rules above hold. What changes is what may sign it. A store can now be protected by an ML-DSA-65 key (FIPS 204) as well as an Ed25519 key, because an Ed25519 signature is broken by a quantum computer and a checkpoint is meant to stay checkable for as long as the store lives.

- **A second constructor, the first kept.** `CheckpointCapability.new_mldsa(read, dir, pair)` takes an ML-DSA-65 key pair, which it consumes. `CheckpointCapability.new` and `KeyRecovery.new` are unchanged, and `KeyRecovery.new_mldsa` is their ML-DSA form. A store stays on Ed25519 until its owner moves it on purpose.
- **The checkpoint says what signed it.** An ML-DSA checkpoint carries `"alg":"mldsa65"`; an Ed25519 checkpoint carries no `alg`, byte for byte as before, so every old checkpoint verifies as it did. A verifier of one kind refuses the other, so removing `alg` from a checkpoint does not turn it into an Ed25519 one. The signature is deterministic ML-DSA-65 over the same message text, under the context `oska.store.checkpoint.v2`, which keeps it apart from any other use of the key.
- **The marker names the algorithm.** An ML-DSA store's `protected` marker is `oska.store.protected.v2 mldsa65 <public key as hex>`. An Ed25519 key does not open it, and an ML-DSA key does not open an Ed25519 store: each is "another checkpoint key".
- **Signing stays on every commit.** The checkpoint is signed and kept before a `put` or `delete` returns `Ok`, as above, so the guarantee and the TLA+ model are unchanged. ML-DSA-65 signs in about 75 ms natively against about 19 ms for Ed25519, so a single `put` into an ML-DSA store costs about four times as much; a batch is one checkpoint for many records and is not slowed.
- **Moving a store is `replace_key`.** `replace_key(read, dir, key, codec, old, new)` with an Ed25519 `old` and an ML-DSA `new` signs the first ML-DSA checkpoint at the store's head and rewrites the marker, with every check it already makes; `recover_key` does the same for a lost key.
- **Not in this amendment.** The private key is held as secret bytes in the capability and is made into a `PrivateKey65` for each signature, so it is wiped when the signature's key is dropped but not when the capability is. Hedged signing needs a random source that the store does not hold. Provenance attestations are made by GitHub's attestation service and are not signed by Oska's code, so this amendment does not touch them.
- **ML-DSA-87 (#1485).** `CheckpointCapability.new_mldsa87` and `KeyRecovery.new_mldsa87` do the same with an ML-DSA-87 key: `alg` and the marker say `mldsa87`, and the message and context are the same. The `cnsa-2.0` profile needs it. The algorithm policy and `oskac crypto` count only the checkpoint algorithm that a program constructs.
