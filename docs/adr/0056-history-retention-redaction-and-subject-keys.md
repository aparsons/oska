# Store history is read through its own capability, retention runs at snapshot, a version can be redacted, and subject keys erase a subject

ADR 0040 keeps every write in the log until a snapshot and shows none of it. Spec #1073 exposes it. This record decides four things: how history is read, what a snapshot keeps, how one version is redacted, and how a subject's records are erased from every copy. It amends ADR 0040 and builds on ADR 0053. It needs the format version of ADR 0053, because the line format and the snapshot change.

## Decision

- **A revision is not a format change.** Every key has a **revision**, the sequence number of the write that last changed it. The store keeps it in memory while it replays, and a snapshot keeps each key's last sequence number. `get_rev`, `put_if`, `delete_if` and `changes_since` use it and need no capability beyond the one that reads or writes the key.
- **History needs its own capability.** `history(key)`, `get_at(seq)`, `diff` and `restore` need a **history capability**, which is separate from the capability that opened the store. A program that can read the current record cannot read the past. It appears in the authority report as its own line and narrows like other capabilities (ADR 0008), for example to a key prefix. `restore` also needs the capability that writes the key.
- **A delete is a version.** `delete` writes a tombstone and keeps earlier versions. The guide names three different things: a tombstone, a soft delete in the schema, and an erasure.
- **Labels join across versions.** A version's label as read is the join of its own label and the labels of every later version of the same key, a tombstone included. The classification is the highest, and the trust flag is untrusted if any of them is untrusted (ADR 0006, ADR 0029). The result is also joined with the classification of the capability, as ADR 0040 says for any read. The join is computed when the version is read and is never stored, so it follows later writes. A downgrade therefore never shows older data below its class. `restore` writes the old value with the joined label and never lowers it. `history` and `diff` output carry the joined label of each item, and both are bounded by a limit and a cursor.
- **Retention is chosen when the store is created and applied at snapshot.** The policy is one of: keep only the current version (the default), keep the last k versions per key, keep the last M sequence numbers, or a rule per classification. It is shown in `store.describe`. A snapshot is the only place where versions are dropped. A store with no history capability and the default policy behaves as it did under ADR 0040.
- **The checkpoint is written first at a snapshot.** A snapshot at sequence S does these steps in order: write the snapshot beside the old files, including the head hash at S; write the signed checkpoint (S, head hash at S) through the checkpoint capability (ADR 0053); only then rename the snapshot into place and drop the front of the log. A crash before the checkpoint leaves the old files, and a crash after it leaves a checkpoint that the old log also satisfies. Open checks the checkpoint against the snapshot's recorded head hash at S and against the chain after S, so a snapshot that dropped versions still passes. Dropping is thereby explicit: an acknowledged write below the checkpoint is lost only by retention or erasure, never by a cut log.
- **A redacted version keeps the chain.** The record hash commits to the hash of the body, not to the body. Redaction replaces one version's body with its body hash and marks the line **redacted**, so every record hash, the chain and the checkpoint still verify. A redacted version keeps its sequence number, key, label and size class, and reads as a typed `Redacted` error. Redaction is itself a record in the log, with the actor and a reason code, so the chain shows that it happened. Redaction needs the erasure capability (ADR 0057). Redaction rewrites the file at the next snapshot, so it does not remove the old bytes from a backup that was taken earlier.
- **Subject keys erase a subject.** In a Sealed store, a record may name a **subject**. Its body is sealed under a random per-subject key, and that key is held in a keyring wrapped under a key that only the erasure capability holds. Destroying the wrapped entry and the capability's copy makes the subject's records unreadable in the store and in every backup, because the backup has the ciphertext and not the wrapping key. The label, the key and the hash stay, so the chain and the checkpoint verify. Subject keys work only in Sealed stores, because the other modes of #1072 have no body encryption. The key layout, the erasure capability and the legal hold belong to ADR 0057.
- **The model comes first.** `formal/tla/StoreLog.tla` gains revisions, retention at snapshot, the checkpoint-at-snapshot rule, redaction and the keyring, with the invariant: an acknowledged write below the checkpoint is never lost except by an explicit retention or erasure (ADR 0019, ADR 0053).

