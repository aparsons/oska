# Typed records on disk: std.store

`std.store` is an embedded store of typed records, written in Oska. A program opens a directory as a store, puts records in it, reads them back, and asks for the records that match a query. There is no SQL, no query text, no server and no network. The decision is in [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md).

The [inventory example](examples/store_inventory.md) is a whole program. This page explains its calls and says what the store does not do.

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
- `label(key)` gives the label of a record. See [labels](#labels-and-trust).
- `snapshot()` writes a snapshot. See [snapshots](#snapshots).
- `read_only()` gives a `Reader` that cannot write.
- `describe()` says what the store is. See [describe and verify](#describe-and-verify).

A `Reader<T>` has `get`, `try_get`, `len`, `label`, `scan`, `scan_page`, `scan_text`, `scan_int`, `scan_range_int`, `scan_range_text`, `scan_ordered`, `opened` and `describe`. It has no `put`, `delete`, `batch`, `merge` or `snapshot`. A call to one of them is a check error (`E0228`). `State`, `Store` and `Reader` are `cap struct`s, because a store opened on demand holds a directory capability and reads its files when asked (see [stores larger than memory](#stores-larger-than-memory)). So `oskac check` lists `DirRead (name)` for every function that takes a `Reader<T>`, and `CheckpointCapability, DirRead, DirWrite (name)` for one that takes a `Store<T>`, in the plain modes too, where nothing is read on demand: a function that gains these lines is a widening against an authority baseline (`oskac check --baseline`). Review it, then refresh the baseline; see the changelog.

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

A batch works with the rest of the store as any record does. Segments: it is one record, so it goes in one segment. Stores larger than memory: `open_large` reads a batch's keys from the one line (a later write of a key in the batch wins) and a writer opened with `open_large` can `batch`. Merge: the batch's line is kept whole (see [merging segments](#merging-segments)). Hint files: the segment that holds a batch has no hint file, so an open reads that segment in full. Snapshots: a snapshot covers a batch as any record, and keeps the highest format version of the records it covers (3), so `describe` still says 3 after the log's front is dropped. `store.upgrade`, `store.replace_key` and `store.recover_key` write no record, so they work on such a store, including one larger than memory (they read it on demand and check every record, without hint files).

## Crashes and damage

A crash can leave the last line of the log cut short. When a writer opens the store, it drops a last line that has no line break at its end, and it does this through a temporary file and a `rename`. A reader ignores such a line and does not change the file. Both keep every record that was acknowledged.

Any other record that does not check is an error: its hash, its sequence number, its link to the line before, its seal or its label. The open fails with `StoreError.Chain` (`S0002`), `WrongKey` (`S0003`) or `Content` (`S0004`), and the message names the line. The store does not skip a bad record. The line is the record's number counted from the first record the log holds, so it is the record's sequence number while the log starts at record 1 (after a snapshot it counts from the first record that is left; a skip line counts as the records it stands for). The attack tests edit the files without the key (a flipped byte, a dropped or swapped record, a record from another history, a lowered label, a wrong key, a damaged, foreign or stale snapshot), and each is refused with its own message. It also crashes a run of `put`, `delete` and `snapshot` at every boundary and checks that the store opens to a prefix of the acknowledged writes.

The hash chain alone does not show that records were removed from the end of the log. Two cases look the same as a normal log:

- Someone cuts the log exactly at a line break. The last records are gone.
- Someone cuts the last line, so that it has no line break. The store takes this for a torn write and drops it.

A store with a signed checkpoint (see above) detects both when the cut is two or more records deep (`S0010`). A store with no checkpoint opens without an error, and a cut of one record, which the checkpoint may trail by, is not seen.

## Describe and verify

`store.describe(read, key, codec)` says what a store is, with the same capability and key as a read, and no more authority. `Reader.describe()` and `Store.describe()` give the same answer for a store that is already open. The answer is a `store.Description`, and `to_json()` gives it as JSON:

```json
{"format":2,"sequence":4,"records":1,"snapshot":4,"mode":"sealed","rollback_protection":true}
```

`format` is the highest format version any record the store holds has, a snapshot's records included: `1` for one written before the version existed (it has none), `2` for a `put` or `delete`, `3` once the store holds a batch (see "A batch"), and `5` once a merge left a skip line (see Merging segments). A store of version 1 opens and keeps its records, and new records are written in version 2. Only a line that needs a higher version names one: a batch names 3, the lines of a snapshot of many lines name 4 (they are not records, so `describe` does not show 4; a snapshot keeps the highest version of the records it covers, since the log's front is dropped after it), and a skip line names 5 and no other line does. So a store that never batches, merges or takes a snapshot of many lines stays in version 2. A build from before batches or before the merge refuses a store whose log holds a batch or a skip line with `S0009` and does not read it as a damaged chain; a build from before the snapshot of many lines reads one as a damaged snapshot (`S0005`, and it falls back to the whole log only when the log still starts at record 1). Segments (see Segments) are not marked by a version. A header that names a version above the one this build reads (`5`), below 1, or that is not a whole number is `S0009`; the error reports `0` as the version when the header's value is not a whole number. `sequence` is the number of the last record, `records` the live records, and `snapshot` the record the snapshot ends at (`0` when the store opened without one). `mode` is `sealed`, the only mode so far. `rollback_protection` is `true` when the store has a signed checkpoint and `false` for a store made before checkpoints, so a program that must not run on a store that can be cut back can refuse on it.

`store.verify(read, key)` checks every file of the store and writes nothing. It checks each line's hash, its link to the line before, its sequence number and its seal, and the snapshot's hash, seal and link to the log. It reads the snapshot and each segment a chunk at a time, one line at a time, as open does, so it can check a store larger than memory (hint files are not used: it reads every record). A segment that a merge left stale is checked as open checks it, and a store whose newest file is stale is `S0002`. It needs the store key, because a seal is checked with the key, and it shows no record's content. Run it on a copy of a backup. Damage is not an `Err`: it is the report, a `store.Report`, with `to_json()`:

```json
{"ok":false,"lines":1,"torn":false,"snapshot":"none","bad_seq":2,"code":"S0002","why":"the hash does not match the record"}
```

`ok` is `false` when any file does not check. `lines` counts the log lines that checked before the first bad one, and `bad_seq` is the sequence number of that bad record, with its `code` and `why`. `torn` is `true` for a last line that is cut short, which is not damage: opening for writing cuts it off. `snapshot` is `none`, `good`, or `damaged:` and the reason. `verify` repairs nothing and does not look at a value's type, because it takes no codec; `store.read` finds that. A file that cannot be read at all is an `Err` (`S0001`).

## Error codes

Every `StoreError` has a stable code, `StoreError.code()`, so a program can choose what to do without reading text. `title()` is a short title of the kind. `message()` is one line of text, and `to_json()` is a problem document in the shape of RFC 9457: `type` (`urn:oska:store:` and the code), `title`, `detail` (the message), `code`, and `line`, `live` and `budget` where the error has them. No error holds a record's content, a key or a label: only line numbers, counts and fixed reasons. The `detail` of an `S0001` error holds the operating system's text, so treat it as untrusted.

| Code | Variant | Meaning | What to do |
| --- | --- | --- | --- |
| `S0001` | `Io` | A file operation failed: a missing directory, a held lock (`L0001`), a failed sync. | Try again, or fix the directory. |
| `S0002` | `Chain` | The log's chain is broken at a line: a hash that does not match, a missing part, a sequence number that is not the next, a record that does not follow the one before, a line longer than any the store writes (16,781,312 bytes: a record of 8 MiB, sealed as hex, and its header), or a newest segment that a merged one holds whole (the active segment is missing). | Stop. The file was changed, cut or reordered. |
| `S0003` | `WrongKey` | The record at a line does not open. The key is wrong, or the seal was changed. The two cannot be told apart. | Check the key. If it is right, stop. |
| `S0004` | `Content` | A record opened, but its content is not one this version reads: an unknown label, no key, a `put` without a value, an unknown operation, or a value that is not of the store's type. | Check the codec and the version. |
| `S0005` | `Snapshot` | The log and the snapshot disagree, or one is missing without the other. | Stop. Run `verify` on a copy. |
| `S0006` | `Budget` | A scan was refused: the store holds more live records than the row budget. | Raise the budget, or narrow the work. |
| `S0007` | `Seal` | The store could not seal a record. It has not happened with a key that opened a record. | Report it. |
| `S0008` | `Limit` | A record, or a snapshot line (one live record), is larger than 8 MiB (`json.MAX_LENGTH`), which is the most the store can read back. The write is refused and nothing changes. | Store smaller records, or leave the store. |
| `S0009` | `Format` | A record's header names a format version this version does not read. Nothing is read or repaired. | Update `oskac`, or leave the store. |
| `S0010` | `Checkpoint` | The store does not match its signed checkpoint: it has fewer records than the checkpoint says, its head differs, the checkpoint is missing, damaged or signed by another key, or the store was opened for reading without the checkpoint capability. Nothing is read or repaired. | Restore the store from a backup, or open it with the right `CheckpointCapability`. A store that was made before checkpoints is read with `store.read`. |
| `S0011` | `Batch` | A batch holds more than 10,000 writes. It is refused before anything is written and the store is unchanged. | Split the batch. |
| `S0012` | `NoIndex` | An indexed scan named an index that was not declared in this `open`, or a `Reader` from `store.read`, which has none. | Declare the index with `index_text`, `index_int` or an ordered variant, then scan. |
| `S0013` | `SnapshotLine` | A line of the snapshot does not check, and the log cannot stand in for it: its hash, its seal, its place, its link to the line before, or the number of lines. `line()` is the snapshot's line, counted from 1. | Stop. Restore the snapshot from a backup, or run `verify` on a copy. |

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

The conditions are `int_eq`, `int_ne`, `int_lt`, `int_le`, `int_gt`, `int_ge`, `text_eq`, `text_starts_with` and `text_contains`. Conditions join with "and". `a.or(b)` matches a record that `a` or `b` matches, and `q.not()` matches a record that `q` does not (`Query.all().not()` matches none). Each side of `or` and `not` keeps its own "and" conditions, and a condition added after them applies to the whole. A query only chooses rows: each row keeps its label, and its text stays `Untrusted`. A field that the record does not have is a check error (`E0227`) that names the nearest field. A value of the wrong type is `E0220`.

Order rows with `order_by_int(field, descending)` or `order_by_text(field, descending)` (text by code point; rows that tie keep the order they were first written, except after a merge). `scan_page(query, budget, limit, after)` gives a `Page` with at most `limit` rows in `rows` and, in `next`, a `Cursor` for the next page (`None` after the last); pass `None` as `after` for the first page. Pages are stable while the store does not change. A `limit` that is not above 0, or is over `budget`, and a store with more live records than `budget` fail with `StoreError.Budget` and no rows.

`scan(query, budget)` gives `Row` values in the order that their keys were first written. A `put` of a key that has a record keeps its place, and a `delete` followed by a `put` moves the key to the end. **After a merge the order changes** (see [merging segments](#merging-segments)): a key that a merge dropped older records of moves to the place of the record that was kept. A `Row` has `key`, `value` and `label`.

Every scan takes a budget. The budget counts the live records that the scan would examine. It does not count the rows that the scan returns. If the store has more live records than the budget, the scan gives `StoreError.Budget` (`S0006`) and reads nothing. This is an error value, so add an arm for it when you match every `StoreError`. A scan that matches no record is not an error.

A scan reads every live record, so scan time grows with the size of the store. For equality, declare a hash index inside `store.open`: `st.index_text("name", |i: Item| i.name)` or `st.index_int("qty", |i: Item| i.qty)`. It is built from the records at that moment and kept up to date by `put` and `delete`. It lives only in memory and is never written, so declare it in every `open` that needs it: a damaged file cannot make an index lie, because the log is checked before the index is built. `st.scan_text("name", value, query, budget)` and `st.scan_int("qty", n, query, budget)` give the rows whose indexed field equals the value and that `query` also matches, with the labels a scan gives. Their order is the order the rows entered the index, not the order of their first write. The budget counts the candidates the index gives. A name that was not declared gives `StoreError.NoIndex`. A `Reader` from `read` has no index; one from `Store.read_only` has the writer's.

For ranges and order, declare an ordered index: `st.index_ordered_int("qty", |i: Item| i.qty)` or `st.index_ordered_text("name", |i: Item| i.name)`. It is a sorted list searched by binary search (ADR 0033), rebuilt on open and never written, like the hash index. `st.scan_range_int("qty", lo, hi, query, budget)` and `st.scan_range_text(...)` give the rows whose field is from `lo` to `hi`, both included, ascending by field and then key, that `query` also matches; the budget counts the entries in the range. `st.scan_ordered("qty", query, budget, limit, descending, after)` gives one `Page` in index order, walking from the start (or the end) and stopping at `limit` rows, so it does not read every record; the budget counts the entries it examines, and the query's own `order_by` is not used. A `put` or `delete` moves the entries after the record's place, so it costs time in proportion to the size of the index, while a range or a page finds its start in O(log n). The same labels apply as for a scan, a `Reader` from `Store.read_only` has the writer's ordered indexes, and a name that was not declared gives `StoreError.NoIndex`.

## Snapshots

A snapshot is taken by policy, and you can also call `snapshot()` inside `store.open` yourself.

The policy: a `put` or `delete` takes a snapshot by itself once 1,000 records, or 1 MiB of log lines, were written since the last one, whichever comes first. It runs after the write is durable and acknowledged, in the order below, so a crash at any step opens to a prefix of the acknowledged writes. A snapshot that fails (a record is too large for a snapshot line, or the disk refuses) does not fail the write: the store stays valid, the log keeps growing, and the count starts again from zero. `st.snapshot_after(records, bytes)` changes the limits for this `open`; `0` turns a limit off, so `st.snapshot_after(0, 0)` takes no automatic snapshot. The count starts from the records that the open replayed, so a program that opens often and writes a little still reaches the limit. **The policy is on in `open_large` too**, and a snapshot removes the closed segments (see [stores larger than memory](#stores-larger-than-memory) for what that does to a large store and its readers). The limits come from the open cost: about 0.33 ms a record (3.3 s to open a log of 10,000 records, `OSKA_BENCH_ONLY=store scripts/bench-native.sh`, which turns the policy off), so the replay of the log after the snapshot stays under about a third of a second. `OSKA_BENCH_STORE_PHASES="grow open_grown"` measures the policy: 1,000 and 10,000 puts over 100 keys, then an open, took 58 ms and 51 ms to open.

`snapshot()` writes every live record, with its own label, to the file `snapshot` as many lines (format version 3 or later). The first line holds no record: it says how many lines the snapshot has and how many records follow. Each other line holds one live record and is sealed on its own, under keys of its own, with the line's number, the number of lines, the snapshot's sequence number and link to the log, and the hash of the line before it in the authenticated header. So a line can be checked alone, and a line that is changed, dropped, repeated, moved, or taken from another snapshot fails at that line. It writes `snapshot.tmp` a line at a time, syncs it after the last line, renames it, and syncs the directory. Only then does it replace the log with the last record. The next open reads the snapshot and only the records after it. `Reader.opened()` says how a store opened: `snapshot`, `log`, or `log (the snapshot is damaged: ...)`.

A snapshot written before format 3 is one sealed line, and it still opens and gives the same records; the next `snapshot()` writes the new shape. A snapshot that does not check falls back to the whole log, if the log still starts at record 1. In that case `opened()` says so, and names the snapshot's line when it knows it (`log (the snapshot is damaged: line 3: ...)`). If the front of the log was dropped and a line of the snapshot does not check, the open fails with `StoreError.SnapshotLine` (`S0013`), which names the line (`line()`, counted from 1, and the message `store: corrupt snapshot: line 3: ...`), and shows nothing. If the snapshot and the log do not agree, or the snapshot is missing or is a one-line snapshot that does not check, the open fails with `StoreError.Snapshot` (`S0005`). A store whose log is empty (nothing was ever written) writes no snapshot.

After a snapshot, the old records are gone from the files: a log of one `log` file holds only its last record, and a log in segments drops its closed segments and keeps the active one, whose covered records the next open skips. Without a snapshot the log only grows: a `put` or a `delete` adds a line. Time travel is out of scope.

## Segments

The log is a run of files (ADR 0054). The writer appends to the active segment. Before it writes a record, it checks the active segment's size: at 4 MiB or more it syncs it, writes the record to a new file, `log.` and the 12-digit number of that record (`log.000000000006`), syncs that file and then the directory, and the new file is the active segment. A closed segment is never written again. The first segment of a store is the file `log`, whatever record it starts at; a store of one `log` file, from before segments, is one segment. `st.segment_after(bytes)` sets the size for one `open` (the default is 4 MiB; it is not kept in the store, and `describe` does not show it).

Open reads the segments in order, `log` first, as one log through the chunked reader, and every check of the log holds across them: the sequence number and the hash chain run unbroken from the last record of one segment to the first of the next. A segment whose first record is not the one its name says, or not the one after the segment before it, a closed segment that is empty or ends in a cut line, a line longer than a line the store writes, and a missing segment are `S0002` with the line (see [crashes and damage](#crashes-and-damage)) where the log stops continuing. A segment whose records a merged one before it holds whole is stale (see [merging segments](#merging-segments)); the newest file is never one, because a writer removes stale files and would then append to a file that is gone, so a store whose newest file lies inside the segment before it (the active segment was deleted and an older copy put back) is `S0002` for a writer and a reader, and nothing is removed. A torn last line is dropped only in the last segment, as before. The signed checkpoint is checked against the last record across all segments, so a store with its last segments taken away is `S0010` in a protected store; one with no checkpoint reads the shorter history, as for a log cut at a record boundary. The checkpoint is signed on every commit, so it is always at a segment boundary when a segment closes.

The format version does not stop an older build from reading a segmented store as a shorter log: segments are not marked by a version, because a closed segment is never written again and so cannot carry one. An older build reads only the file `log`, and a store that rolled into `log.<n>` looks to it like a shorter history (an older build that writes to it forks the log); only the checkpoint of a protected store catches that. Do not open a store with an older build after a newer one wrote it. A crash while a segment closes leaves the old segment, and perhaps an empty or cut new file, which open takes (the cut line is dropped, an empty last segment is the active one). A snapshot removes the closed segments, oldest first, syncing the directory after each removal so that a crash leaves the newest run and never a hole, and keeps the active one whole; a store whose log is the one `log` file still replaces it with its last record. A file in the directory that is not exactly `log` or `log.` and 12 digits (`log.tmp`, for one) is not a segment and is left alone.

Not built yet from ADR 0054: the sealed segment header. The merge is built, see [merging segments](#merging-segments), and the offset index and hint files are built, as an opt-in: see [stores larger than memory](#stores-larger-than-memory) and [hint files](#hint-files).

## Merging segments

`st.merge()` replaces the closed segments by one that holds only the records still live, so the dead ones (a key's older versions, a deleted key) stop costing disk and open time. It returns `Ok(Merged)`: `segments` (the closed segments it replaced, `0` when it found nothing to do), `kept`, `dropped` and `blocks`. Nothing runs a merge by itself: call it, for example after a snapshot policy would not help (the snapshot drops every closed segment, a merge keeps the history that is live). It merges all the closed segments and never the active one, so a store with no closed segment, or with one and nothing to drop, is left as it is.

The live records are copied as they were written: the same line, sequence number, seal and link, never opened or sealed again. A run of dropped records becomes one sealed **skip line** that holds the run's first and last sequence number and the hash at its end, and says nothing of what the records held. The next record's link is that hash, so the chain, the sequence numbers and the signed checkpoint check over a merged segment exactly as over the segments it replaced; a skip line is sealed under the store key, so nobody without the key can turn a live record into one. Open reads a skip line as the records it stands for, and `verify` does too. The checkpoint is at the end of the log (at most one record behind), which is in the active segment or just after the closed ones, and the active segment is never merged, so a merge never changes the record the checkpoint names and writes no checkpoint. For the same reason `merge()` returns nothing merged, and writes nothing, when the active segment is empty (a crash while a segment closed): the checkpoint could then be at the last closed record. A store cut or a merged segment taken away or edited is refused as before (`S0010` for a cut, `S0005` or `S0002` for a missing or broken segment).

A `delete` that is a key's last record is dropped only when nothing before the run can bring the key back: the run starts at record 1 and there is no snapshot. Otherwise it stays. The record the snapshot ends at is kept even when it is dead, so that open can compare it with the snapshot (otherwise a skip line would stand for it and the store would not open).

A batch (see "A batch") is one line for several keys, so a merge keeps it whole and unopened, and counts it as live even when some of its writes are shadowed by later records. A run that holds a batch drops no `delete`, because the batch it keeps may still hold a write of the key that the `delete` hides. `Merged.kept` counts a batch as one record.

Order and crashes: write `merge.tmp`, sync it, rename it over the first closed segment (the merged segment is named by its first record, which is the first closed segment's), sync the directory, then remove the other inputs oldest first with a directory sync after each. A crash before the rename leaves the inputs and a `merge.tmp` that is never read. A crash after it leaves the merged segment and some inputs that it holds whole: open does not read a segment whose records lie inside the one before it, but it checks every line of one (hash, seal under the store key, sequence number, link) and refuses the store with `S0002` or `S0003`, removing nothing, if one does not check or runs past the merged segment; an empty one is refused as an empty closed segment is. `verify` checks such a segment line by line as open does. The next writer removes the checked ones and `merge.tmp`. Every crash opens with every live record.

**Blocks.** The merged segment is described as blocks, `Merged.blocks`: a block is a run of live records of one label, ended when the label changes and at a skip line, with its first and last sequence number and its label. A merge never puts two labels in one block, and a unit that compression or export may take (neither is built) is one block. ADR 0054 also ends a block when the writer changes; a record carries no writer yet (ADR 0056 is not built), so the label is the whole rule. The block rule is a reported property of the merge, checked by its tests, not something the files enforce: nothing is compressed or exported yet, so no unit takes a block.

**A merge changes the order that `scan` gives.** A scan gives the keys in the order of their first write among the records that are left. A key that a merge dropped older records of (a `put` over an earlier `put`, or after a `delete`) moves to the place of the record that was kept, because the dropped records are not there to put it earlier; a key whose first record was kept keeps its place. So the order of a store before and after a merge can differ, and `order_by` ties (which keep the first-write order) differ with it. Order that matters belongs in a field of the record, with `order_by_int` or an ordered index.

A merge needs the store key and the directory capability the store was opened with, and a protected store needs nothing more. In a store opened with `open_large`, the offsets of the live records are updated in the writer's index. A reader made before a merge by `read_only` or `read_large` reads from files the merge removes or changes: the merged segment keeps the name of the first input (`log` or `log.<n>`) and the other inputs are removed, so a record that lived in a removed segment is `S0001` (the file is gone), a record of the first input finds other bytes at its old place and is `S0002` (its hash is not the one the open saw), and a record of the active segment, which a merge never touches, still reads. No read gives another record's value. It is not the typed error `Merged` that ADR 0054 plans (not built): reopen the reader after a merge, as after a snapshot. Not built: a policy that merges by the share of dead records, and a merge of part of the closed segments.

A merge and hint files (ticket #1098): a merged segment has skip lines, which a hint does not describe, so a merged segment has no hint file and open on demand reads it in full (it holds only live records and skip lines, so that costs about the live records). `merge()` removes the hint files of the segments it replaces before it renames the output, and a writer's open removes the hint of a segment a crash left stale. A hint left from before a merge, beside the output of the same name, fails the size and last-record check and is ignored.

## Stores larger than memory

`store.open`, `store.read` and the other opens hold every live value in memory, so a store is as large as that memory. For a store whose live records do not fit, open it with `store.open_large(read, dir, key, codec, cp, body)`, `store.open_large_unprotected(...)`, `store.read_large(read, key, codec)` or `store.read_large_protected(read, key, codec, cp)`. They take the same arguments as the ones without `_large`, check the log, the snapshot and the checkpoint as they do (every record is read, its seal opened and its value decoded once), except that a closed segment with a valid hint file is not read, which is faster but means open no longer finds damage to a record that no live key points at (see Hint files below; `store.verify` still finds it; `store.upgrade`, `replace_key` and `recover_key` read on demand but use no hints and check every record), and then keep for each live record only its key, its label and **where its line is**: the file, the byte it starts at, its length and its sequence number. The value is dropped after the check. Memory then grows with the number of keys, not with the size of the values (ADR 0054). The files are the same as the other mode writes, so a store can be opened either way from one run to the next.

Three things to know before using it:

- **A large store should call `st.snapshot_after(0, 0)`.** The snapshot policy (1,000 records or 1 MiB, see [snapshots](#snapshots)) is on in `open_large` as in `open`. A snapshot rewrites every live record, so on a large store it is a million lines of work every thousand puts, and it deletes the closed segments, so it breaks every `Reader` that was made before it with `read_only()` or `read_large` for a record in a closed segment (`S0001`: the file is gone). Turn the policy off and merge instead, or accept that readers reopen the store after each snapshot.
- **`get` hides a failed read.** In a store opened on demand `get` gives `None` for a record that does not read or does not check, the same as for a key with no record, so tampering looks like "not found". Use `try_get`, which gives `Err`, wherever the difference matters. A `get` that does not swallow the error is deferred (follow-up #1186).
- **A read does not check the records of a hinted segment that no live key points at**; `store.verify` does (see [hint files](#hint-files)).

A read goes to the file when it needs a value, with one ranged read (`DirRead.read_bytes_at`) of that line. It is checked as a replayed record is: the hash of the line, its sequence number, its seal, that it is a `put` of the key asked for, that its hash is the one the open saw for that line (the index keeps each line's 64-character hash, which is part of what a key costs in memory), that its label is the one the open indexed (the label never comes from the file at read time), and that its value is of the store's type. A line of the snapshot is checked as the snapshot checks it (its hash and its seal, with its line number, the number of lines and the snapshot's sequence number and link). The link to the record before it is not checked again: open checked the chain (every record, except the interior of a hinted segment, whose first and last records and size the hint is checked against), and the line's hash, which names its whole body and so its link, is compared with the one the open saw, so only the line the open checked passes. A line that is valid and sealed but is not that line, such as one from an older copy of the directory or from a fork of the history with the same key, label and sequence number, is refused (`S0002`, or `S0013` for a snapshot line). A byte changed in a file after the open is therefore an error on the read that needs it, never a changed value: `S0002` for a hash, a sequence number or a place that is not the record's, `S0003` for a seal, `S0013` for a snapshot line, `S0001` when the file is shorter or gone.

- **Large-mode callers use `try_get`.** `try_get(key)` gives `Result<Option<T>, StoreError>`: `Ok(None)` when there is no record, `Err` when the read fails or does not check. `get(key)` keeps its type and gives `None` for a record that does not read, as for one that is absent (the second point above).
- A scan, a page and an indexed scan read the records they examine one at a time; they return `Err` for a record that does not read. Their budget counts records, as before: a scan of a store of more records than the budget is refused before any record is read, so a query cannot read more records than the caller allowed. It does not count bytes.
- A hash or ordered index is built, when declared, by reading every record once (one at a time, so the memory held is the index); the index itself lives in memory as before. If a record does not read, the index is not built and a scan through it says why (the error of the record) instead of `S0012`.
- `put` reads the record it replaces only when an index is declared, and before it writes anything: a record that does not read refuses the write.
- `snapshot()` reads each live record and writes it, one at a time, so a snapshot of a store larger than memory needs no more memory than the keys. A snapshot does that for every `snapshot_after` limit (see the first point above), so a large store sets `snapshot_after(0, 0)`.
- A `Reader` from `read_large` holds the key schedule and the directory capability to read with. It knows the set of records as they were at open and reads each value from the files when it is asked, not from a copy taken at open: a writer that takes a snapshot removes the closed segments it reads from, so a large reader must not be used while a writer snapshots the same store, and a reader that does not reopen after a snapshot gets errors (see the next point).
- `Store.read_only()` copies the index of places. A reader made that way, or kept after the writer goes on, reads from the files as they are when it reads, so a later `put` of the writer that takes a snapshot (by the policy or by `snapshot()`) removes the closed segments under it, and its reads then fail with `S0001` (a file that is gone). Use such a reader only while the writer does not snapshot, or open a new one after each snapshot.
- `store.describe` reads on demand, so it no longer holds the values.

What it costs: a `get` is one file read and one decryption, instead of a lookup in memory, and open reads and checks every record of a segment that has no valid hint file, so open time for such a store is unchanged; with hint files it follows the keys the closed segments touched, and the last segment (see Hint files). The key index (key, label and place of each live record) must fit in memory. The memory limit test is `crates/oska-run/tests/store_offset_index.rs`.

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
- **8 MiB (8,388,608 bytes) at most** for one record, and for each line of the snapshot (`S0008`). A `put` or `snapshot` over that is refused before anything is written, because the store reads each of them with `json.parse`, which has that limit. A hint file stays under it by writing lines of at most 256 KiB (262,144 bytes) of entries, at most 256 keys a line.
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
- **No tamper evidence for the end of the log**, as above, and no signed checkpoint.
- **One writer.** A second writer is out of scope.
- **No index on disk, no full-text search, no replication, no rotation of the store key.** Hash and ordered indexes exist in memory only, rebuilt at each `open` (see [queries](#queries-and-scan-budgets)); the checkpoint key can be replaced (see above), the store key cannot.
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
