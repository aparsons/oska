# StoreLog: the crash model of `std.store`

Design note for `std.store` (ADR 0040, spec #842). `StoreLog.tla` is the model, and TLC checks it in the `formal` step of `scripts/check.sh`. ADR 0040 says no store code ships before this model and the file primitives agree. This note lists what the model checks and the order of file operations that the prelude must offer.

## The models

| Model | What it covers | Bound | TLC in the formal step |
| --- | --- | --- | --- |
| `StoreLog` | an append-only log in segments, a snapshot written line by line that lets the log's front be dropped, open in chunks, a signed checkpoint, a batch, history (revisions, retention at snapshot, redaction, the subject keyring with hold and erasure), the store mode (sealed or plain: a plain store holds only `Public` records), a crash or an attacker, open | up to 3 records with labels 0 and 1 and keys 0 and 1 (key 1 is one subject's), a sealed or a plain store (ADR 0055), one snapshot, one crash or one tamper | not yet timed after the merge of the three models (38 s for the history model alone, 5 s for the segment model alone, about 40 s with the mode and the history, 7,278,168 states) |
| `StoreLogAckEarly` | `StoreLog` that acknowledges a write before its sync (broken on purpose) | as `StoreLog` | fails: `AckedSurvive` violated in a 4-state trace |
| `StoreLogRenameFirst` | `StoreLog` that renames the snapshot before syncing its data (broken on purpose) | as `StoreLog` | fails: `TruncateOnlyAfterDurableSnapshot` violated in a 7-state trace; `AckedSurvive` fails too, one crash later |
| `StoreLogSyncEarly` | `StoreLog` that syncs the snapshot's file before its last lines are written (broken on purpose) | as `StoreLog` | fails: `TruncateOnlyAfterWholeSnapshot` violated |
| `StoreLogNoChecksum` | `StoreLog` whose open accepts a torn record (broken on purpose) | as `StoreLog` | fails: `ChainValid` violated in a 3-state trace |
| `StoreLogNoCheckpointCheck` | open does not compare the store with its checkpoint (broken on purpose) | as `StoreLog` | fails: `NoSilentRollback` violated in a 5-state trace |
| `StoreLogCheckpointEarly` | a checkpoint covers a record before its sync (broken on purpose) | as `StoreLog` | fails: `CrashMeetsCheckpoint` violated in a 4-state trace |
| `StoreLogTornBatch` | a batch is two records with no wrapper (broken on purpose) | as `StoreLog` | fails: `NoHalfBatch` violated in a 4-state trace |
| `StoreLogNoVersionCheck` | open accepts a header version it does not know (broken on purpose) | as `StoreLog` | fails: `KnownVersionOnly` violated in a 2-state trace |
| `StoreLogSnapshotRollback` | the same missing checkpoint at a snapshot, shown by its harm: an older copy of the directory that predates the snapshot opens (broken on purpose) | as `StoreLog` | fails: `NoSilentRollback` violated in a 7-state trace |
| `StoreLogEraseKeepsKey` | erasure leaves the keyring entry's key and the capability's copy (broken on purpose) | as `StoreLog` | fails: `ErasedKeyGone` violated in a 3-state trace |
| `StoreLogSilentDrop` | a snapshot drops its last record with no retention, redaction or erasure (broken on purpose) | as `StoreLog` | fails: `AckedSurvive` violated in a 9-state trace |
| `StoreLogNoSnapshotCheckpoint` | a snapshot that drops versions is renamed before the checkpoint covers it (broken on purpose) | as `StoreLog` | fails: `RetentionBelowCheckpoint` violated in a 7-state trace |
| `StoreLogPlainConfidential` | a plaintext store takes a put above `Public` (broken on purpose) | as `StoreLog` | fails: `PlainPublicOnly` violated |
| `StoreLogPlainForgedLabel` | open accepts a raised label in a plaintext file (broken on purpose) | as `StoreLog` | fails: `PlainPublicOnly` violated |