## Why

History retains what a `delete` was meant to remove, so each way of reading it or keeping it must be visible and narrow. A separate capability keeps reading the current record from giving the past. The label join keeps a later, higher label from being bypassed by reading an older version. Dropping versions only at a snapshot reuses the point where the log's front is already dropped, so one rule (checkpoint first) protects both rollback and retention. A chain over body hashes lets a body be erased without breaking every later hash. Overwriting a file cannot erase a backup, and freed blocks are not overwritten, so only a key that the backup lacks erases it; that is why subject keys exist beside redaction.

## Options considered

- **History through the store's own capability.** Rejected: any reader of the current record would read the past, and a narrowed read capability could not be told apart from a narrowed history capability.
- **Store each version's label as written, with no join.** Rejected: after a later write at a higher class, an old version would reveal data below its class.
- **A separate history file or copy-on-write versions.** Rejected: a second file needs its own chain and checkpoint. The log already holds the versions.
- **Keep all history forever.** Rejected: a store would keep history by accident. The default keeps only the current version.
- **Retention at write time, or in a background job.** Rejected: the model has one point where the log changes shape, the snapshot, and a background job adds a second.
- **Redaction by rewriting the log in place.** Rejected: it breaks the chain from that record on and the checkpoint with it.
- **Redaction and retention alone as the erasure.** Rejected: both leave old ciphertext in backups and in freed blocks.
- **One key for all records, destroyed to erase.** Rejected: it erases every subject at once.
- **Erasure in a Plain or Authenticated store.** Rejected for now: no body is encrypted there, so no key can erase it (#1072).
- **The erasure capability inside the history capability.** Rejected: reading the past and destroying data are different authority, and a reviewer must see them as separate lines (ADR 0057).

## Consequences

- The format version of ADR 0053 goes up. A store made before this record opens with the default policy and no history, and is never refused only because it is old.
- A lost wrapping key loses the subjects' data on purpose, and the guide says so. Erasure is only as strong as the destruction of that key and the list of copies that held it.
- Freed blocks are not overwritten. The guide says that retention and redaction do not remove old bytes from disks or backups, and that only subject keys do.
- A snapshot with retention writes the checkpoint before it drops anything, so a snapshot needs the checkpoint capability. A store with rollback protection off (ADR 0053) snapshots as before.
- The history capability and the erasure capability are new authority, appear in the authority report and widen a program that holds them (ADR 0008).
- The interpreter and every native backend give the same behaviour (ADR 0014).
- Schema versions are a separate decision in the spec and need no record here. Where they change the line format, they use the same format version.
- This amends ADR 0040 and does not replace it.

## Amendment: what the build of spec #1073 changed (2026-12-06)

Adam chose to amend this record to match the code of ticket #1120 and not to change the code. The decisions above stand except for these points.

- **Redaction does not rewrite the version's line.** A line's hash covers its sealed text and the next record links to that hash, so the text above could not be done without breaking the chain from that record on. `redact` instead appends a `redact` record with the actor and a reason code, then takes a snapshot itself. The snapshot leaves the body out of `log` and `snapshot`, and keeps a mark for the redacted version so `redactions()`, the `redacted` count of `verify` and the `Redacted` error (S0017) survive. Each mark stays in every later snapshot, so marks grow by one per redaction.
- **Redaction refuses some targets.** The current version of a key, a tombstone and a version that is already redacted give `NotRedactable` (S0023). Replay applies the same rules and refuses a redaction record that breaks them.
- **The line format does not change, so the format version stays 2.** The new `redact` operation and the snapshot's `redactions` member are optional. A build that does not know them refuses the store with S0004 and does not misread it.
- **A cut log can hide a redaction until the checkpoint exists.** A log cut at a line break that removes the redaction record shows the version again until the next snapshot. The checkpoint of ADR 0053 (#1078) closes this. The guide says so.
- **An actor is required.** `redact` refuses to run without one.
- **A delete is not yet a revision.** A deleted key reads revision 0, and not the sequence number of the tombstone. This stays open as a follow-up.
- **Not built yet:** retention at snapshot (#1118) and the line in the authority report (#1119).
