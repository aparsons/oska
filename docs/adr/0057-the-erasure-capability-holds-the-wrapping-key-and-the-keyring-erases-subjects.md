# The erasure capability holds the key that wraps subject keys, outside the store directory, and a legal hold exempts a subject

ADR 0056 lets a Sealed store seal a subject's records under a per-subject key, and defers the erasure capability, the key layout and the legal hold to this record. It builds on ADR 0053, whose checkpoint capability keeps a signing key outside the directory, and on ADR 0040. It amends ADR 0040 and does not replace it. It uses the format version of ADR 0053.

## Decision

- **A separate erasure capability holds the wrapping key.** The **wrapping key** is a random 256-bit key. It is held by the **erasure capability** outside the store directory, in a place the host gives to that capability alone. It is not kept in the directory, not in the checkpoint capability, not in the history capability, and not derived from the store key. A copy of the directory, with or without the store key, therefore holds no way to unwrap a subject key. The erasure capability is a separate line in the authority report (ADR 0008).
- **Keyring layout.** The **keyring** is a file in the directory, `keyring.osk`, beside the log. It has a header with the format version and the store identifier, then one entry per subject: the subject identifier, a key version, the subject key wrapped under the wrapping key with an AEAD (ADR 0012) whose associated data is the store identifier, the subject identifier and the key version, and a state, one of `active`, `held` or `erased`. Subject keys are 256 bits, random, made by the host's random source, and appear only in memory, unwrapped, while a record is sealed or opened. None is written unwrapped or logged. Each body is sealed under its subject key with the sequence number and key in the associated data. The keyring changes through the same write rule as the log: write a new file beside the old one, sync, rename, so a crash leaves one whole keyring.
- **The keyring is covered by the checkpoint.** A record in the log names the keyring change (add, hold, release, erase) with the subject identifier, the actor and a reason code, and the keyring file is hashed into the chain at that record. A keyring that was put back from an older copy then fails the check of ADR 0053, and a destroyed entry cannot come back without detection.
- **Who may erase.** Erasure needs the erasure capability in the program that asks. The capability narrows like other capabilities (ADR 0008), for example to a set of subject identifiers or to one store. Redaction (ADR 0056) needs it too. It is not part of the history capability or of the capability that opened the store, so a program that reads or writes records cannot erase, and a program that erases cannot read the past. A program that holds it is widened, and the authority report says so. Erasure always writes a record with the actor and a reason code.
- **Erasing a subject.** Erasure runs in this order: write the log record that names the erasure, set the entry to `erased` and remove its wrapped key from the keyring, sync both, then ask the erasure capability to drop its own copy of that subject's state. The wrapping key stays, because it wraps other subjects. The subject's records keep their sequence number, key, label, size class and hash, so the chain and the checkpoint verify. They read as a typed `Erased` error, apart from `Redacted`. Erasure is not undone: a second request for the same subject reports it as already erased.
- **Legal hold.** An operator may put a subject on **hold** through the erasure capability. A held subject is exempt from retention at snapshot and from erasure and redaction until the hold is released. A request to erase a held subject fails with a typed `Held` error and changes nothing. A hold and its release are log records with the actor and a reason code, so the chain shows who held and who released. A hold is not a secret and shows in `store.describe` and in the authority report as a count. Release does not erase; erasure is a second, explicit request.
- **A lost wrapping key means lost data, on purpose.** If the wrapping key is lost, every subject sealed under it is unreadable, in the store and in every backup, and nothing can recover it. The store still opens, and the chain and the checkpoint still verify, because they do not depend on bodies. Records that name no subject stay readable. Rotating the wrapping key is a deliberate act of the erasure capability: it unwraps each active and held entry with the old key, wraps it under a new key, and writes the keyring before it drops the old key. A crash in the middle leaves the old keyring whole. Backing up the wrapping key is the operator's choice, and a backup of it is a copy that erasure cannot reach (see the limits below).
- **Sealed stores only.** Subject keys and erasure work only in a Sealed store (#1072). Creating a record with a subject in another mode is a typed error.
- **The model comes first.** `formal/tla/StoreLog.tla` gains the keyring with the states `active`, `held` and `erased`, with these invariants: an erased subject's key is never in the keyring or in the capability's state; a held subject is never erased and never dropped by retention; and an acknowledged write below the checkpoint is lost only by retention or erasure (ADR 0056, ADR 0019).

## Limits of erasure

The guide says these things in the same words, because a reader may believe erasure is stronger than it is.

- **A backup that holds the wrapping key.** Erasure destroys the keyring entry and the capability's copy. A backup that holds both the old keyring and the wrapping key can still unwrap the subject. Erasure is only as strong as the destruction of the wrapping key's copies and of any old keyring that sits beside them. The guide names the copies that exist: the capability's own state, any operator backup of it, and any backup of the directory.
- **A backup of the directory alone is safe.** It holds the ciphertext and a wrapped key and not the wrapping key. That is the design: the key is held outside the directory so a directory backup, copied by someone else, erases when the key is destroyed.
- **Freed blocks.** Oska does not overwrite freed blocks of the disk or of a snapshot. Redaction and retention leave old bytes where they were. Only the destruction of a key erases them.
- **Sealed stores only.** A Plain or Authenticated store holds no encrypted body, so only redaction and retention reach it, and neither removes old bytes from a backup.
- **Metadata stays.** The key, the label, the size class, the sequence number, the time and the actor stay readable after erasure. A key must not name a person if that is not acceptable.
- **Memory and copies the program made.** A program that read a record before erasure may still hold it, and a value it wrote elsewhere is outside the store.
- **The hold is only a rule of the store.** It stops the store's own erasure, not a copy of the wrapping key made by a person with host access.

## Why

Erasure from a backup needs a key that the backup lacks. If the wrapping key sat in the directory, a directory backup would be enough to read every erased subject, and there would be nothing to destroy. Keeping it with a separate capability gives a place to destroy and a line for a reviewer to read, and keeping it apart from the checkpoint capability means that a program that may anchor a store cannot erase one, and the reverse. A per-subject key lets one subject go and leave the rest, and a wrapped keyring lets the keys sit beside the log without being usable from it. Covering the keyring with the checkpoint stops a restored keyring from bringing a subject back. A hold is a state of the entry, so the same rule that gates erasure also gates retention.

## Options considered

- **The wrapping key in the directory, protected by the store key.** Rejected: whoever holds a directory copy and the store key holds every erased subject, so erasure would not reach backups.
- **The wrapping key held by the checkpoint capability.** Rejected: signing and erasing are different authority. A program allowed to anchor a store should not be allowed to destroy data, and a reviewer must see two lines.
- **The wrapping key held by the history capability.** Rejected: it would join reading the past with destroying it (ADR 0056).
- **A key derived from the store key and the subject identifier.** Rejected: destroying nothing would erase, because anyone with the store key could derive it again.
- **One key for all subjects.** Rejected: it erases every subject at once, and a hold on one subject could not be kept.
- **Subject keys stored unwrapped in a separate file.** Rejected: a copy of that file reads every subject, and no capability guards it.
- **No hold; the operator pauses erasure by not calling it.** Rejected: retention at snapshot would still drop held records, and the chain would not show who decided.
- **Overwrite the freed blocks to erase.** Rejected: Oska cannot reach disk blocks or backups, and claiming it would mislead.
- **An erasure that can be undone for a period.** Rejected: an undo needs the key kept, so the data would not be erased.

## Consequences

- `Store.create` and `Store.open` take an optional erasure capability. A Sealed store with no erasure capability can read and write subject records whose keys it has, but cannot erase, hold, release or rotate. A store with no subject needs none.
- The authority report lists the erasure capability as its own line, with the count of held subjects, and says whether the wrapping key is outside the directory.
- The keyring file and the new record kinds (add, hold, release, erase, rotate) change the line format and need the format version of ADR 0053. A store made before this record opens with no keyring and no subject, and is never refused only because it is old.
- A lost wrapping key loses subject data for good, so the guide tells the operator to decide about a backup of it before the first subject is written.
- The interpreter and every native backend give the same behaviour (ADR 0014).
- Per-agent subkeys and the agent tool surface are outside this record (#1074).
- This amends ADR 0040 and does not replace it. It fills in what ADR 0056 deferred.

## Amendment: what the build of spec #1073 changed (2026-12-06)

Adam chose to amend this record to match the code of ticket #1121 and not to change the code. The decisions above stand except for these points.

- **The keyring is not yet covered by the log or the checkpoint.** The text above hashes `keyring.osk` into the chain at each keyring record. The build keeps the keyring outside the log, and the checkpoint of ADR 0053 is not on main yet (#1078). Until it lands, a keyring put back from an older copy, or a deleted entry, is not detected by the chain. The guide says so. Covering the keyring with the chain and the checkpoint stays the target and belongs to the checkpoint work.
- **The capability's state is one file.** The erasure capability keeps the wrapping key and the per-subject salts in `erasure.state`, a file with mode 0600 in the directory the host gives to the capability alone. A lock on that directory stops two programs from using it at once.
- **Key derivation inputs are length-prefixed.** The associated data of the AEAD and the HKDF info carry each field behind its length, so two different tuples never give the same bytes.
- **The error for an erased subject is `SubjectErased` (S0022).** `Erased(seq)` (S0019) is the error for a version that was erased in ticket #1117, and the two stay apart.
- **`NotSealed` (S0020) is reachable only through the subject opt-in until #1072.** No other store mode exists yet.
- **Not built in ticket #1121:** hold and release (#1122), rotation of the wrapping key, and the line in the authority report (#1123).