The broken models follow the rule in `docs/agents/formal.md`: a `.cfg` that starts with `\* expect-violation: NAME` passes the step only when TLC finds `NAME` violated.

## Properties

| Property | Kind | Says |
| --- | --- | --- |
| `AckedSurvive` | invariant | a write that was acknowledged is in what open finds after a crash |
| `RecoveryIsPrefix` | invariant | what open finds is the first records of what was written, unchanged |
| `ChainValid` | invariant | every record that open takes has a valid checksum and chain link |
| `NoLabelDowngrade` | invariant | no record comes back with a lower label than it was written with |
| `TruncateOnlyAfterDurableSnapshot` | invariant | the log's front is dropped only after a durable, intact snapshot covers it |
| `TruncateOnlyAfterWholeSnapshot` | invariant | the log's front is dropped only when every line of the many-line snapshot is durable |
| `ClosedSegmentsDurable` | invariant | a closed segment is durable: sealing a segment syncs it first |
| `CrashMeetsCheckpoint` | invariant | a crash never leaves a store shorter than its checkpoint, so open never refuses a store that only crashed |
| `NoSilentRollback` | invariant | a store that an attacker cut or rolled back, and that open did not refuse, holds every record up to the checkpoint and up to a snapshot that was renamed into place, unchanged |
| `AckedBelowCheckpoint` | invariant | an acknowledged write at or below the checkpoint or a renamed snapshot comes back unchanged after a crash or an unrefused tamper |
| `KnownVersionOnly` | invariant | a store whose header holds an unknown format version is refused |
| `PlainPublicOnly` | invariant | a plaintext store (Authenticated or Plain, ADR 0055) never holds a record above `Public`, written or opened: a put of a higher label writes nothing, and an edited label in the file is read as corrupt |
| `NoHalfBatch` | invariant | a crash never leaves half a batch |
| `RevisionsKept` | invariant | the revision of each key (the sequence of its last write) is the same after open as among the acknowledged writes, so retention never changes it |
| `RetentionBelowCheckpoint` | invariant | a version that a snapshot dropped lies at or below the checkpoint, which the snapshot wrote first |
| `ErasedKeyGone` | invariant | an erased subject's key is in neither the keyring nor the erasure capability's state |
| `HeldKept` | invariant | a held subject keeps its keyring entry and the capability's copy, and a snapshot in progress drops none of its versions |

`AckedSurvive`, `RecoveryIsPrefix`, `NoSilentRollback` and `AckedBelowCheckpoint` read a record as unchanged unless retention, a redaction or an erasure explicitly removed it; the removed version stays in place with its key and label and its body gone. So no acknowledged write is lost except by an explicit retention or erasure.

The crash invariant of spec #1045, a crash at any step leaves a store that opens with every acknowledged write, is `AckedSurvive`. It now covers the many-line snapshot (`SnapLine`, `SyncSnap` after the last line), open in chunks of two records (`ChunkScan`, the chain carried across chunks) and `CloseSegment`, and every other invariant holds with them.

## The checkpoint, the batch and the format version (ADR 0053, spec #1044)

