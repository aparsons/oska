# A store checkpoint is signed with Ed25519 and kept outside the store directory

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
