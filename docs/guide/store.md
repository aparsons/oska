# Typed records on disk: std.store

`std.store` is an embedded store of typed records, written in Oska. A program opens a directory as a store, puts records in it, reads them back, and asks for the records that match a query. There is no SQL, no query text, no server and no network. The decision is in [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md).

The [inventory example](examples/store_inventory.md) is a whole program. This page explains its calls and says what the store does not do.

## What a store is

A store is one directory. It holds these files:

| File | Holds |
| --- | --- |
| `log` | The records, one line each, in the order they were written. |
| `snapshot` | The live records at one point, if the program took a snapshot. |
| `.oska-lock` | The lock of the one writer. It stays in the directory, so skip it when you list a store. |

Each record is sealed on its own with ChaCha20-Poly1305. The key for each record comes from the store key and the record's sequence number (HKDF-SHA-256). HKDF's extract step depends only on the store key, so an open does it once and a write or a replayed record only does the expand step. The result lives as long as the open store and no longer. The key and the value of a record are inside the seal. The header of a record is not. It shows the sequence number, the hash of the previous line, and the record's label.

The log is a hash chain. Each line holds the hash of the line before it. A changed, removed or reordered record breaks the chain. You can check the chain without the store key.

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

To give such a store a checkpoint, call `store.upgrade(read, dir, key, codec, cp)`. It checks the log, signs a checkpoint at the last record and then writes the marker, so a crash half way leaves an older store that can be upgraded again. After it, `store.open` and `store.read_protected` refuse a log that was cut back. `upgrade` refuses a store that already has a checkpoint and a directory with no store (`S0010`). If a checkpoint is already in the checkpoint directory, it must match the store: someone who cuts the log and deletes the marker cannot have the cut log signed over. A store that has a checkpoint, opened with `store.open_unprotected` or read with `store.read`, is an error (`S0010`), not a downgrade.