- **Checkpoint.** `WriteCheckpoint` signs the durable sequence and keeps it outside the directory. The order is: append, sync the log, write the checkpoint, acknowledge. The checkpoint never covers a record that no sync made durable (`CheckpointAfterSync`); otherwise a crash could leave a store shorter than its checkpoint and open would refuse a store that only crashed (`StoreLogCheckpointEarly`). The checkpoint file itself is replaced atomically and durably through the checkpoint capability (a temporary file, a sync, a rename and a directory sync, as for the snapshot), and the model assumes a crash does not tear it. Tampering with it (a bit flip, an older valid one, deletion) is the attack tests' job: the signature and the sequence check refuse them.
- **The window.** A write that was appended and synced but whose checkpoint was not yet written is not covered by the checkpoint, so a rollback of just that write is not seen. The guide states this window (ticket #1084).
- **Tamper.** `Tamper` is an attacker on the directory alone: a log cut at a record boundary, or an older copy of the directory put back, both leave a valid chain of the first k records. The model treats a record's identity as its hash, so a copy that forks from the chain is not modelled: a fork differs at its sequence, and the engine compares the head hash there (attack tests).
- **History (ADRs 0056, 0057).** A record has a key, and its revision is its key's last sequence. Key 1 holds one subject's records. A snapshot chooses to keep the last k versions of each key (k from 1 to all) (`Superseded`); the held subject is exempt. `Rename` adds the dropped versions to `dropped` and, with `SnapCheckpoint`, waits until the checkpoint covers the snapshot: `StoreLogNoSnapshotCheckpoint` drops that wait and a dropped version lies above the checkpoint (`RetentionBelowCheckpoint`). The existing checkpoint properties still hold after a snapshot that keeps history, and an attacker's older copy may predate or follow the drops. `Hold`, `Release`, `Erase` and `Redact` wait while a snapshot is between its first write and its truncation (the writer's lock). `Erase` removes the entry's wrapped key and the capability's copy in one step (a crash between the two steps of ADR 0057 leaves the key unreadable all the same), marks every version of the subject in `erased`, and a held subject cannot be erased (`StoreLogEraseKeepsKey` keeps the key). Each explicit removal, retention (`dropped`), redaction (`redacted`) and erasure (`erased`), puts the version in a marker set when it happens; `Same` accepts a record with its body gone only for a marked version, so a drop with no cause fails `AckedSurvive` (`StoreLogSilentDrop`). `SnapTmp` chooses how many versions of a key to keep, 1 up to all (`Superseded`). A snapshot renamed with no checkpoint over it lets an older copy open: `StoreLogSnapshotRollback` (`NoSilentRollback` fails) and `StoreLogNoSnapshotCheckpoint` (`RetentionBelowCheckpoint` fails). Redaction is modelled as the action of a program that holds the erasure capability: the model keeps state for the capability's copy of a subject's key, not for the authority to call it, and the checker enforces who holds the capability. Retention by the last M sequence numbers and a rule per classification are not modelled: each only chooses which superseded versions a snapshot drops, as the keep-last-k choice does, and never drops a key's current version, so the properties they need (below the checkpoint, held subject exempt, revisions kept) do not depend on which versions go. A class rule also needs the label join of ADR 0056, which this model does not carry beyond `NoLabelDowngrade`. Not modelled: the log record that names a keyring change, rotation of the wrapping key, and the body bytes (a version's body is gone or not).
- **Store mode and the plaintext line (ADR 0055, spec #1072).** `mode` is `"sealed"` or `"plain"`, fixed at create; an Authenticated store has the same line as a Plain one for what a record may be, so one value stands for both. A plaintext store holds only `Public` records. `MayPut` (with `GuardPublic`) refuses a put or a batch above `Public`, so nothing is written (`StoreLogPlainConfidential` drops the guard and `PlainPublicOnly` fails). The file is in the clear, so `Tamper` may also edit the label of one record, and open reads a label above `Public` in a plaintext store as corrupt (`CheckPlainLabel`; `StoreLogPlainForgedLabel` drops the check). The mode composes with history: the history actions do not look at it except `AddSubject`, which needs a sealed store (a subject's key wraps a sealed body, `S0020`), and a version that retention, redaction or an erasure removed keeps its label like any other, so the plaintext line holds for a snapshot that holds history (format 6) and for an older copy of the directory. The segment actions (closing a segment, the many-line snapshot, open in chunks) do not look at the mode either: a plaintext store rolls into segments and writes the same sealed snapshot. `merge` and the read on demand with hint files are Sealed only in the engine (`S0033` in another mode) and are not in this model. A snapshot is sealed under the store key in every mode; the engine checks every label in it (records, kept versions, redaction marks, held records) against the plaintext line when it adopts it.
- **Batch.** A batch is one append and one sync. As one record in the chain it has one checksum, so a crash tears it whole or keeps it whole. `StoreLogTornBatch` writes it as two records instead, and a crash that keeps the first violates `NoHalfBatch`: that is how a crash tears a batch, and why the design is one record.
- **Format version.** The header's version is read at open. An unknown one is refused (`CheckVersion`), and a store made before the version existed has a header the engine reads as the first version.

## What the crash may do

- Of the log file, the records that a sync made durable stay. Of the records after them, any first few stay, and the last of those may be torn (it has no valid checksum). Records reach the disk in order, so a record never stays while an earlier one is lost. A real file system does not promise that. The chain check makes it harmless: open stops at the first record that does not continue the chain.
- A snapshot whose data no sync made durable may be torn.
- A rename that no directory sync made durable may or may not have happened.
- Not modelled: a file edited on purpose. That is the attack tests' job (spec #842, ticket "Tamper and crash attack tests").
- Assumed, and not modelled: dropping the log's front (`Truncate`) is atomic and durable. The log is a sequence of files, and the engine removes an old one and syncs the directory. The ticket that builds the engine either keeps this true or extends the model first. `Store.snapshot` (#851) keeps it true without a sequence of files: it drops the front by replacing `log` with its last record through a temporary file, `rename` and a directory sync, which the file API makes atomic and, after the sync, durable. The last record stays so that a deleted snapshot shows as a log that starts after record 1. What the file API does not promise is that `remove_file` or `rename` is durable before the directory sync; the engine syncs the directory after each, and `CrashHost` tests it at every boundary.

## The attack tests (`store_attacks`, #853)

`crates/oska-run/tests/store_attacks.rs` edits the files of a store (no key) and crashes it. Each tamper case is rejected on open with its own message, and one crash sweep over `put`, `delete` and `snapshot` recovers to a prefix of the acknowledged writes at every boundary. For each protection the store's source was broken by hand, the test run, and the source restored:

| Protection | Mutation | Test that failed |
| --- | --- | --- |
| record hash | `hash(body)` check removed | flipped byte |
| hash chain link | `prev` check removed | record spliced from another history |
| sequence number | `seq` check removed | dropped record, swapped pair |
| seal authentication | a record that does not open is taken as a no-op | wrong key, lowered label |
| key in the seal | `derive` ignores the store key | wrong key |
| label in the seal's authenticated data | label cut out of the data | lowered label |
| snapshot link | snapshot's `head` check removed | snapshot from another history |
| snapshot hash | snapshot hash check removed | damaged snapshot |
| log starts after the snapshot | `first > ends` check removed | old snapshot put back |
| fsync before acknowledging | `sync` in `commit` removed | crash sweep |
| data sync before rename | temporary snapshot's `sync` removed | crash sweep |
| snapshot durable before trim | trim moved before the snapshot | crash sweep |
| log rewrite's data sync | `sync` in `rewrite` removed | crash sweep |
| log cut back to its whole lines | `sync` in `rewrite_prefix` removed | `a_crash_while_recovering_from_a_torn_log_still_recovers_to_the_prefix` (`store_log`), a sweep of crashes in the recovery of a torn log; checked by hand, as the rows above, with a log under one read chunk (a sweep over a torn log longer than a chunk is not written: it would take the interpreter minutes) |

Not caught: removing only the directory `sync` after the snapshot's rename. The trim's directory sync then covers both renames, and `CrashHost` keeps unsynced name changes in order (see below), so no crash shows the trim without the snapshot. A real file system may reorder them; the engine keeps the sync.

## Segments

The log is a sequence of segment files. To close the active one, the engine syncs it and starts a new file (`CloseSegment`), so a closed segment never loses a record to a crash (`ClosedSegmentsDurable`). Dropping the log's front still removes whole closed segments, as the assumption above says.

The checkpoint across segments (ADR 0054, ticket #1095) needs no new variable. A cut at a segment boundary and a missing last segment leave the first `k` records, which `Tamper` already models for every `k` (a cut at a boundary is one of them), and `CheckCheckpoint` refuses it when `k < cpSeq` (`StoreLogNoCheckpointCheck` shows that it must). The engine signs the checkpoint on every commit, so it covers the last record of a segment when the segment closes. A missing middle segment breaks the chain, so open stops at the hole or refuses; the engine refuses it with a typed error. A snapshot's removal of closed segments (`Truncate`, assumed atomic and durable above) is done oldest first with a directory sync after each file, so a crash leaves a run of the newest segments and never a missing middle one; the engine relies on that order, and `CrashHost` keeps unsynced name changes in order. The model was not changed for this ticket, and TLC was not run here (it is not installed in this environment).

## Merge (ticket #1097)

`Store.merge` writes `merge.tmp`, syncs it, renames it over the first closed segment, syncs the directory, and removes the other inputs oldest first with a directory sync after each. The merge is **not modelled**. `StoreLog.tla` was not changed for it and TLC was not run (it is not installed here). The file operations are the snapshot's order (tmp, sync, rename, directory sync, removals), which resembles the model's `SnapTmp`, `SyncSnap`, `Rename`, `SyncDir` and `Truncate`, but the model has no key and so no liveness and cannot say which records a merge drops, and nothing in it is a merge or a skip line. A model change is a known gap (follow-up #1186). The engine's crash sweeps (`crates/oska-run/tests/store_segment_merge.rs`, unprotected and protected) stand in, and not TLC, for: a crash at any step opens with every live record; the chain checks through a skip line; no merged block holds two labels. After the rename a crash leaves inputs that the output holds whole, which open checks, does not read, and a writer removes.

## The operation order the file API must offer

The prelude needs these confined capability methods (ADR 0008), each on the interpreter and every native backend (ADR 0014), and the engine must call them in this order.

1. **Write a record.** `append` the sealed record to the log file (`FileWrite`).
2. **Acknowledge.** `sync` the log file first. Only after it returns may the store say the write is done. `AckAfterSync` is this rule; without it a crash loses an acknowledged write.
3. **Snapshot**, all five steps in this order:
   1. Write the snapshot to a temporary file in the same directory, as many lines, one per record. It covers only records that step 2 made durable.
   2. `sync` the temporary file's data, after its last line. `SyncAfterLines` is this rule; without it the rename and the drop of the log's front can rest on a file that is not whole.
   3. `rename` it over the snapshot's name (atomic). `SyncSnapshotFirst` is the rule that this comes after step 3.2: otherwise a crash leaves the new name with torn data.
   4. `sync` the directory, so the rename is durable.
   5. Only then remove the log's front.
4. **Open**: read the snapshot if its checksum holds, then read the log from the record after it, in chunks that carry the chain from one to the next, and stop at the first record whose checksum or chain link fails. `VerifyChecksum` is this rule. The engine's read chunk (see the glossary) is 32 KiB of whole lines rather than two records (`CHUNK` in `store.osk`; `Chunk` in the model); it carries the chain and the next sequence number from one chunk to the next in the same way, and a line that fails its check ends the read with its typed error, as a chunk that ends early ends `ChunkScan` (ticket #1089).

So the primitives are: `append`, file `sync`, `rename` inside one capability, directory `sync`, `remove_file`, and the exclusive lock that gives one writer. `append`, `rename` and `remove_file` are ticket #679; file `sync` and directory `sync` are #845; the lock is `DirWrite.with_lock(f)` (#846): scoped, because Oska has no destructors, it holds `.oska-lock` in the directory for the length of `f`, and a second lock fails with `L0001`.

### Which method is which step

| Step of the order | Method | Ticket |
| --- | --- | --- |
| 1 Write a record | `FileWrite.append(text)` | #679 |
| 2 Acknowledge: `sync` the log | `FileWrite.sync()` | #845 |
| 3.1 Snapshot to a temporary file, a line at a time (`SnapLine`) | `DirWrite.write(path, text)` for the first line, then `FileWrite.append(text)` for each of the others (`std.store` does this, #1088) | existing, #679 |
| 3.2 `sync` the temporary file | `FileWrite.sync()` | #845 |
| 3.3 `rename` over the snapshot's name | `DirWrite.rename(from, to)` | #679 |
| 3.4 `sync` the directory | `DirWrite.sync()` | #845 |
| 3.5 Remove the log's front | `DirWrite.remove_file(path)` | #679 |
| One writer | `DirWrite.with_lock(f)` | #846 |

`FileWrite.sync` on macOS is `F_FULLFSYNC`, so `Ok` means the drive's cache is empty too; the model's "durable" is that. On Windows a directory flush is not documented to make a rename durable (`docs/runtime.md`), so step 3.4 there rests on what NTFS's journal gives.

The model has one writer. The lock capability is what makes that true, and a second writer is out of scope for the first version.

## The crash filesystem (`oska_run::CrashHost`, #847)

`crates/oska-run/src/crash_fs.rs` runs a program on an in-memory filesystem, records each step, and replays the record into every crash the rules below allow. `crates/oska-run/tests/crash_fs.rs` proves it against the models: a write acknowledged after its sync survives every crash; one acknowledged before it (`StoreLogAckEarly`) is lost at some crash; a rename before the directory sync can revert; a rename before the data sync (`StoreLogRenameFirst`) can leave a torn snapshot; a torn last append leaves a prefix.

How it mirrors the model:

- Data: `write` and `append` are cached; a file `sync` makes that file's data durable. A crash keeps any first few unsynced writes and may tear the next one to a prefix (`Tears`: none, half, or every prefix). This is "any first few of the unsynced ones, the last possibly torn".
- Names: a `rename`, `remove_file` or `remove_dir` is visible at once and durable after the sync of each directory it changes. A crash keeps any first few unsynced changes: an unsynced rename may or may not have happened.
- Data and names are chosen independently, so a rename can survive with the file's data not: the torn snapshot of `StoreLogRenameFirst`.
- Acknowledged: stdout is the acknowledgement, and each print is a crash point.

Stricter than the model: a crash is a point between two steps, never inside one `append` (a torn write is the tear choice).

Looser than the model, and than a real disk:

- Unsynced writes reach the disk in program order across all files; a real file system may keep a later write and lose an earlier one. The chain check makes that harmless in the model, and this filesystem does not try it.
- A new file's name and `create_dir` are durable at once (the model has no creation to lose); only its data is not. A creation after an unsynced change of the same name waits for the directory sync.
- Unsynced name changes are kept as a prefix in order, not as any subset. A change across two directories needs both syncs, and blocks later changes until then.
- A torn `write` over an existing file is a prefix of the new bytes; it is never emptied or mixed with the old ones.
- No bit rot or edited file: that is the attack tests' job.

An Oska test program under `oskac test` cannot use it yet: `t.fs` is a `FakeHost` inside `TestHost`, and a crash needs a new prelude seam (a capability to crash and reopen) in the checker, the interpreter and every native backend. It is left to a later ticket.

## Hint files

Hint files (ADR 0054, ticket #1098) need no model step. A hint is a cache that open verifies against the segment it stands for (its size, first record and last record) and ignores when it does not, so the state a store opens to is the one the log gives; no variable, action or invariant mentions it. The writer's order for one (temporary file, sync, rename, directory sync, after the segment is durable) is the snapshot's own. TLC was not run for this ticket (it is not installed in this environment).
