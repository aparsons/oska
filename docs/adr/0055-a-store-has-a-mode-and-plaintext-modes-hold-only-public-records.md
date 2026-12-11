# A store has a mode, plaintext modes hold only Public records, and compression is per snapshot or batch

## Decision

A store has a **store mode**, chosen when it is created, shown by `store.describe` and in the authority report, and never changed silently. This amends ADR 0040 and builds on ADR 0053.

- **Sealed** (the default). As ADR 0040: each record is sealed on its own with an authenticated cipher, and its header is authenticated data.
- **Authenticated.** Records are written in the clear. The hash chain, plus a keyed tag over the chain head written every N records and at close, makes the log tamper-evident to anyone without the store key. The tag is HMAC-SHA-256 (`std.hmac`) under the store key, not an Ed25519 signature, because `std.ed25519` cannot sign today (ADR 0053). A signed head can follow when a signer exists. An edit after the last tag is found only at the next tag, so the detection window is at most N records. The guide states the window.
- **Plain.** Records are written in the clear. The hash chain and the signed checkpoint (ADR 0053) are the only protection. It guards against accidents, and against rollback only up to the last checkpoint. Its log records use no key. A snapshot is sealed under the store key in every mode and carries no `mode`, so a Plain store needs the key to write or read a snapshot.
- **Only `Public` records.** Authenticated and Plain stores accept only `Public` records (ADR 0029). A `put` of a higher classification returns a typed error and writes nothing. A record whose header names a higher class in a plaintext store is read as corrupt, so an editor cannot raise a label on the file.
- **Compression is opt-in, per snapshot or batch.** It is never per record, never applies to a Sealed store's live log, and is off by default. A compression unit never mixes records of different trust (ADR 0006) or classification, or of different writers, and its output size is bounded by its size field: the seal authenticates the field in a Sealed store, and in a plaintext store, where an editor who rebuilds the chain picks it, a size above `json.MAX_LENGTH` is refused before anything is decompressed. A damaged file cannot make a decompression bomb. The codec is an LZ4-style block codec written in Oska, with a bound on output size.
- **Numbers, confirmed by measurement (#1109).** N = 64 records for the keyed tag, and a compression unit of at most 64 KiB of input (decoded size). `scripts/bench-native.sh` (`OSKA_BENCH_ONLY=store`, dist build, x86_64 Linux, best CPU of 3 runs, 10,000 records) measured: an Authenticated store opens in 28.8 us a record and a Plain one in 27.8 us, against 220.5 us for Sealed, about 8 times faster; the keyed tag costs nothing measurable at one every 64 records (batch writes 214 against 209 us a record, Authenticated against Plain), so N stays 64. A `put` costs about 20 ms in every mode, because it signs a checkpoint, so a plaintext mode does not speed up single puts. Compression saves 55% of a plaintext batch (722,163 to 322,723 bytes), 54% of a Sealed batch (1,425,721 to 626,841), and 71% of a snapshot (1,914,239 to 550,587 in Sealed); a compressed Sealed store opens in 33.5 us a record against 220.5, because it reads and decrypts a quarter of the bytes. A batch of 100 writes is about 20 KiB, one unit, and the codec's window is at most 64 KiB, so a larger unit would not compress better: the unit stays 64 KiB. These figures are from a local run with stores built by single puts (open and scan of a put-built Sealed store cost more per record than of a batch-built one); the script now builds its stores by batches, so its open and scan rows are lower. A mode's saving is measured, not assumed.
- **The model comes first.** `formal/tla/StoreLog.tla` gains the mode and the plaintext line, and an invariant that a plaintext store never holds a record above `Public` (ADR 0040).
- **Out of scope.** Changing the mode of an existing store: a new store is created and the records copied.

## Why

Some programs keep only public data and want a store that is fast, small and readable by other tools. A plaintext store made by hand hides that it has no confidentiality, so the mode is explicit and reported. The cipher is a small part of the cost of a `put`, so the saving is mainly in a smaller file and in no per-record encryption.

A plaintext file cannot keep a secret, and an attacker can edit its bytes. If it held higher labels, the trust flag and the classification could be lost or forged on disk, which breaks ADR 0006 and ADR 0029. Holding only `Public` records means there is nothing to lose, and a raised label is always corruption.

Compression of data an attacker influences, next to a secret in one unit, leaks the secret through size. So a unit stays within one trust level, class and writer. Per-record compression gains little and gives an oracle on every record.

## Options considered

- **One plaintext mode.** Rejected: Plain has no key and Authenticated needs one. They give different promises, and a program should choose which.
- **Plaintext stores that keep labels above `Public`.** Rejected: a label in the clear can be edited, and a secret in the clear is not protected.
- **An Ed25519 signed head for Authenticated.** Rejected for now: `std.ed25519` cannot sign.
- **A keyed tag on every record.** Rejected: it costs about what Sealed costs, and gives little over every N records.
- **Compression per record, or across labels or writers.** Rejected: it leaks through size and mixes trust.
- **Compression on by default.** Rejected: Oska is secure by default and the saving depends on the data.
- **Changing the mode in place.** Rejected for now: it needs a decision on rewriting the history and labels.

## Consequences

- Choosing a plaintext mode widens what a store protects. It is chosen at create and is shown in the authority report, and `Sealed` stays the default.
- Typed errors for the refusals use the stable codes of #1043.
- The interpreter and every native backend must give the same behaviour in each mode (ADR 0014).
- N = 64 and the 64 KiB unit are confirmed by the benchmark (above).
- A new ADR is a one-way door, so Adam merges it.
