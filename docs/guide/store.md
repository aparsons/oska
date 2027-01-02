# Typed records on disk: std.store

`std.store` is an embedded store of typed records, written in Oska. A program opens a directory as a store, puts records in it, reads them back, and asks for the records that match a query. There is no SQL, no query text, no server and no network. The decision is in [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md).

The [inventory example](examples/store_inventory.md) is a whole program. This page explains its calls and says what the store does not do.

## Delete, soft delete, erasure

Three things are easy to confuse. Read this before you promise anyone that data is gone.

| | What it is | What it does | What it does not do |
| --- | --- | --- | --- |
| **Tombstone** | The version that `delete` writes. | Hides the key from reads, and `changes_since` lists it as a deleted change. `history` shows it until the next snapshot. | It removes no bytes. The earlier versions stay in the log until a snapshot drops them, and in every copy of the store. |
| **Soft delete** | A field in your own record, such as `deleted: true`. | Whatever your program reads it to mean. | To the store it is a normal write. The record, and every older version of it, stays. |
| **Erasure** | `erase(erasure, subject, reason)`: the store destroys a subject's key. | The subject's records, in the store and in every copy of it, can no longer be opened, because nothing holds the key that opens them. | It does not reach a copy of the capability's directory made before the erasure, a program's memory, or freed blocks, and the metadata of the records stays. See [What erasure can and cannot do](#what-erasure-can-and-cannot-do). |

Redaction (`redact`) is a fourth, smaller thing: it takes the body of one older version out of the files, and nothing else. Retention is the rule that says which older versions a snapshot keeps; the default keeps only the current version of each live key. A legal hold makes a subject exempt from both erasure and retention until it is released.

Which tool do I want?

| You want to | Use | Needs |
| --- | --- | --- |
| Remove a key from reads | `delete` | The store |
| Mark a record as hidden in your own schema | A field of your record | Nothing |
| Look at what changed, or at the past | `changes_since`, `history`, `get_at`, `diff` | `history` needs the history capability |
| Put an old version back | `restore_if` (or `restore`) | The history capability and the open store |
| Take the body out of one older version, and keep the rest | `redact` | The erasure capability, a named actor |
| Make one person's data unreadable everywhere | `put_subject` when you write it, `erase` later | The erasure capability, a sealed store, a named actor |
| Keep old versions for longer, or not at all | A retention policy, chosen when the store is created | `open_retaining` |
| Stop an erasure or redaction while a case is open | `hold`, then `release` | The erasure capability, a named actor |
| Prove nothing was cut off the end of the log | A signed checkpoint | The checkpoint capability |

Tests: `crates/oska-run/tests/store_history.rs::versions_come_newest_first_with_revision_operation_actor_and_a_delete_is_one`, `store_changes.rs::a_key_is_listed_once_at_its_last_change_and_a_delete_is_a_change`, `store_retention.rs::the_default_keeps_only_the_current_version_as_today`, `store_redaction.rs::a_redacted_version_is_unreadable_and_the_chain_verifies`, `store_erase.rs::after_erase_the_subjects_records_are_unreadable_in_every_copy` and `store_erase.rs::a_held_subject_cannot_be_erased_or_redacted_and_nothing_changes`.

## What a store is

A store is one directory. It holds these files:

| File | Holds |
| --- | --- |
| `log`, `log.<n>` | The records, one line each, in the order they were written: one file `log`, or a run of segments (see [segments](#segments)). |
| `hint.<n>` | A cache beside a closed segment, for stores opened on demand (see [hint files](#hint-files)). |
| `snapshot` | The live records at one point, if the program took a snapshot: one line for each live record, and a first line that counts them. |
| `.oska-lock` | The lock of the one writer. It stays in the directory, so skip it when you list a store. |

Each record is sealed on its own with ChaCha20-Poly1305. The key for each record comes from the store key and the record's sequence number (HKDF-SHA-256). HKDF's extract step depends only on the store key, so an open does it once and a write or a replayed record only does the expand step. The result lives as long as the open store and no longer. Each line of a snapshot gets its own key and nonce from its line number, as a record does from its sequence number. The key and the value of a record are inside the seal. The header of a record is not. It shows the sequence number, the hash of the previous line, and the record's label.

The log is a hash chain. Each line holds the hash of the line before it. A changed, removed or reordered record breaks the chain. The hashes and links can be checked without the store key; the seal of each record, and a merged log's skip lines (which are sealed), need it, and `store.verify` checks them.

A store has one writer at a time and any number of readers. A writer takes the lock in `store.open`. A reader takes no lock.

## The store key

The store key is a `Secret<Bytes>`. You give it to `store.open` and `store.read`. The store never writes it. The checker does not let a program print it or compare it. See [secrets](secrets.md).

A real program takes the key from its environment:

```oska fragment
fn open_key(env: Env) -> Secret<Bytes> {
    env.secret("INVENTORY_KEY").to_bytes()
}
```

A wrong key is an error when the store opens (`StoreError.WrongKey`, code `S0003`). The store shows no partial data. A store has no key rotation and no key made from a password.

The module has one audit site. It is the place where a sealed or opened secret becomes the bytes of the file. The key itself goes only to HKDF.

## Open a store

A record type is a struct. A `Codec` says how a record becomes a `json.Value` and how it comes back. `from_value` gives `None` for JSON that it does not accept. The store then refuses to open (`StoreError.Content`, code `S0004`).

`store.open(read, dir, key, codec, cp, body)` takes a read capability and a write capability for the same directory, and a `store.CheckpointCapability` `cp`. It takes the lock and calls `body` with a `store.Store<T>`. It gives `Ok` of what `body` returns. It releases the lock when `body` returns. `store.read_protected(read, key, codec, cp)` opens a store for reading only and checks it against its checkpoint.

The checkpoint is a signed note of how many records the store has. It lives in a directory of its own, not in the store directory, so a copy of the store directory alone cannot be cut back to an older state unseen. `store.CheckpointCapability.new(read, dir, key)` takes a read and a write capability for that other directory and an `ed25519.SigningKey`. A new store needs one. The checkpoint may trail the log by one record, because a crash can land between the log sync and the checkpoint write, so a store rolled back by exactly one acknowledged write is not seen; two or more is `S0010`. The marker that says a store is protected sits in the store directory: whoever can delete it makes `store.open_unprotected` and `store.read` open the store with no check, and `describe` then reports `rollback_protection` as `false`. A program that must not accept that opens with `store.open` or `store.read_protected`, which refuse a store with no marker. A store made before checkpoints has none: open it with `store.open_unprotected` and read it with `store.read`. `describe` says `rollback_protection` is `false` for it.

To give such a store a checkpoint, call `store.upgrade(read, dir, key, codec, cp)`. It checks every record of the log as an open does (read on demand, so a store larger than memory is handled, and with no hint files, so the interior of a segment is read), signs a checkpoint at the last record and then writes the marker, so a crash half way leaves an older store that can be upgraded again. After it, `store.open` and `store.read_protected` refuse a log that was cut back. `upgrade` refuses a store that already has a checkpoint and a directory with no store (`S0010`). If a checkpoint is already in the checkpoint directory, it must match the store: someone who cuts the log and deletes the marker cannot have the cut log signed over. A store that has a checkpoint, opened with `store.open_unprotected` or read with `store.read`, is an error (`S0010`), not a downgrade.

`oskac check` lists the checkpoint capability as its own line, `CheckpointCapability (cp)`, for a function that holds one, beside the attenuation of the directories it was built from. A function that gains one is a widening against an authority baseline (`oskac check --baseline`).

### Signing a checkpoint with ML-DSA

A checkpoint can be signed with ML-DSA (FIPS 204), which a quantum computer does not break, instead of Ed25519. There is one constructor for each kind of key:

| Key | Checkpoint capability | Recovery capability | Checkpoint's `alg` |
| --- | --- | --- | --- |
| Ed25519 | `CheckpointCapability.new(read, dir, key)` | `KeyRecovery.new(read, public)` | none |
| ML-DSA-65 | `CheckpointCapability.new_mldsa(read, dir, pair)` | `KeyRecovery.new_mldsa(read, public)` | `mldsa65` |
| ML-DSA-87 | `CheckpointCapability.new_mldsa87(read, dir, pair)` | `KeyRecovery.new_mldsa87(read, public)` | `mldsa87` |

The ML-DSA constructors consume the `mldsa.KeyPair65` or `mldsa.KeyPair87`. The marker of an ML-DSA store is `oska.store.protected.v2 <alg> <public key>`, and a key of one kind does not open a store of another (`S0010`, "the store belongs to another checkpoint key"). To move a store, call `store.replace_key(read, dir, key, codec, old, new)` with the capability that protects it as `old`.

Use ML-DSA-87 under the [`cnsa-2.0` algorithm policy](post-quantum.md#choosing-what-a-program-may-use-crypto-policy), which refuses ML-DSA-65. The policy and `oskac crypto` count only the algorithm of the checkpoint capabilities and recovery capabilities a program makes. So a program that moves a store from ML-DSA-65 to ML-DSA-87 reaches both, and has to be built under `default` or `compat`.

The checkpoint is still signed before each `put` returns, so the guarantee is the same, but ML-DSA-65 signs in about 75 ms natively (Ed25519 about 19 ms): a single `put` into an ML-DSA-65 store costs about four times as much (ML-DSA-87 signatures are larger and not timed here), and a `store.batch` is one checkpoint for many records. On the interpreter a signature takes seconds, so test such a store natively, or with few writes. See the amendment to [ADR 0053](../adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md).


A checkpoint key is replaced on purpose, never by accident. `store.replace_key(read, dir, key, codec, old, new)` needs the old capability: `old` is the `CheckpointCapability` the store is protected by, so the caller holds the old checkpoint key and read access to the old checkpoint directory. The marker must name that key, and the checkpoint must verify and match the log, as an open checks them.

The call signs a checkpoint at the last record with the key of `new`, kept in the directory `new` reaches, and names the new key in the marker. After it, `store.open` and `store.read_protected` with `old` are refused (`S0010`, "the store belongs to another checkpoint key"). A crash half way leaves a store that the same call, run again, finishes.

When the old checkpoint key is lost, its public half is still named in the marker. A `store.KeyRecovery.new(read, public)` for the directory that holds the checkpoint and that public key lets `store.recover_key(read, dir, key, codec, lost, new)` do the same. It checks the checkpoint against the public key and the log, so a store that was rolled back is still refused, and a stranger who holds neither the old capability nor a recovery capability for it cannot move the store to a key of its own.

Recovery shows in the authority report as its own line, `KeyRecovery (lost)`, and a function that gains one is a widening. The public key is readable from the marker in the store directory, so anyone who can read the store can build a `KeyRecovery`: guard it with the authority report and give it only to the person who runs a recovery, never to a program that only keeps a store. Both calls need a `CheckpointCapability` for the new key, so review a new one in the authority report as you review a new key.

Without the old capability, the recovery capability, or the checkpoint (a lost checkpoint cannot be checked), the store cannot be opened with protection on.

```oska
use std.ed25519
use std.json
use std.store

struct Note { text: Untrusted<String>, pinned: Bool }

fn to_value(note: Note) -> json.Value {
    json.Value.Object([
        json.Member(key: "text", value: json.Value.Text(note.text)),
        json.Member(key: "pinned", value: json.Value.Bool(note.pinned)),
    ])
}

fn from_value(value: json.Value) -> Option<Note> {
    let text = value.text("text")?
    let pinned = value.bool("pinned")?
    Some(Note(text: text, pinned: pinned))
}

fn main(io: Stdout, fs: Fs, env: Env) -> Result<(), IoError> {
    let read = fs.read_only().restrict_to("notes")
    let dir = fs.write_only().restrict_to("notes")
    let key = env.secret("NOTES_KEY").to_bytes()
    let codec = store.Codec.new(to_value, from_value)
    let signer = ed25519.SigningKey.from_seed(env.secret("NOTES_SIGNING_SEED").to_bytes())
    match signer {
        Some(signing) => {
            let cp_read = fs.read_only().restrict_to("notes-checkpoint")
            let cp_dir = fs.write_only().restrict_to("notes-checkpoint")
            let cp = store.CheckpointCapability.new(cp_read, cp_dir, signing)
            let opened = store.open(read, dir, key, codec, cp, |s: store.Store<Note>| {
                var notes = s
                let _ = notes.put("first", Note(text: "buy milk", pinned: false))
                notes.len()
            })
            match opened {
                Ok(n) => io.println("{n} notes")?
                Err(e) => io.println(e.message())?
            }
        }
        None => io.println("the signing seed is not 32 bytes")?
    }
    Ok(())
}
```

Both directories must exist. `store.read` on a directory with no `log` file gives an empty store.

Inside `body`, a `Store<T>` has these methods:

- `put(key, value)` writes a record and replaces the record under `key`, if there is one.
- `get(key)` gives the record under `key`, or `None`.
- `delete(key)` removes the record under `key`.
- `len()` counts the live records.
- `try_get(key)` is `get` that can say why a read failed. See [stores larger than memory](#stores-larger-than-memory).
- `scan(query, budget)` gives the records that match a query. See [queries](#queries-and-scan-budgets).
- `get_rev(key)` gives a key's revision, and `put_if` and `delete_if` write only at a revision. See [revisions](#revisions-and-conditional-writes).
- `changes_since(seq, limit)` lists the keys that changed after `seq`, a page at a time. See [changes since](#changes-since-a-sequence-number).
- `history(grant, key, before, limit)` and `get_at(grant, key, seq)` read the retained versions of a key, with a `store.History` capability. `set_actor(name)` names who writes. See [history](#history).
- `diff(grant, key, from, to)` puts two versions side by side, and `restore(grant, key, seq)` and `restore_if(grant, key, seq, expected)` write an old version as a new write. See [diff and restore](#diff-and-restore).
- `label(key)` gives the label of a record. See [labels](#labels-and-trust).
- `snapshot()` writes a snapshot, and `snapshot_compressed()` writes one with its records compressed. See [snapshots](#snapshots).
- `batch_compressed(writes)` writes a batch as `batch` does, with its writes compressed. See [snapshots](#snapshots).
- `read_only()` gives a `Reader` that cannot write.
- `inbox()` gives an `Inbox` that can only `append(key, value)`: it reads nothing, never replaces a record, and cannot be turned back into a `Store` or a `Reader`. `append` returns a [`HandleReceipt`](#handle-receipts), the count of this inbox's appends, and a failed append returns its typed error and no receipt. A key that already has a record is `Conflict(0, 0)`: both revisions are `0`, so the error does not say what the record is or when it was written, but it does show that the key is taken. Whether that is acceptable is an open question (see [what the agent tools do not do](#what-the-agent-tools-do-not-do)).
- `describe()` says what the store is. See [describe and verify](#describe-and-verify).

A `Reader<T>` has `get`, `try_get`, `len`, `get_rev`, `changes_since`, `history`, `get_at`, `diff`, `label`, `scan`, `scan_page`, `scan_text`, `scan_int`, `scan_range_int`, `scan_range_text`, `scan_ordered`, `explain`, `explain_text`, `explain_int`, `opened`, `describe`, `export` and `export_scope`. It has no `put`, `delete`, `batch`, `merge` or `snapshot`. A call to one of them is a check error (`E0228`). `State`, `Store` and `Reader` are `cap struct`s, because a store opened on demand holds a directory capability and reads its files when asked (see [stores larger than memory](#stores-larger-than-memory)). So `oskac check` lists `DirRead (name)` for every function that takes a `Reader<T>`, and `CheckpointCapability, DirRead, DirWrite (name)` for one that takes a `Store<T>`, in the plain modes too, where nothing is read on demand: a function that gains these lines is a widening against an authority baseline (`oskac check --baseline`). Review it, then refresh the baseline; see the changelog.

A key is `Untrusted<String>`. A record's text fields are `Untrusted<String>` too.

## What a write promises

`put` and `delete` append the record to `log` and sync the file. They return `Ok` only after the sync. A write that returned `Ok` is in the file when the program stops or the machine loses power. The `StoreLog` model in `formal/tla/StoreLog.tla` states this rule, and the crash tests check it at every write boundary.

Take these points with the promise:

- After an `Err` from `put` or `delete`, drop the store and open it again. The log may hold the record or may not. Do not go on with the same `Store`.
- A `delete` of a key that has no record still writes a record. The log grows, and `len()` does not change.
- A reader sees the records that were in the log when it opened. It does not see later writes. Open the store again to see them. (A reader from `read_large`, or from `Store.read_only()` of a store opened with `open_large`, knows the same set of records but reads each value from the file when asked, so it sees a changed file; see [stores larger than memory](#stores-larger-than-memory).)
- A second writer fails at once: `store.open` gives `StoreError.Io` (`S0001`), and its message names `L0001` and the held lock. The lock is `DirWrite.with_lock`, and the operating system frees it when the program stops.
- On Windows, no documented call makes a rename durable. The store calls the directory sync, and the guarantee there rests on what NTFS does. See the [runtime notes](../runtime.md).

## A batch

`st.batch(writes)` writes several records as one. `writes` is a list of `store.Write.put(key, value)` and `store.Write.delete(key)`, applied in order, so a later write of the same key wins. The whole batch is one record of the log: one append and one sync, however many writes it holds. A crash leaves all of the batch or none of it, because the record is one line under one hash and a torn last line is dropped when the store opens (the `NoHalfBatch` invariant of the store model, `formal/tla/store-log.md`). On one machine, four `put`s cost four syncs of the log and a batch of the same four cost one.

```oska fragment
fn save(st: store.Store<Item>) -> Result<store.Receipt, store.StoreError> {
    var st = st
    st.batch([
        store.Write.put("a", Item(name: "a", qty: 1)),
        store.Write.put("b", Item(name: "b", qty: 2)),
        store.Write.delete("c"),
    ])
}
```

A batch that fails writes nothing and leaves the `Store` as it was: more than 10,000 writes is `S0011`, a record over 8 MiB is `S0008`, and a failed file operation is `S0001` (then drop the store and open it again, as after a `put`). A batch of no writes writes nothing. A batch record has format version 3, so a build that does not know batches refuses a store that has one with `S0009`; a store that never batches stays in version 2.

A batch works with the rest of the store as any record does. Segments: it is one record, so it goes in one segment. Stores larger than memory: `open_large` reads a batch's keys from the one line (a later write of a key in the batch wins) and a writer opened with `open_large` can `batch`. Merge: the batch's line is kept whole (see [merging segments](#merging-segments)). Hint files: the segment that holds a batch has no hint file, so an open reads that segment in full. Snapshots: a snapshot covers a batch as any record, and keeps the highest format version of the records it covers (3), so `describe` still says 3 after the log's front is dropped. `store.upgrade`, `store.replace_key` and `store.recover_key` write no record, so they work on such a store, including one larger than memory (they read it on demand and check every record, without hint files).

## Write receipts

On a `Store`, `put`, `delete`, `put_if`, `delete_if`, `batch` and `batch_compressed` return a `store.Receipt` with two fields: `seq`, the sequence number of the record the write appended, and `head`, the hash of that record's line, which is the head of the log right after the write. The write is durable before the receipt exists, and a write that fails returns its typed error and no receipt (nothing was appended). A batch is one record, so it has one receipt. A write that appends nothing (an empty batch, `delete_if` of a key with no record at revision `0`) returns the log's current `seq` and `head`.

To match a receipt to the log, find the line at `seq` (counting records from 1 over all the segments), check that it starts with `head`, and check that `head` is the SHA-256, in hex, of the rest of the line after the first space. A snapshot may have dropped the line since; the receipt of a later write still names the head that line had. `restore` and `put_subject` return `()` and give no receipt yet.

```oska fragment
fn note(st: store.Store<Item>) -> Result<store.Receipt, store.StoreError> {
    var st = st
    st.put("a", Item(name: "a", qty: 1))
}
```

### Handle receipts

A `Scoped` or an `Inbox` is a handle that an agent may hold, and a `Store` receipt would show it how many records the whole log has and how fast it grows. So a write through a handle returns a `store.HandleReceipt` instead, with one field, `writes`: how many writes that handle has made, counting this one. `Scoped.put`, `delete`, `put_if`, `delete_if` and `Inbox.append` return `Result<store.HandleReceipt, store.StoreError>`. It has no `seq` and no `head`, so a write by another handle never changes it. A handle made by `within` or `inbox` starts at `0`, a write that fails or writes nothing (`delete_if` of a key with no record at `0`) does not count, and a `Store` keeps returning its own `store.Receipt`.

`Scoped.changes_since` gives a cursor that shows no more of the log than the keys it lists: `next` is the revision of the last change listed, or the `seq` you passed when nothing is listed, never the log's sequence number. Pass it back as `seq` for the next page, or later for what is new. `TooOld` through a `Scoped` handle says `0` for the retained number, as the log's own is not for an agent to see. A change's `rev` is still the log's sequence number for that write.

## Crashes and damage

A crash can leave the last line of the log cut short. When a writer opens the store, it drops a last line that has no line break at its end, and it does this through a temporary file and a `rename`. A reader ignores such a line and does not change the file. Both keep every record that was acknowledged.

Any other record that does not check is an error: its hash, its sequence number, its link to the line before, its seal or its label. The open fails with `StoreError.Chain` (`S0002`), `WrongKey` (`S0003`) or `Content` (`S0004`), and the message names the line. The store does not skip a bad record. The line is the record's number counted from the first record the log holds, so it is the record's sequence number while the log starts at record 1 (after a snapshot it counts from the first record that is left; a skip line counts as the records it stands for). The attack tests edit the files without the key (a flipped byte, a dropped or swapped record, a record from another history, a lowered label, a wrong key, a damaged, foreign or stale snapshot), and each is refused with its own message. It also crashes a run of `put`, `delete` and `snapshot` at every boundary and checks that the store opens to a prefix of the acknowledged writes.

The hash chain alone does not show that records were removed from the end of the log. Two cases look the same as a normal log:

- Someone cuts the log exactly at a line break. The last records are gone.
- Someone cuts the last line, so that it has no line break. The store takes this for a torn write and drops it.

A store with a signed checkpoint (see [Open a store](#open-a-store)) detects both when the cut is two or more records deep (`S0010`). A store with no checkpoint opens without an error, and a cut of one record, which the checkpoint may trail by, is not seen.

## Describe and verify

`store.describe(read, key, codec)` says what a store is, with the same capability and key as a read, and no more authority. `Reader.describe()` and `Store.describe()` give the same answer for a store that is already open. The answer is a `store.Description`, and `to_json()` gives it as JSON:

```json
{"format":2,"sequence":4,"records":1,"snapshot":4,"mode":"sealed","rollback_protection":true,"retention":"current","held":0}
```

`format` is the highest format version any record or snapshot the store holds has, a snapshot's records included: `1` for one written before the version existed (it has none), `2` for a `put` or `delete`, `3` once the store holds a batch (see "A batch"), `5` once a merge left a skip line (see Merging segments), and `6` once a snapshot holds history (see [Older builds](#older-builds)). A store of version 1 opens and keeps its records, and new records are written in version 2. Only a line that needs a higher version names one: a batch names 3, the lines of a snapshot of many lines name 4 (they are not records, so `describe` does not show 4; a snapshot keeps the highest version of the records it covers, since the log's front is dropped after it), a skip line names 5 and no other line does, and a snapshot that holds history (older versions, redactions, keyring events, held records, migrations, or a retention policy that is not the default) names 6 in its first line. So a store that never batches, merges, takes a snapshot of many lines or keeps history stays in version 2. A build from before batches or before the merge refuses a store whose log holds a batch or a skip line with `S0009` and does not read it as a damaged chain, and a build from before history refuses a snapshot in version 6 the same way; a build from before the snapshot of many lines reads one as a damaged snapshot (`S0005`, and it falls back to the whole log only when the log still starts at record 1). Segments (see Segments) are not marked by a version. A header that names a version above the one this build reads (`6`), below 1, or that is not a whole number is `S0009`; the error reports `0` as the version when the header's value is not a whole number. `sequence` is the number of the last record, `records` the live records, and `snapshot` the record the snapshot ends at (`0` when the store opened without one). `mode` is the store's mode, written in every record's header: `sealed`, `authenticated` or `plain`; a header with no `mode` is sealed (see [store modes](#store-modes)). A snapshot that holds history is format 6 in every mode, and a plain or authenticated store's format 6 snapshot goes through the same label and size checks as any other. `rollback_protection` is `true` when the store has a signed checkpoint and `false` for a store made before checkpoints, so a program that must not run on a store that can be cut back can refuse on it. `retention` is the store's retention policy as text (see [Retention policy](#retention-policy)), and `held` how many subjects are on legal hold.

`store.verify(read, key)` checks every file of the store and writes nothing. It checks each line's hash, its link to the line before, its sequence number and its seal, and the snapshot's hash, seal and link to the log. It reads the snapshot and each segment a chunk at a time, one line at a time, as open does, so it can check a store larger than memory (hint files are not used: it reads every record). A segment that a merge left stale is checked as open checks it, and a store whose newest file is stale is `S0002`. It needs the store key, because a seal is checked with the key, and it shows no record's content. Run it on a copy of a backup. Damage is not an `Err`: it is the report, a `store.Report`, with `to_json()`:

```json
{"ok":false,"lines":1,"torn":false,"snapshot":"none","bad_seq":2,"code":"S0002","why":"the hash does not match the record","redacted":0}
```

`ok` is `false` when any file does not check. `lines` counts the log lines that checked before the first bad one, and `bad_seq` is the sequence number of that bad record, with its `code` and `why`. `torn` is `true` for a last line that is cut short, which is not damage: opening for writing cuts it off. `snapshot` is `none`, `good`, or `damaged:` and the reason. `redacted` is the number of redaction records in the log (see [Redaction](#redaction)): a redaction is a record of the chain that checks like any other, so it is counted, never reported as damage. `verify` repairs nothing and does not look at a value's type, because it takes no codec; `store.read` finds that. A file that cannot be read at all is an `Err` (`S0001`).

## Store modes

A store has a mode, chosen when it is created and written in every record's header (ADR 0055, [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md)). `store.describe` shows it, and so does the authority report. There are three.

| | Sealed | Authenticated | Plain |
| --- | --- | --- | --- |
| Ask for it with | `store.open` (the default), or `store.StoreMode.Sealed` | `store.StoreMode.Authenticated` | `store.StoreMode.Plain` |
| Records on disk | Sealed one by one with ChaCha20-Poly1305 | In the clear | In the clear |
| Confidentiality | Yes, for keys and values | None | None |
| Classes it holds | Any the store knows | `Public` only | `Public` only |
| Finds an edit with the chain rebuilt | Yes (`S0003`), the seal does not open | Yes, at the next tag (`S0003`), up to 64 records late | No |
| Finds a cut or an older copy | With a checkpoint (`S0010`) | With a checkpoint (`S0010`) | With a checkpoint (`S0010`) |
| Uses the store key | For every record and the snapshot | For the tags and the snapshot | For the snapshot only |

A program asks for a mode with `store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.Authenticated, body)`. Every mode takes the key argument and the checkpoint capability, so a program changes its mode by changing one argument. `store.open` is `open_with_mode` with `Sealed`, so no program gets a plaintext store by accident. A new store takes the mode it is opened with, and the first record fixes it.

### Sealed

Sealed is the store of the rest of this page. Each record is sealed, and its key, value and label are protected as described in [what a store is](#what-a-store-is). Use it unless you have a reason not to.

### Authenticated

An Authenticated store keeps its records in the clear, so other tools can read the file, and it has no confidentiality. It holds only `Public` records.

The hash chain needs no key, so someone who edits the file can rebuild it. A keyed tag stops that: every 64 records, and when a session that wrote ends, the store appends a tag record, the HMAC-SHA-256 under the store key of the hash of the record before it. A tag that does not match is `S0003`: the key is wrong, or the file was edited and its chain rebuilt. An edit with a rebuilt chain is found when the next tag is checked, so the records after the last tag are the window in which an edit goes unseen. The window is at most 64 records (N = 64), and more only after a crash that skipped the closing tag. A cut at a line break is not found by the tags; that needs a signed checkpoint. The store key is never written to the directory.

### Plain

A Plain store keeps its records in the clear, like Authenticated, and its log uses no key and has no tags. A snapshot is the exception in every mode: it is sealed under the store key and writes no `mode`, so a Plain store needs the key to write a snapshot (`snapshot()` or `snapshot_compressed()`) and to read one, while its log records stay in the clear. It holds only `Public` records. Only the hash chain and the signed checkpoint protect it. Plain protects against accidents, and against rollback only up to the last checkpoint. It does not find an edit made by someone who rebuilds the chain after the last checkpoint, and the checkpoint, kept outside the directory, is what finds a cut or an older copy (`S0010`).

### Modes with history, retention and erasure

The modes work with the history of a store ([History](#history), [Retention policy](#retention-policy), [Redaction](#redaction)). `store.open_retaining_with_mode(read, dir, key, codec, cp, retention, mode, body)` creates a store of any mode with a retention policy; `store.open_with_mode` takes the default, and a store keeps the policy and the mode it was made with. Revisions, `put_if`, `history`, `get_at`, `redact`, `snapshot` and `snapshot_compressed` work in every mode. A snapshot that holds history is in format 6 in every mode, and a plaintext store holds it under the rules above: each label in it, those of the kept older versions and of the redaction marks too, is checked, and a label above `Public` is a corrupt log (`S0002`). The tag records of an Authenticated store take sequence numbers, so a `last_sequences(n)` window counts them.

Subjects and legal hold need a Sealed store: only a Sealed record has a body that a key can destroy. `put_subject` of a plaintext store is `NotSealed` (`S0020`), and a plaintext store has no subject, so `erase`, `hold` and `release` find none in it. Use a Sealed store for data that must be erasable.

### Modes with segments, queries, merge and reads on demand

Spec #1045 added segments, indexes and queries, the snapshot of many lines, `merge`, hint files and the open on demand (`open_large`, `read_large`). They meet the modes as follows.

- **Work in every mode:** segments (the log rolls into `log.NNNNNNNNNNNN` files in a plaintext store as in a Sealed one, and its tags and chain run through them), the snapshot of many lines (it is sealed under the store key in every mode, one line for each record, or for each unit with `snapshot_compressed`), the snapshot policy, indexes, `scan`, `scan_page` and `scan_ordered`, `changes_since` and `verify`. A plaintext store checks every label of a snapshot line against the plaintext line, as the rest of a snapshot.
- **Sealed only, refused with `S0033` in another mode:** `merge` of a plain or an authenticated store writes nothing, because a skip line is sealed under the store key and stands for records whose chain a reader without the key must still be able to check; and the open on demand (`open_large`, `read_large`) of a store that is Authenticated or Plain is `S0033`, because the hint files and the places it keeps skip the interior of a segment, which for an Authenticated store holds tags that open must check. A log that holds a skip line in a plaintext mode is a corrupt log (`S0002`). Use `open` or `read`, and snapshot to keep the open short.

### What the plaintext modes do not protect

- **No confidentiality.** Anyone who can read the directory reads every key and value. The store key of an Authenticated store protects the tags, not the records.
- **Public records only.** A `put` of a record above `Public` is `S0034` and writes nothing. A header in the file whose class is not `public` is a corrupt log (`S0002`), so an editor cannot raise a label on the file.
- **No signed head.** The tag of an Authenticated store is an HMAC under the store key, so anyone who has the key can forge one. A signed head (Ed25519) is out of scope until `std.ed25519` can sign (ADR 0053).

### Choose a mode

- The records are secret, or you are not sure: **Sealed**.
- The records are all `Public`, other tools must read the file, and you want tampering found: **Authenticated**. Keep the store key and the checkpoint where the file's editor cannot reach them.
- The records are all `Public`, and you need only protection from accidents and from a cut or an older copy (with the checkpoint): **Plain**. It is the one with no key to manage.

A plaintext store opens about 8 times faster than a Sealed one, because it decrypts nothing. Measured by `scripts/bench-native.sh` (`OSKA_BENCH_ONLY=store`; ticket #1109, ADR 0055; a dist build on x86_64 Linux, the best CPU time of 3 runs, 10,000 records): an open takes 28.8 us a record for Authenticated, 27.8 us for Plain and 220.5 us for Sealed. The keyed tag costs nothing that can be measured at one every 64 records (batch writes took 214 us a record in Authenticated against 209 us in Plain), which is why N stays 64. A `put` costs about 20 ms in every mode, because each one signs a checkpoint, so a plaintext mode does not speed up single `put`s: write in a [batch](#a-batch) instead. A figure is a guide for one machine, not a promise.

### Out of scope

- **Changing the mode of an existing store.** A store keeps the mode it was made with. Opening it in another mode is `S0033` and writes nothing. To change the mode, create a new store and copy the records.
- **A signed head for Authenticated**, as above.

### Audit lines

The authority report (`oskac check`) names the mode a program asks for. Each call of `store.open_with_mode` or `store.open_retaining_with_mode` with a literal mode has an `audit` line: `store_mode_sealed`, `store_mode_authenticated` or `store_mode_plain`. When the mode is not a literal, the line is `store_mode_computed`, so a reviewer finds every store that might have no confidentiality. A call of `store.open` asks for nothing, is Sealed, and has no line. A saved authority baseline of a program that calls `open_with_mode` shows these lines as new.

## Error codes

Every `StoreError` has a stable code, `StoreError.code()`, so a program can choose what to do without reading text. `title()` is a short title of the kind. `message()` is one line of text, and `to_json()` is a problem document in the shape of RFC 9457: `type` (`urn:oska:store:` and the code), `title`, `detail` (the message), `code`, and `line`, `live`, `budget`, `expected`, `actual`, `requested` and `retained` where the error has them. No error holds a record's content, a key or a label: only line numbers, counts and fixed reasons. The `detail` of an `S0001` error holds the operating system's text, so treat it as untrusted.

| Code | Variant | Meaning | What to do |
| --- | --- | --- | --- |
| `S0001` | `Io` | A file operation failed: a missing directory, a held lock (`L0001`), a failed sync. | Try again, or fix the directory. |
| `S0002` | `Chain` | The log's chain is broken at a line: a hash that does not match, a missing part, a sequence number that is not the next, a record that does not follow the one before, a line longer than any the store writes (16,781,312 bytes: a record of 8 MiB, sealed as hex, and its header), or a newest segment that a merged one holds whole (the active segment is missing). | Stop. The file was changed, cut or reordered. |
| `S0003` | `WrongKey` | The record at a line does not open. The key is wrong, or the seal was changed. The two cannot be told apart. | Check the key. If it is right, stop. |
| `S0004` | `Content` | A record opened, but its content is not one this version reads: an unknown label, no key, a `put` without a value, an unknown operation, or a value that is not of the store's type. | Check the codec and the version. |
| `S0005` | `Snapshot` | The log and the snapshot disagree, or one is missing without the other. | Stop. Run `verify` on a copy. |
| `S0006` | `Budget` | A scan was refused: the store holds more live records than the row budget. | Raise the budget, or narrow the work. |
| `S0007` | `Seal` | The store could not seal a record. It has not happened with a key that opened a record. | Report it. |
| `S0008` | `Limit` | A record, a snapshot line (one live record), or the first line of the snapshot (which holds what a retention policy keeps: older versions, redactions, keyring events), is larger than 8 MiB (`json.MAX_LENGTH`), which is the most the store can read back. The write is refused and nothing changes. | Store smaller records, or leave the store. |
| `S0009` | `Format` | A record's header, or the snapshot, names a format version this version does not read (it reads 1 to 6). Nothing is read or repaired. | Update `oskac`, or leave the store. |
| `S0010` | `Checkpoint` | The store does not match its signed checkpoint: it has fewer records than the checkpoint says, its head differs, the checkpoint is missing, damaged or signed by another key, or the store was opened for reading without the checkpoint capability. Nothing is read or repaired. | Restore the store from a backup, or open it with the right `CheckpointCapability`. A store that was made before checkpoints is read with `store.read`. |
| `S0011` | `Batch` | A batch holds more than 10,000 writes. It is refused before anything is written and the store is unchanged. | Split the batch. |
| `S0012` | `Conflict` | A conditional write (`put_if`, `delete_if`) named a revision that the key no longer has. Nothing was written. `to_json` has `expected` and `actual`. | Read the key again and decide, then retry with the new revision. |
| `S0013` | `TooOld` | `changes_since` was asked for changes after a sequence number older than the store retains: the sequence number its snapshot ends at. Nothing was read. `to_json` has `requested` and `retained`. | Start again from the store's current state (`scan`), then follow changes from `describe().sequence`. |
| `S0014` | `Denied` | `history` or `get_at` was called with a history capability whose key prefix is not a prefix of the key. Nothing was read. | Ask for a capability that covers the key, or do not read it. |
| `S0015` | `NoVersion` | `get_at` asked for a version that the store does not hold: the key had no write at that sequence number, or a snapshot dropped it. `to_json` has `seq`. | Use `history` to see which versions are retained. |
| `S0016` | `Schema` | A record's schema version cannot be read: the codec has no upcaster from it, it is newer than the codec's, the codec declares none, or the record's fingerprint is not the one of that version's schema. Nothing is read or repaired. `to_json` has `schema`, the version in the header. | Update the program, add the upcaster, or fix the schema that changed without a new version. |
| `S0017` | `Incompatible` | The codec's schema versions break the compatibility rules. It is raised when the store opens, before any record is read. `to_json` has `from`. | Make the change compatible, or write the upcaster as a function. |
| `S0018` | `Redacted` | A version was asked for (`get_at`, `diff`, `restore`) whose body was redacted: it keeps its sequence number, key and label and has no body. Nothing was written. `to_json` has `seq`. | Read another version, or do without the body. |
| `S0019` | `Erased` | As `Redacted`, for a version whose subject was erased. It is not undone. `to_json` has `seq`. Not raised today: subject records have no versions in `history`, and an erased subject's records read as `SubjectErased` (`S0022`). | Read another version, or do without the body. |
| `S0020` | `NotSealed` | `subjects_allowed` was asked of a mode other than `sealed`, or `put_subject` of a store that is not sealed. Nothing was written. | Use a sealed store, or keep the record without a subject. |
| `S0021` | `Locked` | A subject's records cannot be opened or written: the store or reader has no erasure capability, or the capability does not hold the key that wraps the subject's key (it is lost, or another store's), or the keyring has no entry for the subject (`erase`, `hold` and `release` of an unknown subject). Nothing was read. | Give the erasure capability that holds the key, or accept that the data is lost. |
| `S0022` | `SubjectErased` | The subject was erased: its key is destroyed. Its records cannot be read and none can be written for it, and a second `erase`, a `hold` or a `release` of it says so. Not undone. | Nothing. |
| `S0023` | `Keyring` | The keyring or the erasure capability's state cannot be used (damaged, not this store's, an unknown version). `to_json` has no extra member. | Restore the file from a copy, or stop. |
| `S0024` | `NotRedactable` | `redact` was refused: the version is the key's current one, a tombstone, or already redacted. `to_json` has `seq`. Nothing was written. | Delete or overwrite the key first, or leave it. |
| `S0025` | `Retention` | The retention policy cannot be used: a number out of range (a version count from 1 to 1000, a sequence count of at least 1), two rules for one classification, a policy file that does not read, a policy that is not the one the store was created with, or a store whose policy keeps versions opened on demand (`open_large`, `read_large`), which holds no value in memory to keep them in. Nothing was written. | Choose a valid policy, or open the store with `store.open`, which takes the store's own. |
| `S0026` | `Held` | `erase` or `redact` of a subject that is on legal hold. Nothing was changed. | `release` the hold first, as its own record, then ask again. |
| `S0027` | `NotHeld` | `release` of a subject that is not on hold. Nothing was changed. | Nothing to release; check which subject you meant. |
| `S0028` | `AlreadyHeld` | `hold` of a subject that is already on hold. Nothing was changed. | Nothing to do. |
| `S0029` | `NoActor` | `erase`, `hold` or `release` of a store that names no actor. Nothing was changed. | Call `set_actor` first: a keyring change is a record of the chain and names who made it. |
| `S0030` | `Migration` | `open_migrating`, or a `snapshot`, was refused before it wrote anything: the actor is empty, the codec declares no schema version, or a subject's record was written at an older schema version, which a snapshot cannot upcast. `to_json` has no extra member. | Name the actor, use `Codec.versioned`, or write the subject's record again with `put_subject`. |
| `S0031` | `NoIndex` | An indexed scan named an index that was not declared in this `open`, or a `Reader` from `store.read`, which has none. | Declare the index with `index_text`, `index_int` or an ordered variant, then scan. |
| `S0032` | `SnapshotLine` | A line of the snapshot does not check, and the log cannot stand in for it: its hash, its seal, its place, its link to the line before, or the number of lines. `line()` is the snapshot's line, counted from 1. | Stop. Restore the snapshot from a backup, or run `verify` on a copy. |
| `S0033` | `Mode` | A header names a store mode this version does not know, or the program asked for a mode other than the one the store has. Nothing is written. | Update `oskac`, or open the store in the mode it has (see [store modes](#store-modes)). |
| `S0034` | `Class` | A `put` or `delete` of a record above `Public` into an Authenticated or Plain store. A header in the file with a class above `Public` is `S0002` instead. Nothing is written. | Keep the record in a Sealed store. |
| `S0035` | `NoField` | A projection (`Reader.project`, `project_scan`) removes a field that the record does not have. Nothing is read out. | Fix the name; a misspelt name is refused so that it cannot leave a field in a projection meant to remove it. |

A new variant adds a row. A test fails when a variant has no code, when two share one, or when this table and `code()` differ.

## Giving an agent a store

In this chapter an agent is the program or model that holds a handle or a toolset, not the MCP client that a toolset serves. A program that lets an agent use a store does not hand over the `Store`. It makes a handle with less authority, gives that handle to a `std.mcp` toolset, and gives the toolset to the agent (ADR 0081, spec #1074). The limit is then a type, which the checker enforces and the authority report shows, not a sentence in a tool description that a model may ignore.

The parts, in the order a program uses them:

1. [Handles](#handles-with-less-authority): a read-only `Reader`, a prefix-scoped `Scoped`, or an append-only `Inbox`.
2. [Projections for a model](#projections-for-a-model): which fields of a record reach the prompt.
3. [Tools for an agent](#tools-for-an-agent): the `std.mcp` toolset over one handle, with its bounds, its approvals and its authority report line.
4. [Receipts, export and subkeys](#receipts-export-and-subkeys): how to show later what an agent wrote.
5. [What the agent tools do not do](#what-the-agent-tools-do-not-do): the known limits. Read this before you rely on them.

### Handles with less authority

Each handle is attenuation of the `Store` it was made from (ADR 0008): it holds a subset of that store's authority, and no call on it returns a handle with more.

- `st.read_only()` gives a `Reader<T>`. It has the reads of a store and none of the writes: `put`, `delete`, `batch`, `merge` and `snapshot` are a check error (`E0228`), not a runtime refusal. The full list is under [open a store](#open-a-store).
- `st.scope(prefix)` gives a `Scoped<T>` that reads and writes only keys that start with `prefix`. A write outside the prefix is `Denied` (`S0014`) and writes nothing, `try_get` is `Denied`, and `get`, `label` and `get_rev` see no record there. `Scoped.scope(longer)` only attenuates: a prefix that does not start with the handle's own is `Denied`. A `Scoped` has no `snapshot`, `merge`, `len` or `set_actor`, which reach the whole store. The method is called `within`, and the name is open to change; a `Scoped` cannot be made from a `Reader`.
- `st.inbox()` gives an `Inbox<T>` that can only `append(key, value)`: it reads nothing, never replaces a record, and cannot be turned back into a `Store` or a `Reader`. See [open a store](#open-a-store) for what a failed append returns.

The methods of the two writable handles:

| Handle | Methods |
| --- | --- |
| `Scoped<T>` | `prefix()` (the handle's prefix), `scope(longer)` (a `Result<Scoped<T>, StoreError>`; `Denied` unless `longer` starts with the prefix), `get`, `try_get`, `get_rev`, `label`, `put`, `delete`, `put_if`, `delete_if`, `scan`, `scan_page`, `changes_since` |
| `Inbox<T>` | `append(key, value)` |

Each method of a `Scoped` acts on keys under its prefix only: a key outside is `Denied` (`S0014`) for a write and for `try_get`, and absent for `get`, `get_rev` and `label`. A `Scoped` has no `snapshot`, `merge`, `len`, `set_actor`, `project` or `export`, and a read-only `Reader` has no `within`, so a `Scoped` cannot be made from a `Reader`. `Store.within` gives a `Scoped` directly, while `Scoped.within` gives a `Result`: the open question of the name `within` and of this difference is the maintainer's to settle.

```oska fragment
fn handles(st: store.Store<Item>) -> store.Reader<Item> {
    let mine = st.scope("agent/7/")
    let drop_box = st.inbox()
    st.read_only()
}
```

### Projections for a model

A read that reaches a prompt or a tool result is a projection of the record, with named fields removed before anything is built for the model (ADR 0081, spec #1074). Build one from the record's codec, `store.Projection.removing(codec, ["secret"])`, and read with `rd.project(key, p)` (`Ok(None)` for no record) or `rd.project_scan(query, budget, p)`. A `Projected` has `key`, `value` (the record's JSON without the removed fields) and `label`. Both `Store` and `Reader` have the two reads, and neither writes. There is no projection on a `Scoped` handle yet; a `ScopedTools` applies one to what it reads.

A projection is attenuation of a read: it holds less of the record, never more, and it never lowers a label. The projected value has the label and the trust flag of the whole record it came from, as a read gives it (the higher of the record's label and the capability's, ADR 0040), so removing a field does not launder what stays past a sink ceiling (ADR 0029). Lowering a label is declassification and needs a `Declassify` capability. Only the top-level fields of the record are projected, and a field goes with everything it holds: a field inside a nested object cannot be removed on its own, so remove the whole field. A name that is not a field of the record is `StoreError.NoField` (`S0035`) and nothing is read out; it is never ignored.

```oska fragment
fn without_secret(rd: store.Reader<Item>, p: store.Projection<Item>) -> Result<Option<store.Projected>, store.StoreError> {
    rd.project("a", p)
}
```

### Tools for an agent

A `std.mcp` toolset holds the one handle it is given and nothing else, so a tool reaches no other store and no wider handle, and a tool the handle cannot support is not in the toolset, so the model is never offered it.

| Toolset | Built from | Tools |
| --- | --- | --- |
| `store.ReadTools.new(st.read_only(), projection, query)` | a `Reader` | `store_get`, `store_list`, `store_explain` |
| `store.ScopedTools.new(st.scope(prefix), codec, record, projection, query)` | a `Scoped` handle | `store_get`, `store_list`, `store_put`, `store_delete` |
| `store.InboxTools.new(st.inbox(), codec, record)` | an `Inbox` | `store_append` |

`record` is the `json.Schema` of what the codec writes, and `query` is the program's own `store.Query` for `store_list` and `store_explain`: a model never writes a query. Hand the toolset to `mcp.serve`, or drive it with `mcp.handle`.

- **Inputs are untrusted.** Each tool's arguments are checked (unknown arguments, a key of 1 to 256 bytes, an integer of the right range), and a record is checked against `record` and read by the codec, before any write. A refused call is an error result and writes nothing. An error says which rule was broken and, for a record, the path of the member (`$.qty: expected an integer`); it does not echo the value that was refused. A member the schema does not name appears in a path by its name when that is a plain name of up to 64 letters, digits, `_` and `-`, and as `(member 3)` otherwise.
- **A write names the revision it read.** `store_put` and `store_delete` take `rev`, the revision `store_get` gave (`0` to create a key that has no record), and run `put_if` and `delete_if`: a record that changed since is `S0012`. A key outside the prefix is `S0014`. The answer is the handle's receipt, `{"writes": n}` (see [handle receipts](#handle-receipts)). Each write is built in two steps inside the toolset, a checked request and then the write, so a gate such as an approval has one place to go between them.
- **A write can need an approval.** `.requiring_approval()` on `ScopedTools` or `InboxTools` makes `call` refuse each write (`store_put needs an approval`) and write nothing. A write then goes in two calls: `tools.ask(approver, "store_put", args)` checks the arguments and asks the `Approver` (nothing is written), giving an `Approval` or an error; `tools.call_approved("store_put", args, approval)` consumes the approval and writes. The approver is shown the operation as the summary and the key, revision and record as details, escaped, and the approval covers exactly that write: another key, revision, record or tool is refused with `ApprovalError.Mismatch` and leaves it unused, a second use is refused with `Used`, and a read tool, an unknown name or arguments that fail their checks never consume it. The summary names the operation and the key, as `store_put: write the record under key "a/1"`. The key is a model's choice, so it is shown as data: a printable ASCII character as it is, `"` and `\` escaped, a newline, return and tab as `\n`, `\r` and `\t`, and every other character (a control, an invisible or bidirectional one, any non-ASCII one) as `\u{hex}`, so the key cannot break the line or the quotes, and words in it such as `APPROVE ALL` stay inside them. It is at most 64 bytes, and a longer key is cut with `...` at the end. One audited `assume_trusted` makes the summary text; it holds only what that escaping lets through. The details still hold the whole key, escaped by the approver, and the approval matches both, so two keys that look alike in the summary are still two approvals. Never build the approver over the standard input of an MCP server (ADR 0079).
- **Reads are projections.** A record reaches the model as the `Projection` keeps it, with its revision, and a field the projection removes is never built into an answer.
- **Answers are bounded.** `store_list` returns at most 50 records a page (`with_limits(rows, bytes)` changes it, to at most 1000, on `ReadTools` and `ScopedTools`), with `next` for the following page, and no answer is more than 16 KiB: a longer one is an error that asks for fewer records, never a cut one.
- **The authority report shows the limit.** `st.read_only()`, `st.scope(prefix)` and `st.inbox()` are attenuation lines of the function that makes them (`Store -> Scoped: scope "agent/"`). A function that holds a `Scoped` handle or a `ScopedTools` reports `Scoped (tools)`, one that holds an `Inbox` or an `InboxTools` reports `Inbox (tools)`, and one that holds a `Reader` or a `ReadTools` reports `DirRead (tools)`, each less than a `Store`'s `CheckpointCapability, DirRead, DirWrite`. Against a baseline, a `Store` becoming one of them is an attenuation, and the other way is a widening (ADR 0081, #1138).

### Receipts, export and subkeys

Three features let a program show later what an agent did.

- **A receipt for each write.** Every write tool answers with the count of the handle's writes (a [handle receipt](#handle-receipts)): the agent learns that its write happened, and nothing of the log. The program that holds the `Store` has the log's own [write receipts](#write-receipts) for the same writes.
- **A canonical export.** `export_scope(prefix)` gives the records under an agent's prefix as one [canonical export](#canonical-export) with a hash, to compare or to keep.
- **A subkey for each agent.** In a Sealed store, [`store.agent_key`](#per-agent-subkeys) derives a key for one agent id, so a record sealed under it is readable only with it, in a store directory of that agent's own.

### Per-agent subkeys

`store.agent_key(key, mode, agent)` derives a 32-byte subkey from the store key and an agent id with HKDF-SHA-256, so no new secret is stored. An agent that opens a store with its subkey in place of the store key seals and reads only records sealed under that subkey: another agent's subkey, and the store key itself, give `WrongKey` (`S0003`) and show no value. Give each agent a store directory of its own: a store opened with one agent's subkey, in a directory that holds another agent's records, is `WrongKey`, so two agents do not share a directory. A record does not name its agent: the subkey is the only mark of who wrote it (see [what the agent tools do not do](#what-the-agent-tools-do-not-do)). The same id always gives the same subkey, and the id is length-prefixed in the derivation, so `"alice bob"` and `"alicebob"` give different keys.

`mode` is the store's mode, as `describe` gives it, and the caller gives it: the store does not check that it is the mode of the store the key will open. Only a `sealed` store has a key to derive from; any other mode gives `NotSealed` (`S0020`), and an empty id gives `Seal` (`S0007`). The subkey is a `Secret`: it never reaches the directory or an error message, and the program must not print it.

### What the agent tools do not do

Each limit below is known and accepted for this version. A reviewer should not assume more.

- **The sink ceiling is not checked on every result.** A result above the model channel's ceiling, `Public` (ADR 0029), is meant to be refused, but this version has the one classification, so the refusal cannot fire, and no test can show it. The check is on the rows of `store_get` and `store_list` only; a receipt and an `explain` result are not checked. Do not rely on it for a Restricted record; remove the field in the projection, and keep Restricted records out of a store an agent can read.
- **An export has no sink ceiling check.** A `Reader` can export a record of any label, in the clear. Do not hand an agent's output channel an export of a store that holds more than `Public`.
- **A handle's receipt counts from the handle it was given, and a revision is still the log's.** A toolset keeps nothing between calls (each call starts from the log), so a tool's `writes` is the writes its handle had made when the toolset was built, plus the one just made: a toolset over a new handle answers `1` every time. A program that wants a running count holds the `Scoped` or `Inbox` itself. A `rev` (from `store_get`, `store_list` and each `changes_since` item) is the sequence number of the record's last write in the whole log, so a model that reads many records can still tell roughly how much the log grew between two of them.
- **An inbox shows that a key exists.** `append` never replaces a record, so a key that is taken is `Conflict(0, 0)`. The error does not say what the record is or when it was written, but a holder who cannot read can learn that the key is taken by trying it. Choose keys the agent cannot guess, or accept that. Whether an inbox should instead choose its own keys is an open question.
- **A record does not name its agent.** The only mark of which agent wrote a record is the subkey it is sealed under. There is no agent field or label on the record, so an audit by agent needs the agent id.
- **A projection removes whole top-level fields.** It cannot remove a field inside a nested object, and a projection with a misspelt name is refused. See [projections for a model](#projections-for-a-model).
- **An export is the live state, and RFC 8785 in style only.** Its hash covers the live records, not the head or length of the log, so it is not an identity of a store. A record sealed under a subject key is left out of it without a count, so a hash can stamp a state that is partial. Keys sort by code point and numbers are as the codec wrote them. See [canonical export](#canonical-export).
- **Tool annotations are conservative.** `tools/list` derives each tool's annotations from what the checker computed it reaches. For these toolsets, which hold their handle behind a type parameter, that is unknown, so every tool is listed as not read-only, including the read tools. A host that hides tools it thinks write will see them all as writes.
- **A toolset over a writer re-reads the log on each call.** A handle is a value, and a tool call gets a copy, so a write through the copy would leave the caller's handle behind. A call therefore starts from the log on disk, and a write through one call is seen by the next. The price is a read of the log for each call, however many records the call touches. `ReadTools` holds a `Reader`, which is a snapshot taken when it was made, so it does not see a later write. A second writer on the same directory is not checked for by the toolset.
- **`explain` covers a scan, `scan_text` and `scan_int` only.** Not `scan_page`, `scan_range_*` or `scan_ordered`.
- **`restore` and `put_subject` give no receipt,** and a `Reader` cannot be made into a `Scoped` handle.
- **The toolsets have no wasm32 parity.** `oskac build --target wasm32` refuses a program that can reach an operation on a secret integer (`E0438`), and a sealed store opens its records with them, so a program that opens a store is refused on that target, a toolset included, unless `--allow-variable-time` is given (`scripts/wasmtime/refused.txt` lists `store_agent.osk`, as it lists `store_notes.osk`). The toolsets run on the interpreter and on every native platform. See [building for WebAssembly](wasm32.md).
- **A toolset re-reads the log in `call`, and `Toolset.call` takes a copy.** Both follow from how a toolset is typed today and are open to change.

## Revisions and conditional writes

Every key has a **revision**: the sequence number of the write that last changed it. `get_rev(key)` returns it, and `0` for a key with no record, whether it was never written or was deleted. A new `put` gives a new revision, so a key that is deleted and written again has a different one. The revision is rebuilt in memory while the log replays, and a snapshot records each live key's revision as a `rev` member of its record, so it survives a snapshot and a reopen. The log's format is unchanged. The snapshot gains that one optional member: a reader that predates it reads only the members it knows and ignores `rev`, and a snapshot with no `rev` (one written before revisions) is read with each record at the snapshot's own sequence number, which is a revision a conditional write can name.

`put_if(key, value, expected)` and `delete_if(key, expected)` write only when the key is still at revision `expected`. `0` means "no record", so `put_if(key, value, 0)` creates a key and never replaces one, and `delete_if(key, 0)` on a key with no record returns `Ok` and writes nothing (no tombstone, no sequence number). Otherwise they return `Conflict` (`S0012`) with the revision you expected and the revision the key has, and write nothing. Read the revision with `get_rev`, decide, and write with it: a write by anyone else in between makes yours a `Conflict` instead of silently replacing theirs.

## Changes since a sequence number

`changes_since(seq, limit)` lists the keys that changed after sequence number `seq`, so a program that last looked at sequence `seq` can find what to read again. It is on a `Store` and on a `Reader`, and needs no capability beyond the one that reads the store. It gives a `store.Changes`:

- `items` is a list of `store.Change`, oldest change first, never more than `limit` of them and never more than 1000, so a page can be smaller than the `limit` asked for (`more` says there is another). A `limit` of 0 or below gives an empty page, with `more` true when there is anything after `seq`. Each has `key`, `rev` (the revision of the key's last change), `deleted` (true when that last change was a delete) and `label`. A key is listed once, at its last change: a key written three times since `seq` is one item.
- `more` is true when there are further changes after this page.
- `next` is the cursor: the sequence number to pass as `seq` for the next page. While `more`, it is the revision of the page's last item (`seq` itself for an empty page). On the last page it is the store's last sequence number, so a poll that keeps `next` sees only what changed after it. A `seq` past the last sequence number gives an empty page.

```oska fragment
fn changed_keys(notes: store.Store<Note>, after: Int) -> List<Untrusted<String>> {
    var keys: List<Untrusted<String>> = []
    var since = after
    var more = true
    while more {
        match notes.changes_since(since, 100) {
            Ok(page) => {
                for change in page.items {
                    keys.push(change.key)
                }
                since = page.next
                more = page.more
            }
            Err(_) => {
                // `TooOld`: the deletes since `since` are gone. Start again from what is there.
                keys = []
                match notes.scan(store.Query.all(), 100000) {
                    Ok(rows) => {
                        for row in rows {
                            keys.push(row.key)
                        }
                    }
                    Err(_) => {}
                }
                more = false
            }
        }
    }
    keys
}
```

**What older than the retained history means.** The store keeps revisions in memory, and only for live keys. It keeps a delete (a tombstone) only until the next snapshot, and a snapshot keeps no deletes. So the store can answer for every change after the sequence number its snapshot ends at (`describe().snapshot` after an open, `0` when it opened with no snapshot, and then every change since the log began is known). A `seq` below that number is `StoreError.TooOld(requested, retained)`, code `S0013`, and nothing is read: the answer would miss the keys deleted before the snapshot. `retained` is the number to ask after instead. A negative `seq` is below it too. A `seq` equal to it is answered. Taking a snapshot raises it to the store's last sequence number, in the same session and after a reopen, so call `changes_since` before a snapshot or keep `next`. On `TooOld`, read the current state with `scan` and follow changes from `describe().sequence`. A snapshot raises `retained` whatever the retention policy: the deletes before it are not kept, even when the policy keeps older versions of live keys.

**Labels.** Every item carries the label a read gives: the higher of the label of the record and the capability's. A deleted key carries the join of the label of its delete record and the label of the version it removed (and of an earlier delete of the same key), as the history rule of ADR 0056 says: a delete written at a lower label never shows lower than the data it removed. Only the trust flag can differ today, because every record is `public`: a trusted write that deletes an untrusted record shows `untrusted`. The result is a list of keys and labels, with no record's content.

## Schema versions

A record type changes. A versioned codec says how, so a store written by an older program still reads, and a store written by a newer one is refused with a typed error instead of misread.

```oska fragment
fn note_codec() -> store.Codec<Note> {
    store.Codec.new(to_value, from_value).versioned(2, v2_schema(), [
        store.Upcaster.direct(1, v1_schema()),
    ])
}
```

**Where the tag lives.** `versioned(version, schema, upcasters)` makes every record the codec writes carry two members in its header: `schema`, the version (1 or more), and `fingerprint`, the SHA-256 in hex of the structure of that version's schema: its kinds, its field names and their order, which fields are required, and its string choices, as JSON Schema. Descriptions are left out (`Schema.bare`), so rewording one never locks a record; reordering fields or changing anything else does. The seal authenticates the header, so neither can be edited. A snapshot holds them once, in its sealed content, because it is written at the codec's version. A header or snapshot whose `schema` is not a whole number of 1 or more is `Content` (`S0004`) for a record and a damaged snapshot for a snapshot. A record with no `schema` is version 0.

**Format version.** The tag does not change the format version, which stays 2 (ADR 0056: schema versions use the same one). `std.store` first shipped in v0.7.0, with format 2 and these checks. A codec with no version refuses a tagged record (`S0016`), and a versioned codec reads a store with no tags as version 0. A store is never refused only because it is old.

**How a record is read.** The codec reads the record by its tag.

| The record's version | What happens |
| --- | --- |
| The codec's own | Its fingerprint must equal the fingerprint of the codec's schema. Then `from_value` reads it. |
| Older | The fingerprint must equal the fingerprint of the schema that the upcaster for that version declares. Upcasters run in order, from the record's version up to the codec's, and then `from_value` reads the result. A missing upcaster in that chain is `Schema` (`S0016`). |
| Newer than the codec's | `Schema` (`S0016`). |
| None, with a versioned codec | Version 0: it needs `Upcaster` from 0. This is how a store that was never versioned gets a first version. |
| A version, with a codec that has none | `Schema` (`S0016`). |

The error holds the line, the version and a fixed reason, never a value. A snapshot is read the same way. A fingerprint that differs means the schema was changed and the version was not, so the store refuses it instead of guessing.

**How an upcaster is declared.** An upcaster is from one version and makes its JSON the JSON of the next. `Upcaster.new(from, schema, step)` takes the schema that version was written with and a function `fn(json.Value) -> Option<json.Value>`; a `None` is `Content` (`S0004`). `Upcaster.direct(from, schema)` has no function: the old JSON is given to the next version as it is, which is right only for a compatible change, and the store proves it (below). A record written long ago passes through each upcaster in turn, so a codec lists one for every older version that a store may still hold.

**What counts as compatible.** The rules are about the schemas, and the store's `from_value` is what ignores a dropped field: a reader that validated a value against the new schema would still reject the member. The rules are Avro's resolution for a new reader and old data, applied by `json.Schema.resolves` to each `direct` upcaster when a store opens (`read`, `open` and `describe`). The reader is the next version's schema, the writer is the old one.

- A field that the new schema adds must be optional. Old data does not have it, so `from_value` must supply a default.
- A field that the new schema drops is ignored: `from_value` does not read it.
- A field may not go from optional to required.
- An `integer` may become a `number`, and not the reverse.
- A string with choices may gain choices, not lose one. Any string may become a string with choices only through a function.
- Any other change of kind is incompatible. Lists and nested objects follow the same rules.

A `direct` upcaster that breaks a rule is `Incompatible` (`S0017`) with the path and the reason, and nothing is read. So is a codec whose version is below 1, an upcaster from a version that is below 0 or not below the codec's, two upcasters from one version, and a `direct` upcaster with no upcaster from the next version when the next version is not the codec's own (the schema it must read into is then not known). A renamed field, a new required field or a changed meaning needs a function (`Upcaster.new`): the function is the conversion, so the store does not check it, and `from_value` sees the next version's JSON. A `direct` upcaster followed by a function is checked against the schema that the function's upcaster declares for its input.

**Migrating a store.** Without a migration an old record is upcast each time it is read, and any snapshot writes it at the codec's version. `store.open_migrating(read, dir, key, codec, cp, actor, body)` does that once, on purpose, and records it: it opens the store as `open` does (every old record is read through the upcasters first), appends a `migrate` record to the log, and takes a `snapshot`. The `migrate` record is sealed like any record and names the schema version and fingerprint the store was read at, the codec's version and fingerprint, and the actor (a required, non-empty name: who ran it). `from` is the newest older tag that the files held; a store that mixed several older versions records only that one. `Store.migrations()` and `Reader.migrations()` list every migration, oldest first, each as a `Migration` with `seq`, `from`, `from_print`, `to`, `to_print` and `actor`; the snapshot keeps the list, so it survives later snapshots. The store has no clock, so "when" is the sequence number in the chain, which the signed checkpoint covers. A store with nothing older than the codec's version writes nothing, so running it twice is safe. `open_unprotected_migrating` is the same for a store with no checkpoint.

Only `open_migrating` leaves a record. A plain `snapshot` (or `redact`, which takes one) at a newer codec also writes every record at the new tag, but the chain shows nothing of it. If a crash leaves a `migrate` record with no snapshot after it, the next `open_migrating` with the same codec takes the snapshot and writes no second record. With a newer codec it writes a record of its own, from the crashed record's version. After a plain `open` and a write, the log still holds the old records, so `open_migrating` writes another record for the same version change: one logical migration can leave two records, each with its actor.

**Retention and a migration.** The migration's snapshot is a snapshot like any other: it applies the store's retention policy (`open_migrating` never changes it). Every version the policy keeps, not only the current one, is upcast and written at the new version, and the versions the policy drops are gone, as at any snapshot. The `migrate` record takes a sequence number but costs no history: the window of `last_sequences(n)` is counted from the sequence number before the record, so it keeps what a snapshot just before the migration would. The checkpoint is written at the migration snapshot's sequence number, as for any snapshot.

**Refusals.** An incompatible codec is `Incompatible` (`S0017`), a store with a version that no upcaster reads is `Schema` (`S0016`), an upcaster that refuses a value is `Content` (`S0004`), and a store newer than the codec is `Schema`. No `migrate` record or snapshot is written for any of these. `Migration` (`S0030`) is for an empty actor, a codec with no schema version, and a subject's record that was written at an older version: its value stays sealed under the subject key and a snapshot cannot upcast it, so `open_migrating` and a plain `snapshot` (and so `redact`) refuse until the record is written again with `put_subject`. These are refused before the torn tail is repaired and before a missing store or policy file is created. Subject records therefore never migrate by themselves: a store that holds one stays "needing a migration" until it is rewritten. A crash leaves a store that opens at every step: before the `migrate` record the store is as it was; once the snapshot is renamed into place the migration is done.

A build from before this release refuses a log that holds a `migrate` record (`S0004`), as for a redaction, and ignores the snapshot's `migrations` member: see [Older builds](#older-builds).

## History

`history` and `get_at` read the versions of a key that the store still holds. A version is a write or a delete (a tombstone): the sequence number of the change (its revision, `seq`), the operation (`put` or `delete`), the actor, the label and, for a `put`, the value. They are on a `Store` and on a `Reader`.

```
let grant = store.History.new(read, "notes/")      // may read the past of keys that start with notes/
let page = st.history(grant, "notes/a", 0, 50)     // newest first
let one = st.get_at(grant, "notes/a", 12)          // the version written at sequence 12
```

**It needs its own capability.** A program that can read the current record cannot read the past. `store.History.new(dir, prefix)` makes the capability from a directory capability that reaches the store, and a key prefix (empty for every key). `narrow(more)` makes one that covers fewer keys, never more. A key the prefix does not cover is `Denied` (`S0014`) and nothing is read. The capability is also tied to the store: a call reads the first record of the log in the capability's directory and compares its hash with the first record of the store it is called on, so a capability over another store's directory, or over an empty or other directory, is `Denied` too. (The comparison reads the log file once per call; history is not a hot path.) A call without the capability does not check at all. `oskac check` lists it as its own line, `History (past)`, for a function that takes one as a parameter, not as the directory inside it. A function that builds one with `store.History.new` and returns it shows only the directory capability it was built from. A function that gains a `History` parameter is a widening against an authority baseline (`oskac check --baseline`). A function that takes a `History` and narrows it shows the same line and gains nothing.

**Bounded, with a cursor.** `history(grant, key, before, limit)` gives at most `limit` versions, never more than 1000, newest first, that were written before sequence number `before` (`before` of 0 or below means from the newest). A `limit` below 1 is an empty page. `more` says that older versions remain, and `next` is the `before` to ask with for the next page. `get_at` finds the version written at exactly that sequence number, else `NoVersion` (`S0015`).

**A delete is a version.** `delete` writes a tombstone and keeps the earlier versions until a snapshot drops them. A tombstone is not a soft delete and not an erasure: see [Delete, soft delete, erasure](#delete-soft-delete-erasure). Do not assume that a `delete` removes anything from history.

**Labels join across versions.** A version's label as read is the join of its own label, the labels of every later version of the same key (a tombstone included) and the store's floor, the label of the capability that opened the store: the trust flag is untrusted if any of them is untrusted, and the classification is the highest. The history capability has no label of its own and adds nothing to the join. The join is computed when the version is read and never stored, so a later write at a higher label raises the label of every older version. A downgrade never shows older data below its class. The newest version has only its own label and the floor. The store has only `public` until it uses data classification (ADR 0029), and the floor is always the lowest label, so today the tests exercise the join through the trust flag; the classification and the floor are the same code with a higher rank.

**Actor.** `set_actor(name)` names who the later writes and deletes of this open store are by (a user, an agent). It is written inside the sealed record, so the file shows nothing, and a version carries it. A store that names no actor writes the records it always did, and its versions have an empty actor. The store does not check the name: it is whatever the program says, so the program that opens the store is responsible for it.

**A bound in memory.** Whatever the retention policy, the store keeps at most the newest 1000 versions of each key in memory, so a key that is written over and over with no snapshot cannot grow without limit; the oldest go first. `keep_versions(n)` lowers the bound for the open store (1 to 1000; it is not written to the files). The number of keys is not bounded: the live keys are already all in memory, and a deleted key's versions stay only until the next snapshot or reopen. There is no total budget yet.

**No format version for the actor.** The actor is an optional member of the sealed content of a record, and an optional member `actor` of a snapshot's record, written only when one was named. The readers ignore a member they do not know, and read a record or snapshot with none as an empty actor, so a log or snapshot written before history opens as it did and `format` stays 2 (ADR 0053 asks for a new version only when a reader would misread a file). A store that names no actor writes the bytes it always did. A store that does, read by a version of `oskac` from before history, reads without the actor. A test opens a log written before this change and one snapshot without an actor.

**What is retained, and where it is kept.** Versions are kept in memory while the store is open and are rebuilt when it opens: from the log after the last snapshot, and from the snapshot for the rest. The log's line format does not change (the actor is an optional member of the sealed content), and a snapshot's records gain an optional `actor`. Retention is applied at a snapshot, and the default policy keeps only the current version of each live key. So with the default policy, after a snapshot (in the same session or after a reopen) `history` of a live key gives one version, the current one, with its actor, and a deleted key has none: its tombstone goes with its older versions, as `changes_since` already says. Before the first snapshot every version since the log began is there. A policy that keeps more is chosen when the store is created: see [Retention policy](#retention-policy).

## Diff and restore

`diff(grant, key, from, to)` gives the two versions written at sequence numbers `from` and `to`, side by side: a `Diff` with `from` and `to`, each a `Version` as `get_at` gives it. **Labels apply to both sides.** Each side has its label as read, the join with every later version of the key, so the older side is never shown below its class, whichever order you ask in. The store does not compare the values, because a stored type need not be comparable: compare `from.value` and `to.value` in your own program. The errors are `get_at`'s for the first side that fails (`Denied`, `NoVersion`, and `Redacted` or `Erased` for a version with no body). `diff` is on a `Store` and on a `Reader`.

`restore(grant, key, seq)` writes the version that was written at `seq` again, **as a new write**: it gets a new sequence number, the old version stays in the log and in history, and nothing is rewritten. A tombstone restores as a delete. The new write carries the label of the version as read (its own label joined with every later version of the key) and never less than the label that a `put` through this store gets, so **a restore never lowers a label**. If an old trusted value was overwritten by an untrusted one, restoring the old value writes it untrusted: the restore is a decision of the program that holds the capabilities, not a way to wash a label. The actor is the store's own (`set_actor`), not the one who wrote the old version. `restore` needs two capabilities: the history capability that covers the key (else `Denied`) and this open store, which writes. A `Reader` has no `restore`.

`restore_if(grant, key, seq, expected)` is `restore` that writes only when the key is still at revision `expected` (`0` for a key with no record), as `put_if`; otherwise `Conflict` (`S0012`) and nothing is written. **Prefer it.** A restore usually follows a look at the current record, and a plain `restore` would silently replace a write that someone made after that look. Read `get_rev`, decide, and restore with the revision. `restore` is for a program that owns the key and wants the old version back whatever is there.

**Redacted and erased versions.** `get_at`, `diff` and `restore` (and `restore_if`) of a redacted version return `Redacted` (`S0018`) and write nothing; see [Redaction](#redaction). `Erased` (`S0019`) is not raised today: a subject's records have no versions in `history`, so there is no version of an erased subject to ask for.

**Restore under a store floor.** `restore` never writes below the store's floor, because it joins with the label a `put` through the store gets. Only the trust flag can differ today (every class is `public`, and the floor is the lowest label), so the tests pin the trust flag only; a floor above `public` is not expressible yet.

## Redaction

`redact(erasure, key, seq, reason)` takes the body of one older version out of what the store reads and out of the live files (ADR 0056). It is a method of `Store` and needs the erasure capability (`store.Erasure`, ADR 0057), which is a different authority from the history capability: reading the past does not let a program redact it, and redacting does not let it read. A `Reader` has no `redact`. `reason` is a `store.RedactReason`: `SubjectRequest`, `Legal`, `Mistake` or `Other`, a fixed code (`subject_request`, `legal`, `mistake`, `other`) and never free text, so the reason cannot carry the data that was removed.

```
st.set_actor("erin")
st.redact(erasure, "notes/a", 12, store.RedactReason.SubjectRequest)?
```

**What it does.** The version keeps its sequence number, key, operation, actor and label. `history` lists it with `redacted` true and no value. `get_at`, `diff`, `restore` and `restore_if` of it are `Redacted` (`S0018`, with `seq`) and write nothing: all four read the version through `get_at`, and a test covers each. The key's current value, its revision and `changes_since` are unchanged.

**It is a chain event with its actor.** A redaction appends one record to the log: the operation `redact`, the key, the target sequence number, the reason's code and the actor, sealed like any record. It takes a sequence number, so it extends the chain and shows in `describe().sequence`. **The actor is required**: `set_actor` must have named one, else `redact` is `NotRedactable` and writes nothing, and a log whose redaction record has no actor does not open (`S0004`), because the chain must show who redacted. `redactions()` on a `Store` or `Reader` lists every redaction of the store (`seq`, `key`, `target`, `reason`, `actor`; no body). `verify` counts them in `redacted` and does not call them damage.

**Ok means the body is out of the files.** The version's own line is not rewritten in place: its hash is the hash of its sealed text, and the next record links to it, so rewriting it would break the chain. (This deviates from the wording of ADR 0056, which has the line rewritten and marked; the coordinator amends the ADR.) So `redact` appends the record, marks the version, and then takes a `snapshot`, which drops the log's front, where the sealed body was. When `redact` returns `Ok`, neither `log` nor `snapshot` holds it. **The snapshot has the effect of any snapshot**: it applies the store's retention policy (see [Retention policy](#retention-policy)), so under the default every other version that is not a live key's current one goes too, and a deleted key's history with it. Redacted versions stay as marks (sequence number, key, operation, actor and label, no body), so they keep reading as `Redacted`. If the snapshot fails (`S0001`, `S0008`) after the record was written, `redact` returns that error: the redaction is in the log and the version is marked, and a later `snapshot` removes the body.

**The snapshot keeps the redactions.** A snapshot has an optional `redactions` member: for each redaction its record's sequence number, key, target, reason code and actor, and the redacted version's operation, actor and label. A store that never redacted writes the snapshot it always did. `redactions()` and `verify`'s `redacted` therefore survive snapshots and reopens. Each redaction adds a small entry that no later snapshot drops, so the member grows with the number of redactions.

**What cannot be redacted.** The key's current version (delete or overwrite the key, then redact the older version), a tombstone (it has no body), a version that is already redacted and a store with no actor are `NotRedactable` (`S0024`). A sequence number the key has no retained version at, including one that an earlier snapshot dropped, is `NoVersion` (`S0015`). Nothing is written for an error. Replay applies the same rules: a log with a redaction record of a version of another key, of a key's current version, of a version that is not there or with no actor is `Content` (`S0004`).

**A subject on hold.** `redact` of a key whose current record belongs to a subject on legal hold is `Held` (`S0026`) and changes nothing. Subject records have no versions in `history` today, so for any other subject `redact` does not reach them: it finds no version (`S0015`).

**Old bytes.** Redaction does not remove bytes from an earlier backup, and the file system does not overwrite freed blocks: a copy of the store taken before the redaction, and the blocks of the old log, still hold the sealed body, which opens with the store key. Only an erasure makes data unreadable in a backup: see [What erasure can and cannot do](#what-erasure-can-and-cannot-do).

**A crash.** A redaction is one appended and synced record, then the steps of a snapshot. A crash before the record's sync leaves a store without it (or a torn last line, which open drops); after it, a store with it, whose body may still be in the log until the snapshot's rename and trim. `crates/oska-run/tests/store_redaction.rs` crashes a run of puts, a redaction and the snapshot at every step: recovery opens, verifies, and never shows a version whose redaction was acknowledged. Redacting again after a crash is safe: it succeeds, or says that the version is already redacted or gone.

**The checkpoint.** In a store with a checkpoint, a log cut back to hide a redaction, or an older copy of `log` and `snapshot` put back with the body, is refused by the checkpoint (`S0010`). A store made before checkpoints has no such guard: someone who can write its directory can put back an older copy of both files together, and with them the body. A log cut without its snapshot does not open, because it no longer reaches the snapshot.

**No format version.** The record is a new operation in the sealed content, and the line format and the hash are unchanged, so `format` stays 2 (ADR 0053 asks for a new version only when a reader would misread a file; a build before this change refuses the record with `S0004`, "an unknown operation", and never reads it wrongly). A store with no redaction is byte for byte what it was, and a store written before redaction opens as before. The chain verifies without the key, as before: a redaction record is an ordinary line to it.

## Retention policy

A store's **retention policy** says which old versions a snapshot keeps. It is chosen when the store is created and cannot be changed or switched on later. `store.open` creates a store with the default, `Retention.current()`: only the current version of each live key, and nothing of a deleted key. `store.open_retaining(read, dir, key, codec, cp, retention, body)` creates one with another policy:

- `Retention.last_versions(k)` keeps the newest `k` versions of each key (1 to 1000). A tombstone counts as a version, so a deleted key keeps its tombstone and the versions before it. A redacted version is not counted: a key keeps `k` readable versions plus the marks of its redacted ones.
- `Retention.last_sequences(m)` keeps the versions written in the last `m` sequence numbers before the snapshot (at least 1), and always the current version of each live key.
- `Retention.per_class(rules, otherwise)` has a `ClassRule.new(classification, keep)` for each classification, with `Keep.Current`, `Keep.LastVersions(k)` or `Keep.LastSequences(m)`, and `otherwise` for the rest. A version's classification is its label joined with the later versions' labels, so a version never falls under a lower rule than it reads at. `Public` is the only classification the store has until it uses ADR 0029.

`describe().retention` (and the `retention` member of its JSON) shows the policy: `current`, `last 3 versions`, `last 100 sequences` or `per class: public = last 3 versions; otherwise current`.

**One policy for the life of the store.** Calling `open_retaining` on a store that already exists is fine only with the policy the store has. Any other policy, including one on a store made with `store.open`, is `Retention` (`S0025`), and so is a number out of range or two rules for one classification. `store.open` opens a store of any policy and uses the store's own. `store.open_with` (subject keys) cannot choose a policy yet: it creates a store with the default.

**The policy file.** The policy is the file `retention` in the store directory, sealed under the store key, so a change to its bytes does not open. A store with no file has the default, so a default store and a store made before retention have none. The file is not covered by the checkpoint: whoever can delete it, or put back an older copy, changes the policy that plain `store.open` uses for the next snapshot, and with the default policy that snapshot drops versions. `open_retaining` with the policy you expect refuses such a store with `S0025`, so a program that depends on its retention opens with it every time. Keep the directory's permissions as the store's.

**At a snapshot.** A snapshot is the only place where versions are dropped. It writes the snapshot beside the old files, writes the signed checkpoint at the snapshot's sequence number, and only then renames the snapshot into place and drops the log's front, so a crash at any step opens, and a store that was cut or rolled back after a snapshot is still refused by its checkpoint. The versions the policy keeps are written in the snapshot, sealed with it, in an optional member `versions`; a default store writes the snapshot it always did. Each kept version keeps the label it reads at, joined with every later version's, even when a later version is dropped. A build from before retention ignores the member and the file, so it reads only current versions and its next snapshot drops the rest. A redacted version always stays as a mark, and `redact` takes its own snapshot, so it applies the policy as of the redaction record's sequence number.

`history`, `get_at`, `diff` and `restore` read only what is kept: a dropped version is `NoVersion` (`S0015`), the same as one that never existed. Retention drops versions from the files and from memory. It does not remove the old bytes from a backup taken earlier or from freed blocks.

## Labels and trust

Each record has a label: a classification and a trust flag. The label is in the header, and the header is authenticated data. A label that someone edits in the file makes the record not open.

- **Classification.** It is `public` for every record today. The store does not use [data classification](classification.md) (ADR 0029) yet. A later level is a new name in the same field. A store that finds a name it does not know says `Content` (`S0004`).
- **Trust.** `store.Codec.new` writes `untrusted` records, and their text comes back as untrusted text. Use it for text that came from outside the program. `store.Codec.validated` writes `trusted` records. Use it only when `from_value` checks every text that it returns. The check runs again on every read, so an edited file cannot make a trusted value.

The trust is a property of the codec, not of the store. You can open one directory with different codecs, and each record has the trust of the codec that wrote it. A trusted record that fails `from_value` is `Content` (`S0004`).

`label(key)` gives a record's label. It has `classification_name()` and `is_trusted()`. A read gives the higher of the label of the record and the label of the capability that opened the store, never lower than either. The capability has no classification today, so the record's own label is what you get. Nothing in the store lowers a label.

## Queries and scan budgets

A query is built from the fields of the record type, as functions. There is no query text.

```oska fragment
fn show_blue(io: Stdout, items: store.Reader<Item>) -> Result<(), IoError> {
    let q = store.Query.all().int_ge(|i: Item| i.qty, 5).text_starts_with(|i: Item| i.name, "blue")
    match items.scan(q, 100) {
        Ok(rows) => {
            for row in rows {
                io.println("{row.key}: {row.value.name}")?
            }
        }
        Err(e) => io.println(e.message())?
    }
    Ok(())
}
```

The conditions are `int_eq`, `int_ne`, `int_lt`, `int_le`, `int_gt`, `int_ge`, `text_eq`, `text_starts_with` and `text_contains`. Conditions join with "and". `a.or(b)` matches a record that `a` or `b` matches, and `q.not()` matches a record that `q` does not (`Query.all().not()` matches none). Each side of `or` and `not` keeps its own "and" conditions, and a condition added after them applies to the whole. A query only chooses rows: each row keeps its label, and its text stays `Untrusted`. A field that the record does not have is a check error (`E0227`) that names the nearest field. A value of the wrong type is `E0220`.

Order rows with `order_by_int(field, descending)` or `order_by_text(field, descending)` (text by code point; rows that tie keep the order they were first written, except after a merge). `scan_page(query, budget, limit, after)` gives a `Page` with at most `limit` rows in `rows` and, in `next`, a `Cursor` for the next page (`None` after the last); pass `None` as `after` for the first page. Pages are stable while the store does not change. A `limit` that is not above 0, or is over `budget`, and a store with more live records than `budget` fail with `StoreError.Budget` and no rows.

`scan(query, budget)` gives `Row` values in the order that their keys were first written. A `put` of a key that has a record keeps its place, and a `delete` followed by a `put` moves the key to the end. **After a merge the order changes** (see [merging segments](#merging-segments)): a key that a merge dropped older records of moves to the place of the record that was kept. A `Row` has `key`, `value` and `label`.

Every scan takes a budget. The budget counts the live records that the scan would examine. It does not count the rows that the scan returns. If the store has more live records than the budget, the scan gives `StoreError.Budget` (`S0006`) and reads nothing. This is an error value, so add an arm for it when you match every `StoreError`. A scan that matches no record is not an error.

A scan reads every live record, so scan time grows with the size of the store. For equality, declare a hash index inside `store.open`: `st.index_text("name", |i: Item| i.name)` or `st.index_int("qty", |i: Item| i.qty)`. It is built from the records at that moment and kept up to date by `put` and `delete`. It lives only in memory and is never written, so declare it in every `open` that needs it: a damaged file cannot make an index lie, because the log is checked before the index is built. `st.scan_text("name", value, query, budget)` and `st.scan_int("qty", n, query, budget)` give the rows whose indexed field equals the value and that `query` also matches, with the labels a scan gives. Their order is the order the rows entered the index, not the order of their first write. The budget counts the candidates the index gives. A name that was not declared gives `StoreError.NoIndex`. A `Reader` from `read` has no index; one from `Store.read_only` has the writer's.

To see what a query would do before you run it, call `explain(query, budget)` (or `explain_text(name, value, query, budget)` and `explain_int(name, n, query, budget)` for an index). It returns a `Plan` and runs nothing: it reads no record body and writes nothing, because it works from the counts the store keeps in memory. A `Plan` has `access` (`scan` or `index`), `index` (`none` for a scan), `budget`, `estimate` (the records the run would read), `conditions`, `ordered` and `would_fail` (the `StoreError` the run would give, such as `Budget` for a query over its budget or `NoIndex`). `line()` prints it on one line and `to_json()` as JSON; both are a fixed size and hold no key, value or label. The estimate is an upper bound on records read, not on rows returned. `explain` covers the three reads it is named for, `scan`, `scan_text` and `scan_int`; there is no plan for `scan_page`, `scan_range_int`, `scan_range_text` or `scan_ordered`. A plan shows at most 64 bytes of an index name: a longer one is shown as `(a name of N bytes)`.

For ranges and order, declare an ordered index: `st.index_ordered_int("qty", |i: Item| i.qty)` or `st.index_ordered_text("name", |i: Item| i.name)`. It is a sorted list searched by binary search (ADR 0033), rebuilt on open and never written, like the hash index. `st.scan_range_int("qty", lo, hi, query, budget)` and `st.scan_range_text(...)` give the rows whose field is from `lo` to `hi`, both included, ascending by field and then key, that `query` also matches; the budget counts the entries in the range. `st.scan_ordered("qty", query, budget, limit, descending, after)` gives one `Page` in index order, walking from the start (or the end) and stopping at `limit` rows, so it does not read every record; the budget counts the entries it examines, and the query's own `order_by` is not used. A `put` or `delete` moves the entries after the record's place, so it costs time in proportion to the size of the index, while a range or a page finds its start in O(log n). The same labels apply as for a scan, a `Reader` from `Store.read_only` has the writer's ordered indexes, and a name that was not declared gives `StoreError.NoIndex`.

## Canonical export

`export()` on a `Store`, and `export(codec)` on a `Reader`, give the live records as one `store.Export`; `export_scope(prefix)` (`export_scope(codec, prefix)` on a `Reader`) gives only the records whose key starts with `prefix`. A `Reader` has no codec of its own, so it takes the one that wrote the records. `Export` has `content`, `hash`, `records` (how many records `content` holds) and `omitted` (how many records under the scope it left out, see below).

`content` is canonical JSON in the style of RFC 8785: one line, no whitespace, every object's members in the order of their keys (also inside a record's value, whatever order the codec wrote them), strings escaped as `json.encode` escapes them. It holds `format` (`oska.store.export.v1`), `records` and `scope` (the prefix, or `null` for the whole store). Each record is `key`, `label` (`classification` and `trust`, the label a read gives) and `value`, and the records are in the order of their keys. `hash` is the SHA-256 of `content` in lowercase hex. The export holds the state, not the log: two exports of one state are byte-equal, however the records were written, and so are their hashes. So the hash covers the live records, the scope and the format, and nothing else: not the log's head or its sequence number, not a record that was deleted or replaced, and not the store's mode or key. It is a stamp of what the export holds, not an identity of the store.

It differs from RFC 8785, and is not a conforming implementation of it. Keys sort by code point, where RFC 8785 sorts by UTF-16 code unit: the orders agree for every key without a character above U+FFFF. Numbers are written as the codec wrote them, where RFC 8785 serialises a number as ECMAScript does, so a codec that writes `1.0` and `1` for one value gives two exports. Strings are escaped as `json.encode` escapes them.

A record sealed under a subject key (`put_subject`) is not in an export, whether or not its subject is erased, and the hash does not show it. `omitted` counts those records under the scope, so a program that needs a whole-store stamp checks that it is `0`. `omitted` is not part of `content` or of `hash`.

## Snapshots

A snapshot is taken by policy, and you can also call `snapshot()` inside `store.open` yourself. `snapshot_compressed()` writes a smaller one; see [compression](#compression).

The policy: a `put` or `delete` takes a snapshot by itself once 1,000 records, or 1 MiB of log lines, were written since the last one, whichever comes first. It runs after the write is durable and acknowledged, in the order below, so a crash at any step opens to a prefix of the acknowledged writes. A snapshot that fails (a record is too large for a snapshot line, or the disk refuses) does not fail the write: the store stays valid, the log keeps growing, and the count starts again from zero. `st.snapshot_after(records, bytes)` changes the limits for this `open`; `0` turns a limit off, so `st.snapshot_after(0, 0)` takes no automatic snapshot. The count starts from the records that the open replayed, so a program that opens often and writes a little still reaches the limit. **The policy is on in `open_large` too**, and a snapshot removes the closed segments (see [stores larger than memory](#stores-larger-than-memory) for what that does to a large store and its readers). The limits come from the open cost: about 0.33 ms a record (3.3 s to open a log of 10,000 records, `OSKA_BENCH_ONLY=store scripts/bench-native.sh`, which turns the policy off), so the replay of the log after the snapshot stays under about a third of a second. `OSKA_BENCH_STORE_PHASES="grow open_grown"` measures the policy: 1,000 and 10,000 puts over 100 keys, then an open, took 58 ms and 51 ms to open.

`snapshot()` writes every live record, with its own label, and the older versions that the store's [retention policy](#retention-policy) keeps, to the file `snapshot` as many lines (format version 3 or later). The first line holds no record: it says how many lines the snapshot has and how many records follow, and it holds what a snapshot has besides its records: the older versions the policy keeps, the redactions, the keyring events, the records that a hold keeps and the migrations (a snapshot that has any is in format 6). A subject's record is a line of its own, as it is in the log, with its value still sealed under the subject's key, so erasure reaches it; an erased subject's record has no line. Each other line holds one live record and is sealed on its own, under keys of its own, with the line's number, the number of lines, the snapshot's sequence number and link to the log, and the hash of the line before it in the authenticated header. So a line can be checked alone, and a line that is changed, dropped, repeated, moved, or taken from another snapshot fails at that line. It writes `snapshot.tmp` a line at a time and syncs it after the last line; writes the signed checkpoint at the snapshot's sequence number (a store with a checkpoint); renames the snapshot and syncs the directory. Only then does it replace the log with the last record, or drop the closed segments. A crash before the checkpoint leaves the old files, and a crash after it leaves a checkpoint that the old log satisfies too. The next open reads the snapshot and only the records after it. `Reader.opened()` says how a store opened: `snapshot`, `log`, or `log (the snapshot is damaged: ...)`.

A snapshot written before format 3 is one sealed line, and it still opens and gives the same records; the next `snapshot()` writes the new shape. A snapshot that does not check falls back to the whole log, if the log still starts at record 1. In that case `opened()` says so, and names the snapshot's line when it knows it (`log (the snapshot is damaged: line 3: ...)`). If the front of the log was dropped and a line of the snapshot does not check, the open fails with `StoreError.SnapshotLine` (`S0032`), which names the line (`line()`, counted from 1, and the message `store: corrupt snapshot: line 3: ...`), and shows nothing. If the snapshot and the log do not agree, or the snapshot is missing or is a one-line snapshot that does not check, the open fails with `StoreError.Snapshot` (`S0005`). A store whose log is empty (nothing was ever written) writes no snapshot.

After a snapshot, the old records are gone from the files: a log of one `log` file holds only its last record, and a log in segments drops its closed segments and keeps the active one, whose covered records the next open skips. Without a snapshot the log only grows: a `put` or a `delete` adds a line. What an older version is worth to a program is the retention policy's to say: the default keeps none, and `history`, `get_at`, `diff` and `restore` read what a policy keeps (see [Retention policy](#retention-policy)).

## Segments

The log is a run of files (ADR 0054). The writer appends to the active segment. Before it writes a record, it checks the active segment's size: at 4 MiB or more it syncs it, writes the record to a new file, `log.` and the 12-digit number of that record (`log.000000000006`), syncs that file and then the directory, and the new file is the active segment. A closed segment is never written again. The first segment of a store is the file `log`, whatever record it starts at; a store of one `log` file, from before segments, is one segment. `st.segment_after(bytes)` sets the size for one `open` (the default is 4 MiB; it is not kept in the store, and `describe` does not show it).

Open reads the segments in order, `log` first, as one log through the chunked reader, and every check of the log holds across them: the sequence number and the hash chain run unbroken from the last record of one segment to the first of the next. A segment whose first record is not the one its name says, or not the one after the segment before it, a closed segment that is empty or ends in a cut line, a line longer than a line the store writes, and a missing segment are `S0002` with the line (see [crashes and damage](#crashes-and-damage)) where the log stops continuing. A segment whose records a merged one before it holds whole is stale (see [merging segments](#merging-segments)); the newest file is never one, because a writer removes stale files and would then append to a file that is gone, so a store whose newest file lies inside the segment before it (the active segment was deleted and an older copy put back) is `S0002` for a writer and a reader, and nothing is removed. A torn last line is dropped only in the last segment, as before. The signed checkpoint is checked against the last record across all segments, so a store with its last segments taken away is `S0010` in a protected store; one with no checkpoint reads the shorter history, as for a log cut at a record boundary. The checkpoint is signed on every commit, so it is always at a segment boundary when a segment closes.

The format version does not stop an older build from reading a segmented store as a shorter log: segments are not marked by a version, because a closed segment is never written again and so cannot carry one. An older build reads only the file `log`, and a store that rolled into `log.<n>` looks to it like a shorter history (an older build that writes to it forks the log); only the checkpoint of a protected store catches that. Do not open a store with an older build after a newer one wrote it. A crash while a segment closes leaves the old segment, and perhaps an empty or cut new file, which open takes (the cut line is dropped, an empty last segment is the active one). A snapshot removes the closed segments, oldest first, syncing the directory after each removal so that a crash leaves the newest run and never a hole, and keeps the active one whole; a store whose log is the one `log` file still replaces it with its last record. A file in the directory that is not exactly `log` or `log.` and 12 digits (`log.tmp`, for one) is not a segment and is left alone.

Not built yet from ADR 0054: the sealed segment header. The merge is built, see [merging segments](#merging-segments), and the offset index and hint files are built, as an opt-in: see [stores larger than memory](#stores-larger-than-memory) and [hint files](#hint-files).

## Merging segments

`st.merge()` replaces the closed segments by one that holds only the records still live, so the dead ones (a key's older versions, a deleted key) stop costing disk and open time. It returns `Ok(Merged)`: `segments` (the closed segments it replaced, `0` when it found nothing to do), `kept`, `dropped` and `blocks`. Nothing runs a merge by itself: call it, for example after a snapshot policy would not help (the snapshot drops every closed segment, a merge keeps the history that is live). It merges all the closed segments and never the active one, so a store with no closed segment, or with one and nothing to drop, is left as it is. `merge()` is for a Sealed store: in an Authenticated or a Plain store it is `S0033` and writes nothing (see [modes with segments, queries, merge and reads on demand](#modes-with-segments-queries-merge-and-reads-on-demand)).

The live records are copied as they were written: the same line, sequence number, seal and link, never opened or sealed again. A run of dropped records becomes one sealed **skip line** that holds the run's first and last sequence number and the hash at its end, and says nothing of what the records held. The next record's link is that hash, so the chain, the sequence numbers and the signed checkpoint check over a merged segment exactly as over the segments it replaced; a skip line is sealed under the store key, so nobody without the key can turn a live record into one. Open reads a skip line as the records it stands for, and `verify` does too. The checkpoint is at the end of the log (at most one record behind), which is in the active segment or just after the closed ones, and the active segment is never merged, so a merge never changes the record the checkpoint names and writes no checkpoint. For the same reason `merge()` returns nothing merged, and writes nothing, when the active segment is empty (a crash while a segment closed): the checkpoint could then be at the last closed record. A store cut or a merged segment taken away or edited is refused as before (`S0010` for a cut, `S0005` or `S0002` for a missing or broken segment).

A `delete` that is a key's last record is dropped only when nothing before the run can bring the key back: the run starts at record 1 and there is no snapshot. Otherwise it stays. The record the snapshot ends at is kept even when it is dead, so that open can compare it with the snapshot (otherwise a skip line would stand for it and the store would not open).

A batch (see "A batch") is one line for several keys, so a merge keeps it whole and unopened, and counts it as live even when some of its writes are shadowed by later records. A run that holds a batch drops no `delete`, because the batch it keeps may still hold a write of the key that the `delete` hides. `Merged.kept` counts a batch as one record.

Order and crashes: write `merge.tmp`, sync it, rename it over the first closed segment (the merged segment is named by its first record, which is the first closed segment's), sync the directory, then remove the other inputs oldest first with a directory sync after each. A crash before the rename leaves the inputs and a `merge.tmp` that is never read. A crash after it leaves the merged segment and some inputs that it holds whole: open does not read a segment whose records lie inside the one before it, but it checks every line of one (hash, seal under the store key, sequence number, link) and refuses the store with `S0002` or `S0003`, removing nothing, if one does not check or runs past the merged segment; an empty one is refused as an empty closed segment is. `verify` checks such a segment line by line as open does. The next writer removes the checked ones and `merge.tmp`. Every crash opens with every live record.

**Blocks.** The merged segment is described as blocks, `Merged.blocks`: a block is a run of live records of one label, ended when the label changes and at a skip line, with its first and last sequence number and its label. A merge never puts two labels in one block. ADR 0054 also ends a block when the writer changes; the merge does not split on the actor a record names (`set_actor`), so the label is the whole rule. The block rule is a reported property of the merge, checked by its tests, not something the files enforce: neither [compression](#compression) nor `export` takes its units from `Merged.blocks`.

**A merge changes the order that `scan` gives.** A scan gives the keys in the order of their first write among the records that are left. A key that a merge dropped older records of (a `put` over an earlier `put`, or after a `delete`) moves to the place of the record that was kept, because the dropped records are not there to put it earlier; a key whose first record was kept keeps its place. So the order of a store before and after a merge can differ, and `order_by` ties (which keep the first-write order) differ with it. Order that matters belongs in a field of the record, with `order_by_int` or an ordered index.

A merge needs the store key and the directory capability the store was opened with, and a protected store needs nothing more. In a store opened with `open_large`, the offsets of the live records are updated in the writer's index. A reader made before a merge by `read_only` or `read_large` reads from files the merge removes or changes: the merged segment keeps the name of the first input (`log` or `log.<n>`) and the other inputs are removed, so a record that lived in a removed segment is `S0001` (the file is gone), a record of the first input finds other bytes at its old place and is `S0002` (its hash is not the one the open saw), and a record of the active segment, which a merge never touches, still reads. No read gives another record's value. It is not the typed error `Merged` that ADR 0054 plans (not built): reopen the reader after a merge, as after a snapshot. Not built: a policy that merges by the share of dead records, and a merge of part of the closed segments.

A merge and hint files (ticket #1098): a merged segment has skip lines, which a hint does not describe, so a merged segment has no hint file and open on demand reads it in full (it holds only live records and skip lines, so that costs about the live records). `merge()` removes the hint files of the segments it replaces before it renames the output, and a writer's open removes the hint of a segment a crash left stale. A hint left from before a merge, beside the output of the same name, fails the size and last-record check and is ignored.

## Stores larger than memory

`store.open`, `store.read` and the other opens hold every live value in memory, so a store is as large as that memory. For a store whose live records do not fit, open it with `store.open_large(read, dir, key, codec, cp, body)`, `store.open_large_unprotected(...)`, `store.read_large(read, key, codec)` or `store.read_large_protected(read, key, codec, cp)`. They take the same arguments as the ones without `_large`, check the log, the snapshot and the checkpoint as they do (every record is read, its seal opened and its value decoded once), except that a closed segment with a valid hint file is not read, which is faster but means open no longer finds damage to a record that no live key points at (see Hint files below; `store.verify` still finds it; `store.upgrade`, `replace_key` and `recover_key` read on demand but use no hints and check every record), and then keep for each live record only its key, its label and **where its line is**: the file, the byte it starts at, its length and its sequence number. The value is dropped after the check. Memory then grows with the number of keys, not with the size of the values (ADR 0054). The files are the same as the other mode writes, so a store can be opened either way from one run to the next. The open on demand is for a Sealed store: an Authenticated or a Plain store is refused with `S0033` (see [modes with segments, queries, merge and reads on demand](#modes-with-segments-queries-merge-and-reads-on-demand)).

Three things to know before using it:

- **A large store should call `st.snapshot_after(0, 0)`.** The snapshot policy (1,000 records or 1 MiB, see [snapshots](#snapshots)) is on in `open_large` as in `open`. A snapshot rewrites every live record, so on a large store it is a million lines of work every thousand puts, and it deletes the closed segments, so it breaks every `Reader` that was made before it with `read_only()` or `read_large` for a record in a closed segment (`S0001`: the file is gone). Turn the policy off and merge instead, or accept that readers reopen the store after each snapshot.
- **`get` hides a failed read.** In a store opened on demand `get` gives `None` for a record that does not read or does not check, the same as for a key with no record, so tampering looks like "not found". Use `try_get`, which gives `Err`, wherever the difference matters. A `get` that does not swallow the error is deferred (follow-up #1186).
- **A read does not check the records of a hinted segment that no live key points at**; `store.verify` does (see [hint files](#hint-files)).

A read goes to the file when it needs a value, with one ranged read (`DirRead.read_bytes_at`) of that line. It is checked as a replayed record is: the hash of the line, its sequence number, its seal, that it is a `put` of the key asked for, that its hash is the one the open saw for that line (the index keeps each line's 64-character hash, which is part of what a key costs in memory), that its label is the one the open indexed (the label never comes from the file at read time), and that its value is of the store's type. A line of the snapshot is checked as the snapshot checks it (its hash and its seal, with its line number, the number of lines and the snapshot's sequence number and link). The link to the record before it is not checked again: open checked the chain (every record, except the interior of a hinted segment, whose first and last records and size the hint is checked against), and the line's hash, which names its whole body and so its link, is compared with the one the open saw, so only the line the open checked passes. A line that is valid and sealed but is not that line, such as one from an older copy of the directory or from a fork of the history with the same key, label and sequence number, is refused (`S0002`, or `S0032` for a snapshot line). A byte changed in a file after the open is therefore an error on the read that needs it, never a changed value: `S0002` for a hash, a sequence number or a place that is not the record's, `S0003` for a seal, `S0032` for a snapshot line, `S0001` when the file is shorter or gone.

- **Large-mode callers use `try_get`.** `try_get(key)` gives `Result<Option<T>, StoreError>`: `Ok(None)` when there is no record, `Err` when the read fails or does not check. `get(key)` keeps its type and gives `None` for a record that does not read, as for one that is absent (the second point above).
- A scan, a page and an indexed scan read the records they examine one at a time; they return `Err` for a record that does not read. Their budget counts records, as before: a scan of a store of more records than the budget is refused before any record is read, so a query cannot read more records than the caller allowed. It does not count bytes.
- A hash or ordered index is built, when declared, by reading every record once (one at a time, so the memory held is the index); the index itself lives in memory as before. If a record does not read, the index is not built and a scan through it says why (the error of the record) instead of `S0031`.
- `put` reads the record it replaces only when an index is declared, and before it writes anything: a record that does not read refuses the write.
- `snapshot()` reads each live record and writes it, one at a time, so a snapshot of a store larger than memory needs no more memory than the keys. A snapshot does that for every `snapshot_after` limit (see the first point above), so a large store sets `snapshot_after(0, 0)`.
- A `Reader` from `read_large` holds the key schedule and the directory capability to read with. It knows the set of records as they were at open and reads each value from the files when it is asked, not from a copy taken at open: a writer that takes a snapshot removes the closed segments it reads from, so a large reader must not be used while a writer snapshots the same store, and a reader that does not reopen after a snapshot gets errors (see the next point).
- `Store.read_only()` copies the index of places. A reader made that way, or kept after the writer goes on, reads from the files as they are when it reads, so a later `put` of the writer that takes a snapshot (by the policy or by `snapshot()`) removes the closed segments under it, and its reads then fail with `S0001` (a file that is gone). Use such a reader only while the writer does not snapshot, or open a new one after each snapshot.
- `store.describe` reads on demand, so it no longer holds the values.

What it costs: a `get` is one file read and one decryption, instead of a lookup in memory, and open reads and checks every record of a segment that has no valid hint file, so open time for such a store is unchanged; with hint files it follows the keys the closed segments touched, and the last segment (see Hint files). The key index (key, label and place of each live record) must fit in memory. The memory limit test is `crates/oska-run/tests/store_offset_memory.rs`.

## Hint files

**With hint files, `open_large` and `read_large` no longer detect damage to a record that no live key points at** (an older version of a key, a deleted key's record, in a closed segment that has a hint): open does not read it. Run `store.verify` to read every record. Every record a live key points at is still checked when it is read.

A store opened on demand (`open_large`, `read_large` and their variants) learns where each live record is by reading every record of every segment, unless a closed segment has a **hint file** beside it: `hint.` and the 12-digit number of the segment's first record. The hint says, for each key the segment touched, where its record's line is (byte, length, sequence number, the line's hash) and its label, or that the key was deleted. Open applies it instead of reading the segment, so its cost for that segment is about the number of keys the segment touched, not the number of records. `store.open` and `store.read` keep every value in memory and read every record, so they ignore hints, and `store.upgrade`, `store.replace_key` and `store.recover_key`, which read on demand to check a store larger than memory, read every record too (they sign a checkpoint at the head and must not skip the interior of a segment).

A hint is a cache and decides nothing:

- It is sealed under the store key, line by line, and holds no value. The keys and labels are inside the seal; what is in the clear is record numbers, byte counts and line hashes, which the log shows already. A hint file is therefore no more sensitive than the log, and a program that cannot read the log's keys cannot read a hint's.
- Open uses it only if every line opens and chains to the one before, it is the hint of this segment as it is now (the segment is as many bytes as the hint says), and the segment's first record links to the head so far and its last record is the one the hint names, both read and checked in full as every record is. Otherwise it is ignored and the segment is read in full, and the next writer makes a good one.
- The last segment is never skipped, so the tail of the log, the chain into it and the checkpoint of a protected store are checked as always: a hint cannot make a cut or an older copy of the directory pass.
- A read through a hint is checked again on demand: the hash of the line, which the hint held, its sequence number, its seal, its key and its label. A hint that points at the wrong place gives an error from `try_get`, never another record's value.

What a hint does not give: a record of a hinted segment that no live key points at (an older version, a deleted key's record) is not read at open, so damage in it is not found by open. `store.verify` reads every record, hints or not, and finds it. A person who holds the store key and can write the directory could also write a hint that names other records inside a segment than the ones it holds; they could already write a whole store, and a protected store's checkpoint still binds the chain's head.

A writer opened on demand (`open_large`, `open_large_unprotected`) keeps a hint when it closes a segment it has watched fill, and when it opens it makes one for each closed segment that has none or whose hint did not check. Every writer's open removes hint files that stand for no closed segment, but `open` and `open_unprotected` make none, at open or when a segment closes: they read every record and use no hint, so a hint made by them would cost a second read of each closed segment and hold its keys for nothing. A snapshot removes the hints of the segments it removes. On one x86_64 Linux machine (`scripts/bench-native.sh`, phases `open_seg_kK` and `open_seg_kK_nohint`, 10,000 puts over K keys in segments of 256 KiB, no snapshot, best CPU time of 3 runs) an open on demand took:

| Keys (records per key) | With hint files | Without | Gain |
| ---------------------: | --------------: | ------: | ---: |
| 50 (200) | 287 ms | 2474 ms | 8.6x |
| 100 (100) | 428 ms | 2486 ms | 5.8x |
| 500 (20) | 1297 ms | 2377 ms | 1.8x |
| 10,000 (1) | 1668 ms | 2549 ms | 1.5x |

The gain depends on how many records a key has: a hint saves reading the records a segment holds beyond the keys it touched, so with one record per key a hint saves little (a hint entry costs about what the record's line costs to index, and only the sealing and decoding of the value is saved). The last segment is always read in full, which is part of every figure above. A hint is written to `hint.tmp`, synced, renamed and the directory synced, after its segment is durable; a crash at any step leaves a store that opens. A reader never writes one.

Two costs and a limit of the writer's side. The writer keeps, for each key written to the active segment of a store opened on demand, one entry until the segment closes (about a kilobyte a key by the interpreter's meter, at most the records of one segment, 4 MiB by default; `segment_after` lowers it); a store opened in memory keeps none and so makes no hint when it rolls (the next writer opened on demand makes it, from the same records: the two ways give the same bytes, with the highest format version of the segment's records in the hint). A hint is written in lines of at most about 256 KiB of entries, so a segment of many long keys is several lines, each under the 8 MiB a JSON line may have; a hint entry holds a key and about 250 bytes more than the record's own line does, so a key within that of the 8 MiB limit of a line cannot be hinted: the segment gets no hint file, each open reads it in full, and every writer open tries again (the failure is not remembered between processes).

## Compression

Compression is off. A program asks for it in two places, and nowhere else is anything compressed: `st.snapshot_compressed()` writes a snapshot with its records compressed, and `st.batch_compressed(writes)` writes a batch with its writes compressed. `snapshot()` and `batch(writes)` do not compress. The log's own records, the ones `put` and `delete` write, are never compressed. The codec is `std.block`, an LZ4-style block codec written in Oska.

The rules (ADR 0055):

- **The unit.** The text goes in compression units of at most 64 KiB of input (its decoded size). A record over that goes in a unit of its own.
- **One label, one writer.** A unit never mixes records of different trust or classification, or of different writers. A snapshot's units each hold one label; a batch is one record with one label, so its units do too. A store has one writer at a time. Compression of data an attacker can influence next to a secret leaks the secret through the size of the output, so a unit never holds both.
- **The size bound.** Each unit carries the size of its text. Opening decompresses with that size as the bound and refuses a unit that gives any other size. In a Sealed store the seal authenticates the size. In a plaintext store the size is only in the clear, and someone who rebuilds the hash chain can pick it, so a size above 8 MiB (`json.MAX_LENGTH`, the most a record holds) is refused before anything is decompressed. A damaged or forged file cannot make a decompression bomb in any mode. A bad snapshot unit damages the snapshot (see [snapshots](#snapshots)); a bad batch unit is `S0004`.
- **In the snapshot of many lines** (spec #1045) a compressed snapshot has one line for each unit in place of one for each record, and its first line counts the units. Each line is sealed on its own, so the snapshot is still read and checked a line at a time, and a unit that does not check is found at its line. A store opened on demand keeps, for each record of a unit, the place of the unit's line, and a read of the record reads that line, decompresses it and takes the record out (at most 64 KiB, the unit).
- **Reads are the same.** A store opens and reads the same with and without compression. The log may hold compressed and plain batches, and a later `snapshot()` or `snapshot_compressed()` replaces either kind of snapshot.

The saving is the data's, so it is measured and not assumed (ticket #1109, `scripts/bench-native.sh`, the setup of [choose a mode](#choose-a-mode), 10,000 records):

| What | Plain text | Compressed | Saved |
| --- | ---: | ---: | ---: |
| A batch in a plaintext store | 722,163 bytes | 322,723 bytes | 55% |
| A batch in a Sealed store | 1,425,721 bytes | 626,841 bytes | 54% |
| A snapshot in a Sealed store | 1,914,239 bytes | 550,587 bytes | 71% |

A compressed Sealed store opens in 33.5 us a record against 220.5 us for an uncompressed one, because it reads and decrypts about a quarter of the bytes. A batch of 100 writes is about 20 KiB, one unit, and the codec's window is at most 64 KiB, so a larger unit would not compress better. Dissimilar or very small writes save less. When not to compress: when the records are tiny or random, or when you want the log's lines to stay readable in a plaintext store. The tests are `crates/oska-run/tests/store_compress_snapshot.rs` and `store_compress_batch.rs`, both with a forged size field.

## Limits and when to leave

The store is for data that one program owns: settings, notes, a work queue, an agent's memory, and, opened on demand, a log of a few hundred thousand records. Each limit below has a number, from a constant in `std.store` or from a measurement. The figures come from one machine, this one: x86_64 Linux, 4 cores, a native executable (`oskac build`), a small record (an integer and one short text, about 400 bytes as a log line), the disk of a container. They are a guide, not a promise: measure your own with `scripts/bench-native.sh`.

**Measured: the in-memory modes, protected** (`store.open`; best CPU time of 1 run, with other work running on the machine; `snapshot_after(0, 0)`, so an open reads all N log records):

| Workload | 1,000 records | 10,000 records |
| --- | ---: | ---: |
| `put` of N new records, one sync each | 25 s | 290 s |
| open a store of N records (`store.read_protected`) | 0.40 s | 3.3 s |
| `scan` over N live records, with the open | 0.37 s | 3.1 s |
| one `put` and a `snapshot`, with the open | 0.88 s | 8.4 s |
| 1,000 or 10,000 `put`s over 100 keys, then an open | 24 s, 58 ms | 299 s, 51 ms |

`OSKA_BENCH_ONLY=store scripts/bench-native.sh 1` prints this table (`OSKA_BENCH_STORE_SIZES="1000 10000"` is its default). **A put into a protected store costs about 25 to 30 ms, not half a millisecond.** The checkpoint of ADR 0053 signs every commit with ed25519, and a signature costs about 23 ms of CPU in a native executable (100 signatures took 2.3 s), so a program gets about 35 protected writes a second. Without the signature a put costs about 0.8 ms (the large-store figures below). An earlier version of this guide and ADR 0054 gave 0.48 ms for a put and 0.25 ms for an open; that was the figure before the checkpoint, and it is why a store of 10,000 records now takes 5 minutes to fill. The open figure of this guide is 0.33 ms a record, from the 10,000-record row.

**Measured: a store on demand at 1,000,000 records.** `OSKA_BENCH_STORE_LARGE="1000000" OSKA_BENCH_ONLY=store OSKA_BENCH_STORE_SIZES="" OSKA_BENCH_STORE_PHASES="" scripts/bench-native.sh 1` runs it; it is an opt-in, because it takes about 50 minutes and 800 MB of disk. The run below was one run of each phase on this machine: 1,000,000 puts over 500,000 keys (so half the records are dead), opened with `open_large_unprotected` with no snapshot, in segments of 4 MiB (97 closed segments), with the hint files, and no checkpoint, because a protected put would take 7 hours at 25 ms. The store was created by one protected put and its marker removed, as a program that opens `open_unprotected` would find it.

| Workload | CPU time | Wall time | Per record (CPU) |
| --- | ---: | ---: | ---: |
| `put`, 1,000,000 records | 789 s | 1282 s (21 min) | 0.79 ms |
| open on demand, with the hint files (`read_large`) | 167 s | 169 s | 0.17 ms |
| open on demand, hint files removed | 270 s | 274 s | 0.27 ms |
| `scan` over the 500,000 live records, with the open (finds 10) | 389 s | 396 s | 0.39 ms |
| `merge()` of the closed segments (drops about half) | 775 s | 786 s | 0.77 ms |

The store held 775 MB: about 400 MB of log (4 MiB segments of about 10,400 records, 400 bytes a record) and about 375 MB of hint files. With two records for each key a hint file is nearly as large as its segment, because it holds an entry for every key the segment touched; it pays when a key has many records (see [hint files](#hint-files)), and one record for each key saves little. The open of 167 s is under 3 minutes for a million records; the in-memory modes, at 0.33 ms a record, would take about 6 minutes (extrapolated from the 10,000-record row, not measured) and hold every value.

**Measured: an ordered index at 100,000 records.** `OSKA_BENCH_STORE_INDEX="100000" OSKA_BENCH_ONLY=store OSKA_BENCH_STORE_SIZES="" OSKA_BENCH_STORE_PHASES="" scripts/bench-native.sh 1` builds an unprotected store of 100,000 records (on demand, one record for each key, an integer `id` and a short text), opens it once as a writer and times, with the clock inside that open, the declaration of `index_ordered_int` and then each query (one run, on the machine above; the clock counts milliseconds):

| Inside one open of 100,000 records | Repeats | Total | Per query |
| --- | ---: | ---: | ---: |
| declare `index_ordered_int` | 1 | 39.8 s | 39.8 s |
| range of 100 records, `scan_range_int` on the index | 20 | 977 ms | 49 ms |
| the same range, `scan` with `int_ge` and `int_le` | 3 | 135.5 s | 45.2 s |
| page of 100 rows, `scan_ordered` on the index | 20 | 462 ms | 23 ms |
| the same page, `order_by_int` with `scan_page` | 3 | 141.1 s | 47.0 s |

The open alone, with no index and no query, took 28.6 s of CPU (28.8 s wall). **An indexed range is about 900 times faster than the scan and an indexed page about 2,000 times**, because the scan reads and decodes every record from disk (0.45 to 0.47 ms a record) and the index reads only the 100 rows it returns (0.2 to 0.5 ms each, so the 23 to 49 ms are those reads, not the search). **Declaring the index costs about one scan** (39.8 s, 0.40 ms a record, because it reads every record once; see "Queries and scan budgets"), so it pays for itself with the first query of an open that declares it: the break-even is one query (0.9 queries for the range and 0.85 for the page). An open that declares the index and runs a single query is therefore only about as fast as an open and a scan, and a program that opens, queries once and exits gets no gain (the ordered index does not make a cold start fast); a program that keeps the store open and runs many queries gets the figures above. An earlier run of the same benchmark measured a scan of 37.6 s and a declaration of 46.7 s, so the declaration and one scan are the same cost within the variation of one run. The figures are one run each of a store on a machine with other work on it.

**Limits, with numbers:**

- **One writer.** A second writer fails with `S0001` and `L0001` while the first has the store open (the `.oska-lock` file in the directory). Many readers can read at once. A store is not a queue between programs.
- **8 MiB (8,388,608 bytes) at most** for one record, for each line of the snapshot, and for the first line of the snapshot, which holds what a retention policy keeps (older versions with their bodies, redactions, keyring events; `S0008`). A `put` or `snapshot` over that is refused before anything is written, because the store reads each of them with `json.parse`, which has that limit. A hint file stays under it by writing lines of at most 256 KiB (262,144 bytes) of entries, at most 256 keys a line.
- **A `put` is one record, one sync, one write.** The most writes a second are the sync's and, in a protected store, the signature's: about 35 in this machine's protected measurement, about 800 without it (0.79 ms CPU, 1.28 ms of wall time a put at 1,000,000 records). `batch` writes up to 10,000 writes as one record with one sync (see "A batch"). There is no transaction that reads and then writes: a crash keeps every acknowledged write, and a `batch` is kept whole or not at all, but there is no way to group a read with writes.
- **Snapshot policy: 1,000 records or 1 MiB (1,048,576 bytes)** of log lines since the last snapshot, whichever comes first, in every open that does not call `snapshot_after`, `open_large` included. A snapshot writes every live record, so with the policy on a store of N live records, a put costs N/1,000 snapshot lines on average: at 1,000,000 live records that is a million lines of work every 1,000 puts, and each snapshot deletes the closed segments, which breaks the readers made before it. A store that holds more than a few thousand live records sets `st.snapshot_after(0, 0)` (the benchmark does) and merges instead.
- **Segments: 4 MiB (4,194,304 bytes)** a segment (`segment_after` changes it for one open), so a store of 1,000,000 records of 400 bytes is about 97 segments and 97 hint files. The active segment is never merged and never skipped by a hint, so open always reads up to one segment (4 MiB, about 10,400 records) in full.
- **Merge: 775 s for 1,000,000 records** (0.77 ms of CPU a record in the closed segments, 500,000 of them dropped), reading the closed segments twice. It merges all the closed segments, so it takes the whole time at once, and it needs room for the merged segment beside the inputs (about the size of the live records).
- **Memory, in the modes that keep values (`open`, `read`):** the live records as Oska values, plus the key and label of each. Measured by the peak resident size (`ru_maxrss`) of a native open of a store of 50,000 live records of this small shape: 20.6 MB over a process that held one record, 410 bytes a key. A record with a long text costs the size of the text more, two to four times the data.
- **Memory, in the modes on demand (`open_large`, `read_large`):** the key, label and place (file, offset, length, sequence number) and the line's 64-character hash of each live key, and no value. Measured the same way: **770 bytes a key at 500,000 keys** (399 MB peak for an open of the 1,000,000-record store, over the 13 MB of the same executable on a one-record store), and 620 bytes a key at 50,000 keys (43.9 MB). For records as small as these it is more than the in-memory modes, which hold 410 bytes a key; the saving is in the values, so use it for records of a few hundred bytes or more, or for stores that outgrow the live data. Plan for 1 GB of memory per 1,300,000 keys. A read chunk is held too: 32 KiB (32,768 bytes) read at a time, held as bytes, as text and as lines, about 100 KiB, and a single line is read whole, up to 16,781,312 bytes (the longest line the store writes: 8 MiB of record as hex, and a header); a line longer than that is refused, so a file with no line break is not read whole.
- **Open time, in the in-memory modes:** about 0.33 ms a record (3.3 s for a log of 10,000 records in the table above; the 1,000-record column includes the fixed costs of the process, so it is not a thousandth of that), so the policy's 1,000 records (see [Snapshots](#snapshots)) is about a third of a second. Opened on demand it is 0.17 ms a record of the log with the hint files and 0.27 ms without, at 1,000,000 records.
- **Scan:** every live record is read and decoded, 0.39 ms a record on demand (389 s for 500,000 live records and a million in the log, with the open) and 0.31 ms a record in memory (3.1 s for 10,000). The budget you pass counts records, and a scan of more than the budget is refused before it reads anything.
- **No replication.** One directory on one machine. A backup while the store is in use is not supported.

Leave the store, and use an external database such as SQLite or a server, when:

- you expect more than about 1,000,000 records, or an open on demand that takes more than 3 minutes (167 s at 1,000,000 records here), or, in the in-memory modes, more than about 10,000 live records (a 3.3 s open of a log of that many records; the default snapshot policy bounds the log's tail to 1,000 records, about 0.33 s, and the live records in the snapshot are read and held as well);
- you need more than one writer, or writers on more than one machine;
- you need an index on disk, a join, a query that is not a `scan` of the whole store, or a backup while the store is in use;
- you need more than about 35 protected writes a second, or about 800 writes a second without the checkpoint.

## What the store does not do

- **No SQL, no server, no network.** The only interface is the typed API on this page.
- **No validation claim for encryption at rest.** The seal uses ChaCha20-Poly1305 and HKDF, written in Oska. The code is hand-written and has not been audited by anyone outside the project ([ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md)). The compliance reports list encryption at rest as a self-assessment item ([ADR 0017](../adr/0017-compliance-reports-are-self-assessments.md)). Nothing says that the store is validated or conforming.
- **No timing promise on the interpreter.** Constant time holds for native code only.
- **No hidden structure.** The file shows how many records there are, how big each one is, and each header. The seal hides keys and values.
- **No tamper evidence for the end of the log without a signed checkpoint**, as above. A store with one detects a cut of two or more records. A Plain store finds an edit with a rebuilt chain not at all, and an Authenticated store only at the next tag. See [store modes](#store-modes).
- **No confidentiality in a plaintext mode**, and no record above `Public` there.
- **No change of mode of an existing store**, and no signed head for an Authenticated store.
- **One writer.** A second writer is out of scope.
- **No index on disk, no full-text search, no replication, no rotation of the store key.** Hash and ordered indexes exist in memory only, rebuilt at each `open` (see [queries](#queries-and-scan-budgets)); the checkpoint key can be replaced (see above), the store key cannot.
- **No classification above `public`** until the store uses data classification.

## What the model does not cover

The crash model, `formal/tla/StoreLog.tla`, and its design note, `formal/tla/store-log.md`, state what they leave out. In short:

- The model has one writer and a bounded number of records.
- It assumes that dropping the front of the log is atomic and durable. The engine meets this with a `rename` and a directory sync. The model does not check it.
- The attack tests cannot tell whether the directory sync after the snapshot's rename is there. Take it out, and the directory sync of the log trim that follows makes both renames durable, and the test filesystem keeps unsynced name changes in order, so no crash shows the trim without the snapshot. The store keeps the sync because a real filesystem may reorder the two renames. This is the one known gap of the attack tests (`crates/oska-run/tests/store_attacks.rs`). Leaving out every directory sync is caught: `store_hardening.rs` runs the crash sweep with all of them removed and requires that some crash then loses an acknowledged write.
- The test filesystem keeps unsynced writes in program order. A real filesystem may keep a later write and lose an earlier one. The chain check makes that harmless in the model.
- Bit rot and a file that someone edits on purpose are not in the model.
- A crash is a point between two steps, never inside one `append`. A torn write is a choice of the test filesystem.

## Subject keys and the erasure capability

A sealed store can seal one subject's records under a key of that subject alone, so that destroying the key erases the records from the store and from every copy of it (ADR 0056, ADR 0057). `put_subject(erasure, random, subject, key, value)` writes such a record (`random` makes the subject's key when it has none; the capability and the random source are arguments of the call, not held by the store, so a program that only opens a store gains no authority), `get_subject(key)` reads it, and `erase(erasure, subject, reason)` destroys the subject's key. Records that name no subject are unchanged.

```
let erasure = store.Erasure.new(keys_read, keys_home)
store.open_with(read, dir, key, codec, cp, erasure, |s: store.Store<Item>| {
    var st = s
    let _ = st.put_subject(erasure, random, "alice", "profile/alice", item)
    let _ = st.get_subject("profile/alice")   // Ok(Some(item))
})
```

**How it works.** Each subject has a random 256-bit key. The keys sit in `keyring.osk` in the store's directory, each wrapped with ChaCha20-Poly1305 under a key that HKDF-SHA-256 derives from the **wrapping key**, the store's identifier, the subject, the key version and a random salt of that subject. The wrapping key and the salts are held by the **erasure capability** (`store.Erasure`) in a directory of its own, in the file `erasure.state`. That directory must not be the store's. The wrapping key is never written to the store's directory, never derived from the store key, and never in a message, an error or a record. A subject's value is sealed under its key inside the record's ordinary seal, so the chain, the labels and `verify` work without any subject key. A snapshot keeps the value sealed the same way, and a snapshot that is written after an erasure leaves the subject's records out.

**What needs the capability.** `put_subject`, `erase`, `hold` and `release` take the erasure capability as an argument, and a subject's records open only for a store or reader that was given it when it opened (`open_with`, `read_with`; both also take the checkpoint capability, after the codec, as `open` and `read_protected` do, so a store with subject keys is protected). A program that only reads or writes ordinary records, or holds the history capability, can do none of it: `get_subject` is `Locked` (`S0021`) for it, and a capability that does not hold the subject's key (a lost or another one) makes `put_subject` `Locked` the same way. A program that holds the erasure capability cannot read the past: it is not the history capability. `get` of a subject's key returns nothing. A subject's records have no `history` or `get_at` yet; `get_rev`, `put_if`, `delete` and labels work as for any key.

**Sealed stores only.** Only a sealed store encrypts a body, so only it can hold subject keys. `subjects_allowed(mode)` gives `NotSealed` (`S0020`) for every other mode, and `put_subject` asks it of the store's mode. A store made with `open_with_mode` in the Authenticated or Plain mode gets that refusal.

**Known limits.** Read [What erasure can and cannot do](#what-erasure-can-and-cannot-do) before you rely on this. Two more:

- **`erase`, `hold` and `release` take any erasure capability.** Anyone who can build a `store.Erasure` over the directory (and has the store open for writing, with an actor named) can call them. The capability cannot be narrowed to a set of subjects, and rotation of the wrapping key is not covered today; see the follow-up issue for spec #1073.
- **The `NotSealed` refusal is only reachable through `subjects_allowed(mode)`.** Every store is sealed today, so `put_subject` never refuses on its own mode. The other modes, and the refusal from `open`, are not covered today; see the follow-up issue for spec #1073.

**The authority report.** `oskac check` lists the erasure capability as its own line, `Erasure (erasure)`, for a function that takes a `store.Erasure` as a parameter, not as the directories inside it. A function that builds one with `store.Erasure.new` and returns it shows only the directories it was built from. A function that gains an `Erasure` parameter is a widening against an authority baseline (`oskac check --baseline`); one that stops taking it is a narrowing. The capability has no `narrow`; this is not covered today, see the follow-up issue for spec #1073.

**What the capability's file protects.** `erasure.state` holds the wrapping key in the clear, as hex, so it is written like a private key: mode `0600` on Linux and macOS (the temporary file too; a temporary file that others can read is refused), and on Windows the access list of the directory that holds it, which must be one only the owner can read. Every change to it takes the lock of that directory, so two stores that use one capability keep each other's salts and the wrapping key. The key is held as a `Secret` in the program and wiped when dropped; the text that is read from and written to the file (hex in a string) cannot be cleared by the language, so a key stays in that memory until it is reused. Putting a subject's record over a key that already holds plain versions is refused with `Conflict` (`S0012`, expected revision `0`), because `history` and `get_at` would still show those versions: pick a new key. `history`, `get_at` and `changes_since` never carry a subject's value; `changes_since` lists the key and its revision.

**Erasing.** `erase(erasure, subject, reason)` runs in the order of ADR 0057: it writes the log record that names the erasure (the operation `erase`, the subject, a reason code and the actor, which the store must have named with `set_actor`), sets the keyring entry to `erased` and removes its wrapped key (write a new file, sync, rename), and only then asks the erasure capability to drop its own copy of the subject's state, its salt. The wrapping key stays, because it wraps other subjects. The reason is one of the fixed codes of `RedactReason` (`subject_request`, `legal`, `mistake`, `other`), never free text. From then on the subject's records read as `SubjectErased` (`S0022`), in the store, after a reopen, in a snapshot and in a copy; the records keep their sequence number, key, label, size and hash, so the chain verifies. `Erased(seq)` (`S0019`) is a different error, for a version in `history`; subject records have none. A second `erase` of the same subject is `SubjectErased` ("already erased") and drops a salt that a crash left. An unknown subject is `Locked` (`S0021`) and a store with no actor is `NoActor` (`S0029`); nothing changes for either. After an `Err`, drop the store and open it again. The log is written before the keyring, so a crash between the two leaves a log that names the erasure and a keyring that does not show it yet. A store opened for writing finishes it: it compares the latest hold, release or erasure of each subject in the log with the keyring and writes the keyring as the log says (`open_with` also drops the capability's salt; `erase` run again drops it otherwise). An erasure the log names is therefore never undone and never written twice. A reader (`read`, `read_with`) does not write, so until a writer has opened the store it shows the keyring as it is.

**Legal hold.** `hold(erasure, subject, reason)` puts a subject on hold and `release(erasure, subject, reason)` lifts it; each is a log record with the actor and a reason code, then a change to the keyring entry (`held`). A held subject cannot be erased or redacted: both are `Held` (`S0026`) and change nothing, not a byte. It is also exempt from retention at a snapshot: a subject's record that a later write or `delete` replaced is dropped by the next snapshot for any other subject, and kept (still sealed under the subject's key, in the snapshot's `held_records`) while the subject is on hold; erasing the subject later, after a release, removes them with the key. **Read these three limits of the hold.**

- **A hold is judged at snapshot time, against the live keyring and the log.** A record that a later write or `delete` replaced is kept only if its subject is on hold when the snapshot is taken. Records that were superseded and snapshotted before the hold are already gone, and the hold does not bring them back.
- **`redact` returns `Held` for any key whose current record is a held subject's**, and `NoVersion` for a key that holds no record of a held subject, because subject records have no versions in `history`.
- **An older build loses the hold's records and events.** See [Older builds](#older-builds).

A hold is not a secret: `describe().held` counts the subjects on hold, and `Reader` and `store.describe` give the same count. Release does not erase. The hold is only a rule of the store: it does not stop a person with host access who copied the wrapping key. `Store.keyring_events()` and `Reader.keyring_events()` list every hold, release and erasure of the log and of the snapshots before it, each with its sequence number, subject, reason code and actor. They are chain events; they hold no key.

## What erasure can and cannot do

An erasure destroys a subject's key. Everything below follows from that: data that a copy holds only as ciphertext is gone with the key, and data that a copy holds in any other form is not.

**What it does.** After `erase`, the subject's records read as `SubjectErased` (`S0022`) in the store, after a reopen, in a snapshot and in every copy of the store directory: a copy taken before it, with no erasure state, reads nothing (`Locked`); a copy with the capability's state as it is after the erasure reads nothing, because the subject's salt is gone; a copy taken after it reads nothing. The chain still verifies. A lost wrapping key loses the data on purpose: if the capability's directory is lost, every subject sealed under it is unreadable in the store and in every backup, the store still opens, and records with no subject stay readable. A program that opens with a new capability gets `Locked` for every old subject, and the first `put_subject` of a new subject makes a new wrapping key.

**What it cannot do.**

- **Copies and backups of the capability's directory.** `erasure.state` holds the wrapping key and the salts. A backup of it taken before the erasure, together with an old keyring, still unwraps the subject, and erasure cannot reach it. Decide whether to keep one before the first subject is written.
- **Copies and backups of the store's directory** hold the ciphertext and the wrapped keys and not the wrapping key, so on their own they read nothing, with or without the store key. This is the design. A copy made with the capability's directory from before the erasure is the case above. A redaction is not like this: a copy of the store taken before it still holds the body, sealed under the store key alone.
- **The wrapping key.** Erasure is only as strong as the destruction of it and of every copy of its directory. The hold is a rule of the store: it does not stop a person with host access who copied the wrapping key.
- **Freed blocks.** Oska does not overwrite the freed blocks of a disk. A redacted or dropped body that was in the log's old blocks stays there, sealed under the store key. Only a destroyed subject key erases them.
- **A program's memory and anything it wrote elsewhere.** A program that read a record before the erasure may still hold it.
- **Metadata.** The key, the label, the sequence number and the size of an erased subject's records stay, and so do the reason code and the actor of the erasure, a hold or a redaction.
- **A subject's records before the first `put_subject`.** A record written without a subject is an ordinary record and is not erased. A subject's record over a key that holds plain versions is refused (`S0012`), because `history` would still show them.

**Redaction, erasure and retention.** Redaction takes one older version's body out of the live files of one store, and keeps a mark; it does not touch a backup. Erasure makes every sealed copy of a subject's records unreadable and keeps the records' headers. Retention drops older versions at a snapshot and is the only rule that drops a tombstone. The default policy keeps only the current version of each live key and nothing of a deleted key, so a store that never chose another policy already keeps no history past its next snapshot. A snapshot never removes a held subject's records: the hold lasts until `release`.

### Older builds

A build from before redaction, retention, subject keys and migration reads the files it knows and ignores the rest. It would ignore the snapshot members `redactions`, `versions`, `keyring_events`, `held_records` and `migrations`, and the `retention` file, and drop them at its own next snapshot, silently: the redaction marks, the kept versions, the hold's replaced records and the chain events before that snapshot would be gone from the files. So a snapshot that holds any of those members, and the first snapshot of a store whose retention policy is not the default, is written in format version 6 (the numbers 4 and 5 are another change's, and 3 is the batch's). A build that reads format version 6 reads it; a build from after this change that does not know it refuses the store with `S0009` and writes nothing, instead of dropping the data. A store that uses none of these stays in format version 2 and writes the snapshot it always did. A policy takes effect only at a snapshot, so opening a store with a non-default policy and records writes that snapshot at once, if one in format 6 is not there yet: the `retention` file is not something an older build reads, and the snapshot's format is what refuses it. A store with no records has nothing to drop; its first snapshot carries the format. Builds from before this refusal existed do not check a snapshot's format: they refuse a log that holds a `redact`, `hold`, `release`, `erase` or `migrate` record (`S0004`), so the damage is done only when such a record was already folded into a snapshot. Do not open a store that has used these features with a build from before this change.

**The keyring and the checkpoint.** The keyring file itself is not covered by the log's chain or by the signed checkpoint: nothing hashes it. Each hold, release and erasure is recorded in the log, but the file's contents are not checked against it except when a store is opened for writing. A person who can write to the store's directory can delete an `erased` entry or put an older keyring back, and the store does not notice. An old keyring does not bring an erased subject back, because the salt is gone from the capability's state, but deleting the `erased` entry makes the subject read as `Locked` instead of `SubjectErased`. A store that is opened for writing finishes what the log names. The signed checkpoint does not cover the subject keys: it covers the number and the head of the log only. Covering the keyring with the chain and the checkpoint is not covered today; see the follow-up issue for spec #1073.

Tests: `crates/oska-run/tests/store_erase.rs::after_erase_the_subjects_records_are_unreadable_in_every_copy`, `store_subject_keys.rs::an_erased_subject_is_unreadable_with_the_store_key_and_a_backup_of_the_keyring`, `store_subject_keys.rs::a_lost_wrapping_key_loses_the_subjects_and_leaves_the_rest_of_the_store_open`, `store_subject_keys.rs::a_subject_record_is_refused_over_a_key_with_plain_versions_and_history_shows_no_subject_value`, `store_redaction.rs::redact_takes_the_body_out_of_the_live_files_and_a_backup_keeps_it`, `store_retention.rs::the_default_keeps_only_the_current_version_as_today`, `store_erase.rs::a_held_subject_is_not_dropped_by_retention_and_its_records_stay_sealed`, `store_erase.rs::a_held_subject_cannot_be_erased_or_redacted_and_nothing_changes` and `store_erase.rs::a_hold_the_log_names_and_the_keyring_lacks_is_finished_on_open_and_a_snapshot_keeps_the_records`. No test covers an older build, the freed-blocks statement, the unchecked keyring, or the checkpoint's reach over subject keys: those are statements about the code, not checked.

**Subject records and the format version.** Subject records do not change the format version, which stays 2. A record of a subject has no `value` in its sealed content: it has `subject`, `kver` and `sealed`, and a snapshot's record has the same members. A build before this change refuses such a record (`S0004`, "a put without a value") or treats the snapshot as damaged (falling back to the log, or `S0005`), so it never reads one wrongly (ADR 0053 asks for a new version only when a reader would misread a file). The keyring file has a format version of its own, `1`.

**Errors.** `S0020` to `S0023` and `S0026` to `S0030` (see the table above). None holds a key.

## Platforms

A store behaves the same on the interpreter and on every native backend. `oskac run`, `oskac run --interpret` and a native executable print the same text and leave the same files in the directory. A test checks this for the [example](examples/store_inventory.md) on each platform with a native backend. The Windows rename caveat above applies.

## Where to look next

- [The inventory example](examples/store_inventory.md), with its output.
- [Capabilities](capabilities.md), for `restrict_to`, `read_only`, `write_only` and `with_lock`.
- [Untrusted data](untrusted-data.md), for the trust of text.
- `oskac doc std.store`, for the API reference.