`oskac check` lists the checkpoint capability as its own line, `CheckpointCapability (cp)`, for a function that holds one, beside the attenuation of the directories it was built from. A function that gains one is a widening against an authority baseline (`oskac check --baseline`).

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
- `scan(query, budget)` gives the records that match a query. See [queries](#queries-and-scan-budgets).
- `label(key)` gives the label of a record. See [labels](#labels-and-trust).
- `snapshot()` writes a snapshot, and `snapshot_compressed()` writes one with its records compressed. See [snapshots](#snapshots).
- `batch_compressed(writes)` writes a batch as `batch` does, with its writes compressed. See [snapshots](#snapshots).
- `read_only()` gives a `Reader` that cannot write.
- `describe()` says what the store is. See [describe and verify](#describe-and-verify).

A `Reader<T>` has `get`, `len`, `label`, `scan`, `opened` and `describe`. It has no `put`, `delete` or `snapshot`. A call to one of them is a check error (`E0228`).

A key is `Untrusted<String>`. A record's text fields are `Untrusted<String>` too.

## What a write promises

`put` and `delete` append the record to `log` and sync the file. They return `Ok` only after the sync. A write that returned `Ok` is in the file when the program stops or the machine loses power. The `StoreLog` model in `formal/tla/StoreLog.tla` states this rule, and the crash tests check it at every write boundary.

Take these points with the promise:

- After an `Err` from `put` or `delete`, drop the store and open it again. The log may hold the record or may not. Do not go on with the same `Store`.
- A `delete` of a key that has no record still writes a record. The log grows, and `len()` does not change.
- A reader sees the records that were in the log when it opened. It does not see later writes. Open the store again to see them.
- A second writer fails at once: `store.open` gives `StoreError.Io` (`S0001`), and its message names `L0001` and the held lock. The lock is `DirWrite.with_lock`, and the operating system frees it when the program stops.
- On Windows, no documented call makes a rename durable. The store calls the directory sync, and the guarantee there rests on what NTFS does. See the [runtime notes](../runtime.md).

## A batch

`st.batch(writes)` writes several records as one. `writes` is a list of `store.Write.put(key, value)` and `store.Write.delete(key)`, applied in order, so a later write of the same key wins. The whole batch is one record of the log: one append and one sync, however many writes it holds. A crash leaves all of the batch or none of it, because the record is one line under one hash and a torn last line is dropped when the store opens (the `NoHalfBatch` invariant of the store model, `formal/tla/store-log.md`). On one machine, four `put`s cost four syncs of the log and a batch of the same four cost one.

```oska fragment
fn save(st: store.Store<Item>) -> Result<(), store.StoreError> {
    var st = st
    st.batch([
        store.Write.put("a", Item(name: "a", qty: 1)),
        store.Write.put("b", Item(name: "b", qty: 2)),
        store.Write.delete("c"),
    ])
}
```

A batch that fails writes nothing and leaves the `Store` as it was: more than 10,000 writes is `S0011`, a record over 8 MiB is `S0008`, and a failed file operation is `S0001` (then drop the store and open it again, as after a `put`). A batch of no writes writes nothing. A batch record has format version 3, so a build that does not know batches refuses a store that has one with `S0009`; a store that never batches stays in version 2.

## Crashes and damage

A crash can leave the last line of the log cut short. When a writer opens the store, it drops a last line that has no line break at its end, and it does this through a temporary file and a `rename`. A reader ignores such a line and does not change the file. Both keep every record that was acknowledged.

Any other record that does not check is an error: its hash, its sequence number, its link to the line before, its seal or its label. The open fails with `StoreError.Chain` (`S0002`), `WrongKey` (`S0003`) or `Content` (`S0004`), and the message names the line. The store does not skip a bad record. The attack tests edit the files without the key (a flipped byte, a dropped or swapped record, a record from another history, a lowered label, a wrong key, a damaged, foreign or stale snapshot), and each is refused with its own message. It also crashes a run of `put`, `delete` and `snapshot` at every boundary and checks that the store opens to a prefix of the acknowledged writes.

The hash chain alone does not show that records were removed from the end of the log. Two cases look the same as a normal log:

- Someone cuts the log exactly at a line break. The last records are gone.
- Someone cuts the last line, so that it has no line break. The store takes this for a torn write and drops it.

A store with a signed checkpoint (see above) detects both when the cut is two or more records deep (`S0010`). A store with no checkpoint opens without an error, and a cut of one record, which the checkpoint may trail by, is not seen.

## Describe and verify

`store.describe(read, key, codec)` says what a store is, with the same capability and key as a read, and no more authority. `Reader.describe()` and `Store.describe()` give the same answer for a store that is already open. The answer is a `store.Description`, and `to_json()` gives it as JSON:

```json
{"format":2,"sequence":4,"records":1,"snapshot":4,"mode":"sealed","rollback_protection":true}
```

`format` is the highest format version of any record the store holds, a snapshot's records included: `3` when it holds a batch, `2` for a `put` or `delete` with its version in its header, `1` for one written before (it has none). A store of version 1 opens and keeps its records, and new records are written in version 2; only a batch is written in version 3, so a store that never batches stays readable by a build that reads versions 1 and 2, and a build that does not know batches refuses a store that has one with `S0009`. A header that names a version above the one this build reads, below 1, or that is not a whole number is `S0009`; the error reports `0` as the version when the header's value is not a whole number. `sequence` is the number of the last record, `records` the live records, and `snapshot` the record the snapshot ends at (`0` when the store opened without one). `mode` is the store's mode, written in every record's header: `sealed`, `authenticated` or `plain`. A header with no `mode` is sealed. See [store modes](#store-modes). `rollback_protection` is `true` when the store has a signed checkpoint and `false` for a store made before checkpoints, so a program that must not run on a store that can be cut back can refuse on it.

`store.verify(read, key)` checks every file of the store and writes nothing. It checks each line's hash, its link to the line before, its sequence number and its seal, and the snapshot's hash, seal and link to the log. It needs the store key, because a seal is checked with the key, and it shows no record's content. Run it on a copy of a backup. Damage is not an `Err`: it is the report, a `store.Report`, with `to_json()`:

```json
{"ok":false,"lines":1,"torn":false,"snapshot":"none","bad_seq":2,"code":"S0002","why":"the hash does not match the record"}
```

`ok` is `false` when any file does not check. `lines` counts the log lines that checked before the first bad one, and `bad_seq` is the sequence number of that bad record, with its `code` and `why`. `torn` is `true` for a last line that is cut short, which is not damage: opening for writing cuts it off. `snapshot` is `none`, `good`, or `damaged:` and the reason. `verify` repairs nothing and does not look at a value's type, because it takes no codec; `store.read` finds that. A file that cannot be read at all is an `Err` (`S0001`).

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

The authority report (`oskac check`) names the mode a program asks for. Each call of `store.open_with_mode` with a literal mode has an `audit` line: `store_mode_sealed`, `store_mode_authenticated` or `store_mode_plain`. When the mode is not a literal, the line is `store_mode_computed`, so a reviewer finds every store that might have no confidentiality. A call of `store.open` asks for nothing, is Sealed, and has no line. A saved authority baseline of a program that calls `open_with_mode` shows these lines as new.

## Error codes

Every `StoreError` has a stable code, `StoreError.code()`, so a program can choose what to do without reading text. `title()` is a short title of the kind. `message()` is one line of text, and `to_json()` is a problem document in the shape of RFC 9457: `type` (`urn:oska:store:` and the code), `title`, `detail` (the message), `code`, and `line`, `live` and `budget` where the error has them. No error holds a record's content, a key or a label: only line numbers, counts and fixed reasons. The `detail` of an `S0001` error holds the operating system's text, so treat it as untrusted.

| Code | Variant | Meaning | What to do |
| --- | --- | --- | --- |
| `S0001` | `Io` | A file operation failed: a missing directory, a held lock (`L0001`), a failed sync. | Try again, or fix the directory. |
| `S0002` | `Chain` | The log's chain is broken at a line: a hash that does not match, a missing part, a sequence number that is not the next, or a record that does not follow the one before. | Stop. The file was changed, cut or reordered. |
| `S0003` | `WrongKey` | The record at a line does not open. The key is wrong, or the seal was changed. The two cannot be told apart. | Check the key. If it is right, stop. |
| `S0004` | `Content` | A record opened, but its content is not one this version reads: an unknown label, no key, a `put` without a value, an unknown operation, or a value that is not of the store's type. | Check the codec and the version. |
| `S0005` | `Snapshot` | The log and the snapshot disagree, or one is missing without the other. | Stop. Run `verify` on a copy. |
| `S0006` | `Budget` | A scan was refused: the store holds more live records than the row budget. | Raise the budget, or narrow the work. |
| `S0007` | `Seal` | The store could not seal a record. It has not happened with a key that opened a record. | Report it. |
| `S0008` | `Limit` | A record, or a snapshot of all live records, is larger than 8 MiB (`json.MAX_LENGTH`), which is the most the store can read back. The write is refused and nothing changes. | Store smaller records, or leave the store. |
| `S0009` | `Format` | A record's header names a format version this version does not read. Nothing is read or repaired. | Update `oskac`, or leave the store. |
| `S0010` | `Checkpoint` | The store does not match its signed checkpoint: it has fewer records than the checkpoint says, its head differs, the checkpoint is missing, damaged or signed by another key, or the store was opened for reading without the checkpoint capability. Nothing is read or repaired. | Restore the store from a backup, or open it with the right `CheckpointCapability`. A store that was made before checkpoints is read with `store.read`. |
| `S0011` | `Batch` | A batch holds more than 10,000 writes. It is refused before anything is written and the store is unchanged. | Split the batch. |
| `S0033` | `Mode` | A header names a store mode this version does not know, or the program asked for a mode other than the one the store has. Nothing is written. | Update `oskac`, or open the store in the mode it has (see [store modes](#store-modes)). |
| `S0034` | `Class` | A `put` or `delete` of a record above `Public` into an Authenticated or Plain store. A header in the file with a class above `Public` is `S0002` instead. Nothing is written. | Keep the record in a Sealed store. |

A new variant adds a row. A test fails when a variant has no code, when two share one, or when this table and `code()` differ.

## Labels and trust

Each record has a label: a classification and a trust flag. The label is in the header, and the header is authenticated data. A label that someone edits in the file makes the record not open.

- **Classification.** It is `public` for every record today. Data classification (ADR 0029, spec #770) is not built. A later level is a new name in the same field. A store that finds a name it does not know says `Content` (`S0004`).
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

The conditions are `int_eq`, `int_ge`, `int_le`, `text_eq` and `text_starts_with`. Conditions join with "and". A field that the record does not have is a check error (`E0227`) that names the nearest field. A value of the wrong type is `E0220`.

`scan(query, budget)` gives `Row` values in the order that their keys were first written. A `put` of a key that has a record keeps its place, and a `delete` followed by a `put` moves the key to the end. A `Row` has `key`, `value` and `label`.

Every scan takes a budget. The budget counts the live records that the scan would examine. It does not count the rows that the scan returns. If the store has more live records than the budget, the scan gives `StoreError.Budget` (`S0006`) and reads nothing. This is an error value, so add an arm for it when you match every `StoreError`. A scan that matches no record is not an error.

A scan reads every live record. There are no indexes. Scan time grows with the size of the store.

## Snapshots

A snapshot is explicit. The store never takes one by itself. Call `snapshot()` inside `store.open` when you want a faster open. `snapshot_compressed()` writes a smaller one; see [compression](#compression).

`snapshot()` writes every live record, with its own label, to a sealed file `snapshot`. It writes `snapshot.tmp`, syncs it, renames it, and syncs the directory. Only then does it replace the log with the last record. The next open reads the snapshot and only the records after it. `Reader.opened()` says how a store opened: `snapshot`, `log`, or `log (the snapshot is damaged: ...)`.

A snapshot that does not check falls back to the whole log, if the log still starts at record 1. In that case `opened()` says so. If the front of the log was dropped, or the snapshot and the log do not agree, the open fails with `StoreError.Snapshot` (`S0005`) and shows nothing. A store whose log is empty (nothing was ever written) writes no snapshot.

After a snapshot, the log holds only its last record, so the old records are gone from the file. Without a snapshot the log only grows: a `put` or a `delete` adds a line. Time travel is out of scope.

## Compression

Compression is off. A program asks for it in two places, and nowhere else is anything compressed: `st.snapshot_compressed()` writes a snapshot with its records compressed, and `st.batch_compressed(writes)` writes a batch with its writes compressed. `snapshot()` and `batch(writes)` do not compress. The log's own records, the ones `put` and `delete` write, are never compressed. The codec is `std.block`, an LZ4-style block codec written in Oska.

The rules (ADR 0055):

- **The unit.** The text goes in compression units of at most 64 KiB of input (its decoded size). A record over that goes in a unit of its own.
- **One label, one writer.** A unit never mixes records of different trust or classification, or of different writers. A snapshot's units each hold one label; a batch is one record with one label, so its units do too. A store has one writer at a time. Compression of data an attacker can influence next to a secret leaks the secret through the size of the output, so a unit never holds both.
- **The size bound.** Each unit carries the size of its text. Opening decompresses with that size as the bound and refuses a unit that gives any other size. In a Sealed store the seal authenticates the size. In a plaintext store the size is only in the clear, and someone who rebuilds the hash chain can pick it, so a size above 8 MiB (`json.MAX_LENGTH`, the most a record holds) is refused before anything is decompressed. A damaged or forged file cannot make a decompression bomb in any mode. A bad snapshot unit damages the snapshot (see [snapshots](#snapshots)); a bad batch unit is `S0004`.
- **Reads are the same.** A store opens and reads the same with and without compression. The log may hold compressed and plain batches, and a later `snapshot()` or `snapshot_compressed()` replaces either kind of snapshot.

The saving is the data's, so it is measured and not assumed (ticket #1109, `scripts/bench-native.sh`, the setup of [choose a mode](#choose-a-mode), 10,000 records):

| What | Plain text | Compressed | Saved |
| --- | ---: | ---: | ---: |
| A batch in a plaintext store | 722,163 bytes | 322,723 bytes | 55% |
| A batch in a Sealed store | 1,425,721 bytes | 626,841 bytes | 54% |
| A snapshot in a Sealed store | 1,914,239 bytes | 550,587 bytes | 71% |

A compressed Sealed store opens in 33.5 us a record against 220.5 us for an uncompressed one, because it reads and decrypts about a quarter of the bytes. A batch of 100 writes is about 20 KiB, one unit, and the codec's window is at most 64 KiB, so a larger unit would not compress better. Dissimilar or very small writes save less. When not to compress: when the records are tiny or random, or when you want the log's lines to stay readable in a plaintext store. The tests are `crates/oska-run/tests/store_compress_snapshot.rs` and `store_compress_batch.rs`, both with a forged size field.

## Limits and when to leave

The store is for small data that one program owns: settings, notes, a work queue, an agent's memory. It reads the whole log when it opens and keeps every live record in memory, so it gets slower and larger in proportion to the number of records. Measure on your own machine with `scripts/bench-native.sh` (`OSKA_BENCH_ONLY=store` runs only the store workloads, and `OSKA_BENCH_STORE_SIZES="1000 10000 100000"` adds the 100,000-record rows, which take about 20 minutes).

These figures are from one x86_64 Linux machine with 4 cores, a native executable, a small record (an integer and one short text), and the best CPU time of 2 runs. They are a guide, not a promise:

| Workload | 1,000 records | 10,000 records | 100,000 records |
| --- | ---: | ---: | ---: |
| `put` of N new records, one sync each | 0.48 s | 4.8 s | 48 s (est.) |
| open a store of N records (`store.read`) | 0.23 s | 2.5 s | 25 s (est.) |
| `scan` over N live records, with the open | 0.23 s | 2.6 s | 26 s (est.) |
| one `put` and a `snapshot`, with the open | 0.21 s | 1.8 s | refused (`S0008`) |

Before spec #1043 a `put` cost about 0.65 ms and an open about 0.33 ms a record, on the same machine. Caching HKDF's extract step (one derivation fewer for each write and each replayed record) took about a quarter off both. The cost per record did not grow between 1,000 and 100,000 records, so the figures scale in a straight line. The 100,000 rows marked "est." are the 10,000 figures times 10.

What the figures say:

- **A `put` costs about half a millisecond** without a checkpoint, most of it the sync that makes the write durable. With a checkpoint, as `store.open` needs, each `put` also signs it and takes about 20 ms in every mode (ticket #1109). A program that writes in bursts gets 2,000 writes a second at most with `put`; `batch` writes several records with one sync (see "A batch").
- **An open costs about a quarter of a millisecond for each record in the log.** A snapshot makes it read only the records after the snapshot, but the snapshot itself is read whole and every live record goes into memory. An open of 100,000 records takes about half a minute. A program that opens often should snapshot, and a store of this size is near the end of what the store is for.
- **A scan reads every live record**, and there is no index. Its own cost is small next to the open.
- **Memory** is the live records, as Oska values, plus the log text of the last open. Plan for a few times the size of the data.
- **8 MiB at most** for one record, and for the snapshot of all live records together (`S0008`). A `put` or `snapshot` over that is refused before anything is written, because the store reads each of them with `json.parse`, which has that limit. A store whose live records are over 8 MiB cannot take a snapshot, so its open reads the whole log. Before this check a larger snapshot was written and then could not be read.
- **One writer.** A second writer fails with `S0001` and `L0001`. Many readers can read at once. A store is not a queue between programs.
- **No replication and no transactions that read and then write.** A crash keeps every acknowledged write, and a `batch` is kept whole or not at all, but there is no way to group a read with writes.

Leave the store, and use an external database such as SQLite or a server, when:

- you expect more than about 10,000 live records, or an open that takes more than a second;
- you need more than one writer, or writers on more than one machine;
- you need an index, a join, a query that is not a `scan` of the whole store, or a backup while the store is in use;
- you need more than a few hundred writes a second.

## What the store does not do

- **No SQL, no server, no network.** The only interface is the typed API on this page.
- **No validation claim for encryption at rest.** The seal uses ChaCha20-Poly1305 and HKDF, written in Oska. The code is hand-written and has not been audited by anyone outside the project ([ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md)). The compliance reports list encryption at rest as a self-assessment item ([ADR 0017](../adr/0017-compliance-reports-are-self-assessments.md)). Nothing says that the store is validated or conforming.
- **No timing promise on the interpreter.** Constant time holds for native code only.
- **No hidden structure.** The file shows how many records there are, how big each one is, and each header. The seal hides keys and values.
- **No tamper evidence for the end of the log without a checkpoint**, as above. A Plain store finds an edit with a rebuilt chain not at all, and an Authenticated store only at the next tag. See [store modes](#store-modes).
- **No confidentiality in a plaintext mode**, and no record above `Public` there.
- **No change of mode of an existing store**, and no signed head for an Authenticated store.
- **One writer.** A second writer is out of scope.
- **No indexes, no search, no replication, no key rotation.**
- **No classification above `public`** until data classification is built.

## What the model does not cover

The crash model, `formal/tla/StoreLog.tla`, and its design note, `formal/tla/store-log.md`, state what they leave out. In short:

- The model has one writer and a bounded number of records.
- It assumes that dropping the front of the log is atomic and durable. The engine meets this with a `rename` and a directory sync. The model does not check it.
- The attack tests cannot tell whether the directory sync after the snapshot's rename is there. Take it out, and the directory sync of the log trim that follows makes both renames durable, and the test filesystem keeps unsynced name changes in order, so no crash shows the trim without the snapshot. The store keeps the sync because a real filesystem may reorder the two renames. This is the one known gap of the attack tests (`crates/oska-run/tests/store_attacks.rs`). Leaving out every directory sync is caught: `store_hardening.rs` runs the crash sweep with all of them removed and requires that some crash then loses an acknowledged write.
- The test filesystem keeps unsynced writes in program order. A real filesystem may keep a later write and lose an earlier one. The chain check makes that harmless in the model.
- Bit rot and a file that someone edits on purpose are not in the model.
- A crash is a point between two steps, never inside one `append`. A torn write is a choice of the test filesystem.

## Platforms

A store behaves the same on the interpreter and on every native backend. `oskac run`, `oskac run --interpret` and a native executable print the same text and leave the same files in the directory. A test checks this for the [example](examples/store_inventory.md) on each platform with a native backend. The Windows rename caveat above applies.

## Where to look next

- [The inventory example](examples/store_inventory.md), with its output.
- [Capabilities](capabilities.md), for `restrict_to`, `read_only`, `write_only` and `with_lock`.
- [Untrusted data](untrusted-data.md), for the trust of text.
- `oskac doc std.store`, for the API reference.
