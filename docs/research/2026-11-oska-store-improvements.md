# How could the Oska store (`std.store`, merged in PR #954) be improved?

Date of access: 2026-11-29 (all external pages read that day). Oska facts were checked against the repo at `/home/user/oska` the same day. "Inference:" marks my own conclusions; everything else is a cited fact. This note builds on `docs/research/2026-11-ai-first-data-stores.md` (the prior note, called "the prior note" below) and does not repeat its design survey; it asks what to do now that the v0 store exists.

## Summary

- Inference: The store is a sound v0 for crash safety and tamper detection, with one hole that matters most: it detects damage but never repairs it, and it cannot see a log cut at a line break. The best next steps are cheap and sit inside the existing format: a signed checkpoint, a machine-readable error type, a `verify` (scrub) call, and a typed transaction batch.
- Inference: By "parity" the user most likely means the redundancy reading (a), checksums plus parity, scrub and repair, as in ZFS or RAID. The word is used for storage, and "behavioural parity with SQLite" would conflict with ADR 0040, which rejected SQLite and SQL as the first surface. I recommend (a) as an opt-in mode in two stages: a sidecar of redundant copies of the log (a mirror, then optional erasure-coded groups) with `store.scrub`; and a reading (b) only as a test oracle, never as a mode.
- Inference: Reading (b), a SQLite-compatible mode, should not be built as a store mode. Use SQLite as a differential-testing oracle for the query layer and, if interop is wanted, a one-way export to a SQLite file.
- Inference (follow-up of 2026-11-29): Performance and scale are limited by two things in the code today, not by the format: every write is its own `append` plus `sync`, and every open reads the whole log into one text and replays it in Oska code (about 0.3 ms per record native, measured in the follow-up). The cheapest wins are a benchmark baseline, a batch with one sync, an automatic snapshot policy and in-memory indexes. Data larger than memory needs a different engine shape (segments plus an offset index) and a new ADR; past a few million records or a few GB, or when more than one writer is needed, the right tool is an external database through `std.sql`, once that has a runtime.
- Inference (second follow-up of 2026-11-30): Encryption is not what makes the store slow; the key schedule is. In my micro-benchmarks, two HKDF derivations per record cost about 0.43 ms of a 0.9 ms `put` and about 0.22 ms of a 0.31 ms replay, ChaCha20-Poly1305 about 0.075 ms, a SHA-256 about 0.02 ms, and the file append plus sync about 0.17 ms. Caching the HKDF extract step costs nothing in security and saves about a fifth of a write and a third of a replay. A plaintext, tamper-evident store is worth offering as an explicit mode (hash chain, a keyed or signed head every N records, ADR 0053's checkpoint), limited to `Public` records, never the default, and shown in `store.describe` and the authority report. Compression belongs in snapshots and batches, never per record, off by default, with units that never mix labels or writers. The new agent items are receipts, `explain`, a store tool surface with a narrowed capability, redacting projections and a canonical export.
- Inference (third follow-up of 2026-11-30, versioning): "Versioning of records" most likely means record history and revisions (reading a), with schema versioning (reading b) a close second. The store already keeps every write in the log until a snapshot, but it exposes none of it: no revision number, no `history`, no conditional write. The cheap, high-value step for agents is a per-key revision (the sequence number of the last write, which survives snapshots) with `put_if` and a typed `Conflict` error, because an agent holds no lock while it thinks. History, time travel and an explicit retention policy come after, and must come with a redaction format, because history retains data that a `delete` was meant to remove. A per-record schema tag with upcasting on read and a chain-preserving `migrate` record is the schema-side step.

## What the store does today

All claims in this section are about the repo on `main` (merge `7a9cf33`, PR #954).

| Area | State | Evidence |
| --- | --- | --- |
| Engine | A hash-chained append-only log plus an explicit snapshot, one writer, many readers, written in Oska (1,060 lines). | `crates/oska-check/src/std/store.osk`; `docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md` |
| Layout | A directory with `log`, `snapshot`, `.oska-lock`. One line per record. | `docs/guide/store.md` |
| Sealing | Each record is sealed with ChaCha20-Poly1305. The per-record key and a nonce key come from HKDF-SHA-256 over the store key and the sequence number. The nonce is the first 12 bytes of SHA-256 of the nonce key and the plaintext, so it is synthetic (content-derived). The header (sequence, previous hash, classification, trust) is the authenticated data. | `crates/oska-check/src/std/store.osk` (`derive`, `header_of`, `seal`); header comment of the same file |
| Durability | `put` and `delete` append, then `sync`, and return `Ok` only after the sync. `sync` is `fsync` on Linux, `F_FULLFSYNC` on macOS, `FlushFileBuffers` on Windows; on Windows a directory flush is not documented to make a rename durable. | `docs/guide/store.md` ("What a write promises"); `docs/runtime.md` (the `sync` paragraph) |
| Recovery | A last line with no line break is dropped by a writer (temporary file plus `rename`) and ignored by a reader. Any other bad record is `StoreError.Corrupt`, naming the line. The store never skips a record. | `docs/guide/store.md` ("Crashes and damage"); `store.osk` (`replay`, `recover`) |
| Snapshot | Explicit only. Written to `snapshot.tmp`, synced, renamed, directory synced; then the log is replaced by its last record. A bad snapshot falls back to the whole log if the log starts at record 1. | `docs/guide/store.md` ("Snapshots"); `store.osk` (`snapshot`, `rewrite`) |
| Crash model | TLA+ `StoreLog` with five invariants and three deliberately broken variants that must fail. | `formal/tla/StoreLog.tla`; `formal/tla/store-log.md` |
| Fault injection | `oska_run::CrashHost` replays a recorded run into every crash point (unsynced data dropped or torn, unsynced renames done or not). `store_attacks.rs` edits files without the key and sweeps crashes over `put`, `delete`, `snapshot`; the model note lists 13 hand-made mutations and the test that catches each. | `crates/oska-run/src/crash_fs.rs`; `crates/oska-run/tests/store_attacks.rs`; `formal/tla/store-log.md` |
| Known test gaps | Removing only the directory `sync` after the snapshot rename is not caught; the test filesystem keeps unsynced writes in program order; no bit rot; a crash is never inside one `append`. An Oska program under `oskac test` cannot crash its `t.fs`. | `docs/guide/store.md` ("What the model does not cover"); `docs/runtime.md` |
| Queries | Typed, built from field functions. Conditions: `int_eq`, `int_ge`, `int_le`, `text_eq`, `text_starts_with`, joined by "and". Every `scan` takes a row budget and fails with `StoreError.Budget` reading nothing. No indexes; a scan reads every live record. | `store.osk` (`Query`, `scan_state`); `docs/guide/store.md` ("Queries and scan budgets") |
| Transactions | None. `put` and `delete` are single-record commits. After an `Err` the program must reopen the store. | `docs/guide/store.md` ("What a write promises") |
| Errors | `StoreError` has three variants: `Io(IoError)`, `Corrupt(String)`, `Budget(String)`. `message()` gives one line of untrusted text. | `store.osk` (`StoreError`) |
| Labels | Classification and trust are in the header. Classification is `public` only, because ADR 0029 (spec #770) is not built. Reads give the higher of the record and capability labels. Only `Declassify` would lower one. | `store.osk` header comment; `docs/adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md`; GLOSSARY "Record label" |
| Key | `Secret<Bytes>`, never written, not printable or comparable. No rotation, no password KDF. One audit site (`reveal`). | `docs/guide/store.md` ("The store key"); `store.osk` |
| Known missing | Tail truncation at a line break is undetected; no signed checkpoint; no indexes; no replication; no key rotation; one writer. | `docs/guide/store.md` ("What the store does not do") |
| Compliance | Encryption at rest is a self-assessment item, not a validated claim. | `docs/guide/store.md`; `docs/adr/0017-compliance-reports-are-self-assessments.md` |

Scope note: the task said to check spec #770 "via docs if present". The only #770 text I read is ADR 0029 and the store's own comments. A research note on data classification exists in `docs/research/`, but I was told not to open other files in that directory, so I did not read it.

## 1. Reliability

### 1.1 Tail truncation and rollback

- Fact (repo): a log cut exactly at a line break opens without error, and a cut last line looks like a torn write and is dropped silently (`docs/guide/store.md`, "Crashes and damage").
- Fact (repo): a snapshot replaces the log with its last record, so the old records are not in the file after a snapshot (`docs/guide/store.md`, "Snapshots").
- Inference: This is the largest reliability hole, because it is a silent loss of acknowledged writes, which the `AckedSurvive` invariant forbids for crashes but a restore of an older copy of the directory (a backup, a rollback) also produces. A hash chain cannot see it.
- Inference: Fix: a checkpoint record `(seq, head hash)` signed with Ed25519 (`crates/oska-check/src/std/ed25519.osk`) and kept outside the directory, or held by a second capability. On open, the checkpoint's sequence must be at most the store's, and the hash at that sequence must match. The prior note proposes the Merkle form (RFC 9162, [consistency proofs](https://www.rfc-editor.org/rfc/rfc9162)); a plain chain head signed every N writes is the smaller first step and fits the existing format.

### 1.2 Detection versus repair

- Fact (repo): every damaged record is a hard `Corrupt` that fails the open and shows nothing (`docs/guide/store.md`).
- Inference: This is the right default for a single copy, and a poor one for operations: one flipped bit makes a whole store unreadable, and the program cannot read the undamaged prefix. A `store.verify(read, key)` that reports the first bad line, the longest valid prefix and what lies after it, and an opt-in `store.salvage` that opens the valid prefix read-only, would remove that all-or-nothing cliff without changing the writer's strictness. Repair beyond that needs redundancy (section 5a).

### 1.3 Durability details worth checking

- Fact: `fsync` flushes data and metadata and waits for the device; a file's directory entry needs a separate `fsync` on the directory ([fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)). The man page does not say what state the data is in after a failed `fsync` ([fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)).
- Fact (repo): the guide already tells the program to reopen after any `Err` from `put` or `delete` (`docs/guide/store.md`).
- Inference: That rule is the correct response to the unspecified post-failure state. Add one test that a sync error is surfaced as `Io` and the store refuses further writes on that handle (a "poisoned" handle), so a program that ignores the guide cannot continue on a state whose durability is unknown.
- Fact: the OSDI 2014 study found 60 crash vulnerabilities in eleven widely used applications, because their update protocols depend on file-system behaviour that varies between file systems ([Pillai et al., OSDI 2014](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai)).
- Inference: The store's rules (sync, rename, directory sync) match that paper's lessons, but `CrashHost` keeps unsynced writes in program order (`formal/tla/store-log.md`), which is the exact assumption the paper shows real file systems break. Extend `CrashHost` to choose any subset of unsynced writes across files and add the missing directory-sync mutation to the attack list; that closes the one known gap.

### 1.4 Testing

- Fact: SQLite crash-tests with a VFS that reorders and corrupts unsynced writes and checks that each change completed or rolled back; it runs I/O-error loops that fail the Nth operation and then check `PRAGMA integrity_check`; it fuzzes both the SQL and the database file; the core has 100% branch and MC/DC coverage ([How SQLite Is Tested](https://www.sqlite.org/testing.html)).
- Fact: FoundationDB runs a whole cluster deterministically in one thread so a run is repeatable, and injects network, machine and disk faults, including a full disk ([FoundationDB, Testing](https://apple.github.io/foundationdb/testing.html)).
- Inference: What the store has (a TLA+ model, crash points at every step, 13 mutation checks) is close to the SQLite crash tests. What it lacks, in rank order:
  1. An **I/O-error sweep**: fail the Nth `append`, `sync`, `rename` or `remove_file` with an `IoError` (not a crash) and check the invariants, as SQLite does. `CrashHost` models crashes only.
  2. A **randomised model-based test**: a seeded generator of `put`, `delete`, `snapshot`, reopen, crash, compared with a `Map` oracle. Oska already pins hash order and has a seeded `Random` capability (prior note), so a failing seed replays exactly, the FoundationDB idea at store scale. A full deterministic simulation of many stores is not needed for a single-writer library.
  3. A **file fuzzer**: mutate bytes of `log` and `snapshot` and require that open either succeeds with a prefix of the writes or returns `Corrupt`, never a panic or a wrong value. This extends `store_attacks.rs` from hand-picked edits to generated ones.
  4. **Mutation testing in CI**: the 13 hand mutations in `formal/tla/store-log.md` were run once by hand; keep them as a script that fails the check if one survives.

## 2. Usefulness

### 2.1 Queries and indexes

- Fact (repo): no indexes; every scan reads all live records; the in-memory state is rebuilt on open (`docs/guide/store.md`).
- Inference: Add, in this order: (a) `or`, `not`, `int_lt`/`int_gt` and `text_contains` conditions; (b) `order_by` and `limit` with a stable tie-break by first-written key order; (c) a declared **secondary index** held in memory and rebuilt on open (it needs no file change, only a faster `scan`), keyed by one field of the record. The budget should then count examined records, so an indexed scan can pass a budget that a full scan fails; the existing `Budget` semantics ("live records the scan would examine", `docs/guide/store.md`) already allow this.
- Inference: Open time is the real limit. Open replays the whole log or snapshot into memory, so size is bounded by memory. An automatic snapshot policy (after N records or M bytes) is cheap and removes the "forgot to snapshot" failure; today a snapshot is only explicit (`docs/guide/store.md`).

### 2.2 Transactions

- Fact: SQLite has one writer at a time and gives readers a snapshot view; `BEGIN IMMEDIATE` takes the write lock up front ([SQLite, Transaction](https://www.sqlite.org/lang_transaction.html)).
- Fact (repo): the store has one writer, takes the lock in `open`, and a reader sees the log as it was when it opened (`docs/guide/store.md`).
- Inference: Reads already have snapshot isolation and writes are serialised, so the missing piece is atomic **multi-record** writes. Add `store.batch(|b| { b.put(..); b.delete(..) })`: it appends one sealed "batch" record (or a begin and commit pair with a shared id), syncs once, and applies the whole batch or none on replay. This also cuts the cost of N syncs to one. It needs a TLA+ change (a batch as one atomic append) before code, per ADR 0040's order of work, and it is the only item in this note that changes the on-disk record kinds.

### 2.3 Migrations

- Fact (repo): a record is typed by a `Codec` whose `from_value` returns `None` for JSON it does not accept, and then the open fails with `Corrupt` (`store.osk` comments).
- Inference: Adding a field to a record type therefore makes every old record `Corrupt` on open, unless the author writes a tolerant `from_value` by hand. This is a usability trap, and an agent will hit it on its first schema edit. Add a **schema version** in the header (authenticated, so it cannot be edited) and `store.open_migrating(read, dir, key, from: Codec<Old>, to: Codec<New>, migrate: fn(Old) -> New)` that rewrites through the snapshot path (temporary file, rename), so a crash mid-migration leaves the old store intact. The prior note sketches migrations as values; this is the minimal runtime form.

### 2.4 Interop

- Fact: the SQLite database header stores `application_id` and `user_version` so tools can recognise a file ([SQLite file format](https://www.sqlite.org/fileformat2.html)).
- Inference: An Oska store has no magic number or format version of its own: the first line is a JSON header per record. Add a one-line **format marker** (`oska-store v1`) as the first line of `log` so `file(1)`-style tools and future versions can tell it apart and refuse an unknown version cleanly. Today a future change of record kinds would be indistinguishable from corruption.
- Inference: Offer `store.export_jsonl(read, key, codec)` (one JSON object per live record, with its label) and a SQLite exporter written as a separate program using `std.sql` once that has a runtime (it has none today: `E0371`, prior note). Both are read-only and leave the store format alone.

## 3. Agent-first design

- Fact: RFC 9457 defines a JSON error object with `type` (a URI that identifies the kind of problem), `title`, `status`, `detail`, `instance` and extension members that clients ignore if unknown ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457)).
- Fact (repo): `StoreError.message()` is one line of free text, and `Corrupt` and `Budget` carry only a `String` (`store.osk`).
- Inference: **Machine-readable errors.** Give each failure a stable code and fields instead of prose: `StoreError.Corrupt(line, reason)` with `reason` an enum (`BadHash`, `BadChain`, `BadSeq`, `BadSeal`, `BadLabel`, `BadSnapshot`, `LogCut`), `Budget(live, budget)` with the two integers, and `Io(code, op)`. Add `error.to_json()` shaped like RFC 9457 (`type` as a stable code such as `S0001`, as the lock error already uses `L0001`; `instance` the store path and line). The diagnostics elsewhere in Oska already have codes (`E0228`, `L0001`), so this matches the house style. An agent can then branch on the code rather than parse text.
- Inference: **Schema and introspection.** `store.describe(reader)` returning a `json.Value`: format version, record count, byte size, first and last sequence, snapshot sequence, labels histogram, `opened()` source, and the record type's `json.Schema`. The prior note proposes reusing `json.Schema` so the schema is the MCP input schema; `describe` is the read-only tool that exposes it.
- Inference: **Dry-run.** `store.plan(batch)` returns what a batch would do (keys created, replaced, deleted; bytes added; whether it exceeds a budget) without writing. This is cheap in an append-only store because the effect is computed in memory before the append, and it pairs with the approval mechanism (`crates/oska-run/src/approval.rs`) so a human approves a plan, not a call.
- Fact: the Idempotency-Key draft says a key must not be reused with a different payload, a retry after completion should look like the original, a retry while in progress is a 409, and a key reused with a different payload is a 422; it is still an Internet-Draft ([draft-ietf-httpapi-idempotency-key-header](https://datatracker.ietf.org/doc/draft-ietf-httpapi-idempotency-key-header/)).
- Inference: **Idempotency.** After an `Err` the guide says the record may or may not be in the log (`docs/guide/store.md`), which is the exact case where an agent retries and duplicates. Today `put` of the same key and value is already idempotent in effect (it replaces), but `delete` of a missing key still writes a record, and a batch is not. Add an optional write id stored in the sealed body (`put_once(id, key, value)`): a repeat with the same id and the same payload hash returns `Ok(Already)`, a different payload returns a typed `IdConflict`, mirroring the draft's rules. Keep the ids for a bounded window (the last N), so the index stays small.
- Inference: **Auditability.** The record header has no writer identity or time. Put an optional `actor` (a string the program sets, not a login) and a `reason` into the sealed body, and expose `store.history(key, budget)` that lists the records for one key from the log. This only works before a snapshot drops the front of the log (`docs/guide/store.md`), so decide whether a snapshot keeps a per-key history tail; that is an open question here.
- Inference: **Bounded outputs.** Scans are already bounded on input (`Budget`), but a scan returns every match. Add `limit` and a continuation cursor (the sequence number of the last key returned), and make a `describe` or `verify` result size-capped. An agent's context window is the real budget; bounding rows returned matters as much as rows examined.

## 4. Secure by default

- Fact (repo): records are sealed per record; the header including the label is authenticated; the key is a non-printable secret; a wrong key fails the open (`docs/guide/store.md`).
- Fact: ChaCha20-Poly1305 requires a nonce that is never repeated under one key, and a repeat reveals the XOR of the plaintexts ([RFC 8439, section 4](https://www.rfc-editor.org/rfc/rfc8439)). The RFC also says the nonce must not be randomly generated in the sense of section 2.6, and suggests a counter or similar ([RFC 8439](https://www.rfc-editor.org/rfc/rfc8439)).
- Inference: The store's per-record key makes a nonce repeat impossible across sequence numbers, and its content-derived nonce (`store.osk`, `seal`) makes the one remaining case, a re-used sequence number after a torn write, safe: the same key and nonce would then only occur with the same plaintext. This is a SIV-like construction (compare [RFC 8452](https://www.rfc-editor.org/rfc/rfc8452)). The store's comment states this argument; it should be a TLA+ or Lean lemma, since the safety of the whole seal rests on it and nothing checks it mechanically today. It is also a design that nobody outside the project has audited (`docs/guide/store.md`).
- Inference: **Encryption at rest is on, but metadata is not hidden.** The guide admits the file shows record count, record sizes and headers. Padding records to a size bucket is a cheap option for programs that care about size leakage; record that as an opt-in, not a default, because it grows the file.
- Inference: **Key handling.** No rotation exists. A rotation is a rewrite of the snapshot under a new key through the existing snapshot path, with a key id in the header so a store can say which key it needs. Subkeys per classification (prior note) become possible once ADR 0029 has levels above `Public`. A password KDF is still absent (prior note, open question 6); keep keys caller-supplied.
- Inference: **Authentication and capability grants.** The store has no users, by design: authority is the directory capability plus the key (`docs/guide/store.md`, ADR 0040). The useful additions are attenuations that already match Oska's style: `Reader` exists; add `scope(prefix)` (a view that can only name keys with a prefix) and `max_classification(level)`. These produce values that an agent can hold, and the authority report can list them. Do not add passwords or roles.
- Inference: **Data classification (spec #770, ADR 0029).** The label field and its authentication are ready; every record is `public`. When the checker side lands, the open question that ADR 0029 left (does a read take its classification from the capability?) is already decided in ADR 0040 as the higher of the two. What is left: a write of a classified value must store its level, and `put` must refuse a value whose level is above a `Store`'s declared ceiling. Without that, a program can store a `Restricted` value as `public`, because the label comes from the codec and capability, not from the value. Inference: this is the first item to decide when #770 is built, and it needs an ADR 0040 amendment, not a new ADR.
- Inference: **Secret handling.** The type-level rules are good. Two open risks: constant time holds on native code only (`docs/guide/store.md`), so an interpreted store can leak timing; and the key is held in memory for the length of `open`. Document the first at the `open` call, not only at the end of the guide, and consider zeroing the in-memory key at the end of `body` once the runtime supports it.
- Inference: **Tamper evidence.** The chain detects edits, drops in the middle, reorders and splices, and the label is authenticated; tail cuts are not detected (section 1.1). The signed checkpoint closes it and is the one security item that needs a new key (the signing key), so it needs a decision on who holds it.

## 5. Is an opt-in "parity" mode possible?

"Parity" has two plausible readings. I cover both.

### 5a. Redundancy and error-correcting parity

What exists elsewhere:

- Fact: SQLite's main database file has no per-page checksum; the WAL has cumulative checksums per frame ([SQLite file format](https://www.sqlite.org/fileformat2.html)). An optional checksum VFS adds an 8-byte checksum to each page, verifies on read, returns an error on mismatch, and corrects nothing ([SQLite, cksumvfs](https://www.sqlite.org/cksumvfs.html)).
- Fact: ZFS checksums all data and metadata and, when it finds corruption, repairs from a good copy in a mirror or from RAID-Z parity (single, double or triple); with no redundancy it cannot repair, and a single bit of corruption can make data unavailable ([OpenZFS, zpoolconcepts](https://openzfs.github.io/openzfs-docs/man/master/7/zpoolconcepts.7.html)).

What the store has:

- Fact (repo): a per-record SHA-256 hash, a chain link and a per-record AEAD tag, so detection is already stronger than SQLite's default (`store.osk`; `docs/guide/store.md`). There is no repair.

Inference: the store already has the "checksum" half of ZFS. The "parity" half is missing and is cheap here, for these reasons: the log is append-only, records are immutable and independently sealed, and the whole state is a function of the log. That is the easy case for redundancy: no in-place updates, so no RAID-5 write hole to solve.

Design, in two stages:

1. **Mirror mode** (`store.open_mirrored(read, dir, key, codec, copies: 2)`). Append each sealed line to `log` and to `log.2` (a second file, ideally on a second capability, so another disk), and sync both before acknowledging. On open, compare the two chains; where one copy fails a check and the other passes, take the good line and rewrite the bad copy through a temporary file and a `rename`, the same path the torn-line repair already uses. `store.scrub(...)` runs that comparison on demand and returns a report (lines checked, lines repaired, lines lost in both). This is about 2x write cost and a few hundred lines of Oska plus a TLA+ extension (two files, a crash may tear either).
2. **Parity groups** (optional, later). Group K records into a stripe and write an XOR (or Reed-Solomon) parity record to `parity`, so one lost record in a group can be rebuilt from the others. This costs 1/K extra space instead of 2x. Because records are variable-length, pad to the group's longest. It needs a finite-field implementation in Oska and its own model. Inference: only worth it if stores grow large; at the sizes the store targets (the prior note says megabytes to low gigabytes, memory-bound) a mirror is simpler and stronger.

Limits to state: a mirror on the same disk protects against bit rot and torn writes, not disk loss; neither stage helps against a deliberate edit of both copies (the chain and the seal still detect that, and the signed checkpoint bounds it); and an error-correcting layer inside the file does not replace backups.

### 5b. Behavioural parity with SQLite

What a compatibility mode would have to match:

- Fact: SQLite's typing is flexible: types are advisory, a string can land in an INTEGER column, booleans are integers, there is no date type, `PRIMARY KEY` columns may hold NULL, foreign keys are off by default, double-quoted names fall back to strings, and `1='1'` is false ([SQLite, Quirks](https://www.sqlite.org/quirks.html)).
- Fact: SQLite's file is a B-tree of fixed pages with a 100-byte header, and its WAL has its own frame format ([SQLite file format](https://www.sqlite.org/fileformat2.html)).
- Fact (repo): ADR 0040 rejected a runtime for `std.sql` over SQLite and rejected typed queries and a SQL subset together, because Oska has no user macros and a SQL subset needs a compiler parser (`docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md`).

Inference: three sub-readings, with different verdicts.

| Sub-reading | What it means | Verdict |
| --- | --- | --- |
| File-format parity | The store writes a real SQLite file | Reject. It needs a B-tree page engine, a pager, a free list and positional I/O, none of which exist, and it drops per-record seals, the chain and the labels, which are the reason ADR 0040 chose a native store. |
| SQL-dialect parity | A SQL front end with SQLite's grammar and quirks | Reject as a mode. SQLite's own quirks list is mostly behaviour that is wrong for an agent (silent type coercion, NULL primary keys). Matching it would copy the hazards the typed API removes. A checked SQL subset stays a later layer (ADR 0040), and it should be stricter than SQLite, like its `STRICT` tables. |
| Semantic parity as a test oracle | The same operations on the typed store and on SQLite give the same rows | Accept, as a test, not a mode: a differential test runs a generated sequence of `put`, `delete` and `scan` on the store and on a SQLite table and compares results. This gives the store an independent check of its query semantics (order of results aside, which the store defines as first-written order). |
| Data parity (export) | Move data to and from SQLite | Accept as an export and import tool in section 2.4. |

### Which reading, and which to build

- Inference: The user most likely means reading (a). Reasons: the question puts "parity" in a list about reliability and corruption ("like RAID parity or ZFS checksums" is the usual use of the word for storage); the store already speaks of checksums and a hash chain; and reading (b) would contradict a recent, explicit ADR. I cannot confirm this from the question alone, so the question stays open, and the recommendation below covers both.
- Recommendation: build (a) as an opt-in mirror mode with `scrub` (stage 1), after the signed checkpoint and the machine-readable errors. Do not build (b) as a mode. Use SQLite as a test oracle and an export target.

## Open questions

1. Where does the signed checkpoint live, and which capability holds the signing key? (Same as the prior note's open question 5.)
2. Should a snapshot keep a per-key history tail, so `history` and audit survive snapshots?
3. Is a mirror on one directory worth shipping, or should it require a second `DirWrite` so that the copies can be on different disks?
4. Is a batch record a new record kind, or a begin/commit pair? This decides the TLA+ change.
5. Whether `put` should refuse a value classified above the store's ceiling, or label the record with the value's own level; it depends on how ADR 0029's flag is exposed at run time (it says "no runtime flag is expected").
6. Not verified: Btrfs checksum documentation (the page failed to load) and Daniel Luu's "Files are hard" (the site redirected from HTTPS to HTTP, and I did not follow it); LMDB and RocksDB docs were not read for this note (the prior note covers RocksDB). The ZFS concepts page I read first did not mention checksums or scrub; the claims above come from the pool concepts page. Apple's `F_FULLFSYNC` and Microsoft's `FlushFileBuffers` pages were not read; I rely on `docs/runtime.md` for them.

## Recommendations, ranked

This table was re-ranked on 2026-11-29 (items marked "Follow-up"), on 2026-11-30 ("Second follow-up") and again on 2026-11-30 ("Third follow-up (versioning)"). ADR 0053 (on branch `spec/store-improvements`) accepts the signed checkpoint, a format version and the batch. Rank numbers quoted in the older sections ("rank 6" and so on) are the ranks at the time each section was written; use the row text, not the number, to find an item.

| Rank | What | Size | Touches | New ADR? |
| --- | --- | --- | --- | --- |
| 1 | Machine-readable `StoreError` (variants with fields, stable `S`-codes, `to_json` in the RFC 9457 shape), plus `store.describe` and `store.verify` (report only) | Small (days) | `store.osk`; `docs/guide/store.md`; ADR 0040 (no change) | No |
| 2 | Second follow-up: cache the HKDF extract step per open (and review a per-epoch record key), and record the per-primitive costs in the store benchmark | Small | `store.osk` (`derive`); `crates/oska-check/src/std/hkdf.osk`; a crypto note in ADR 0040's consequences | No (a review note) |
| 3 | Follow-up: a store benchmark (`scripts/bench-native.sh` workloads for put, open, scan, snapshot at 1k, 10k, 100k records) and a "limits and when to leave" section in the guide | Small | `scripts/bench-native.sh`; `docs/design.md`; `docs/guide/store.md` | No |
| 4 | Third follow-up (versioning): per-key revision numbers (`get_rev`), `put_if` and `delete_if` with a typed `Conflict(expected, actual)` error, and `changes_since(seq)`, bounded with a cursor | Small to medium | `store.osk` (the in-memory `State` keeps the last sequence per key); `docs/guide/store.md`; no format change | No (an ADR 0040 amendment note) |
| 5 | Signed checkpoint closing tail truncation and rollback, with its TLA+ invariant and an attack test | Medium | ADR 0040 ("a later spec"); `formal/tla/StoreLog.tla`; ADR 0012 (Ed25519) | Probably an ADR 0040 amendment, since it adds a key |
| 6 | Test hardening: I/O-error sweep, seeded model-based test against a `Map`, file fuzzer, directory-sync mutation, mutation script in CI; extend `CrashHost` to reorder unsynced writes | Medium | `crates/oska-run/src/crash_fs.rs`; `crates/oska-run/tests/store_attacks.rs`; `docs/agents/formal.md` | No |
| 7 | Atomic `batch` (one append, one sync: the group commit for a single writer) with `plan` (dry run) and an optional write id (idempotency), after a TLA+ change | Medium | `StoreLog.tla`; `store.osk` | Yes, a short ADR or an ADR 0040 amendment (new record kind) |
| 8 | Second follow-up: explicit store mode `Sealed` (default), `Authenticated` (plaintext, keyed or signed head every N records) and `Plain` (hash chain plus ADR 0053's checkpoint); `Plain` and `Authenticated` accept only `Public` labels, are chosen at create through a visible capability, and show in `store.describe` and the authority report | Medium | ADR 0040; ADR 0053 (the format header, the checkpoint); ADR 0029; GLOSSARY "Store key", "Record label" | Amendment to ADR 0040, with a new glossary term "Store mode" |
| 9 | Follow-up: automatic snapshot policy (after N records or M bytes), snapshot written as many lines instead of one, and streaming replay (read the log in chunks, not as one text) | Medium | `store.osk`; the file API (a ranged or line read); `docs/runtime.md`; `StoreLog.tla` (snapshot shape) | Amendment to ADR 0040 |
| 10 | Third follow-up (versioning): `history(key)`, `get_at(seq)`, `diff` and `restore`, an explicit retention policy applied at snapshot, a redacted-leaf line format so erased bodies keep the chain, and per-subject erasable keys; history needs its own capability and each version's label is joined with later labels | Large | ADR 0040; ADR 0053 (checkpoints must stay checkable after a snapshot); ADR 0029; `formal/tla/store-log.md` | Yes |
| 11 | Format marker and schema version in the header, and `open_migrating` | Medium | `store.osk`; the guide | Amendment to ADR 0040 |
| 12 | Third follow-up (versioning): per-record schema tag and schema fingerprint in the header, upcasting on read, a `migrate` record that keeps the chain, and compatibility rules checked like Avro's (extends the previous row) | Medium | `store.osk`; `crates/oska-check/src/std/json.osk` (`Schema`); ADR 0040; ADR 0053 (format version) | Amendment to ADR 0040 |
| 13 | Second follow-up: write receipts `(seq, head)`, `store.explain(query)`, a `StoreTools` toolset over a narrowed store (read-only, `scope(prefix)`, write-only inbox), and redacting projections for LLM reads | Medium | `crates/oska-check/src/std/mcp.osk`; `crates/oska-run/src/approval.rs`; ADR 0029 (sink ceilings) | Short ADR for the tool surface |
| 14 | Query layer (`or`, `not`, comparisons, `text_contains`, `order_by`, `limit` with cursor) with declared in-memory secondary indexes: hash index for equality, ordered index for range and `order_by`, rebuilt on open | Medium | `store.osk`; ADR 0033 (sorted lists, B-tree waits); ADR 0028 (`Map`) | No |
| 15 | Second follow-up: opt-in compression of snapshots and batches (an LZ4-style block first), in units that never mix labels or writers, with an authenticated output-size bound; off by default; none per record | Medium to large | `store.osk`; the snapshot and batch formats; `formal/tla/store-log.md`; RFC 8878 security rules | Yes |
| 16 | Opt-in mirror mode with `scrub` and repair (reading 5a, stage 1) | Medium to large | `store.osk`; `StoreLog.tla` (two files); `docs/runtime.md` | Yes (a mode changes the on-disk layout); ADR 0053 on branch `spec/store-improvements` drops mirror mode for now |
| 17 | Classification ceiling on `put` and subkeys per level, when ADR 0029 is built | Medium | ADR 0029, spec #770, ADR 0040 | Amendment to ADR 0040 |
| 18 | Second follow-up: per-agent subkeys derived from the store key (HKDF with an agent id) and a canonical, hash-stamped export (RFC 8785 style) | Small to medium | `store.osk`; ADR 0029 for per-level subkeys | No |
| 19 | Key rotation and optional size padding | Medium | `store.osk` | No |
| 20 | SQLite as a differential-test oracle and an export tool (reading 5b, as a test and export, not a mode) | Small to medium | `crates/oskac/tests`; `std.sql` has no runtime yet | No |
| 21 | Follow-up: larger-than-memory shape: log in segments, an in-memory offset index (key, segment, offset, length) with values read on demand, merge of old segments, hint files for fast open | Large | the file API (positional read); `store.osk`; `StoreLog.tla` (segments); ADR 0040 | Yes |
| Later | Persisted secondary indexes, parity groups (erasure-coded stripes), a checked SQL subset, sharding by record type (already possible as several stores), a SQLite-format mode (recommended against) | Large | ADR 0040 | Yes |

## Sources

External (accessed 2026-11-29):

- SQLite, How SQLite Is Tested: https://www.sqlite.org/testing.html
- SQLite, Checksum VFS: https://www.sqlite.org/cksumvfs.html
- SQLite, Database File Format: https://www.sqlite.org/fileformat2.html
- SQLite, Quirks, Caveats, and Gotchas: https://www.sqlite.org/quirks.html
- SQLite, Transaction: https://www.sqlite.org/lang_transaction.html
- FoundationDB, Testing: https://apple.github.io/foundationdb/testing.html
- OpenZFS, zpoolconcepts(7): https://openzfs.github.io/openzfs-docs/man/master/7/zpoolconcepts.7.html
- OpenZFS, zfsconcepts(7) (read; had no checksum text): https://openzfs.github.io/openzfs-docs/man/master/7/zfsconcepts.7.html
- Linux man-pages, fsync(2): https://man7.org/linux/man-pages/man2/fsync.2.html
- Pillai et al., All File Systems Are Not Created Equal (OSDI 2014): https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai
- RFC 8439, ChaCha20 and Poly1305: https://www.rfc-editor.org/rfc/rfc8439
- RFC 8452, AES-GCM-SIV (cited from the prior note, not re-read): https://www.rfc-editor.org/rfc/rfc8452
- RFC 9162, Certificate Transparency 2.0 (cited from the prior note, not re-read): https://www.rfc-editor.org/rfc/rfc9162
- RFC 9457, Problem Details for HTTP APIs: https://www.rfc-editor.org/rfc/rfc9457
- IETF draft, The Idempotency-Key HTTP Header Field: https://datatracker.ietf.org/doc/draft-ietf-httpapi-idempotency-key-header/
- Attempted, not read: https://btrfs.readthedocs.io/en/latest/Checksums.html (failed to load); http://danluu.com/file-consistency/ (HTTPS redirected to HTTP, not followed).

Repo (checked 2026-11-29): `crates/oska-check/src/std/store.osk`; `crates/oska-check/src/std/ed25519.osk`; `crates/oska-run/src/crash_fs.rs`; `crates/oska-run/src/approval.rs`; `crates/oska-run/tests/store_attacks.rs`; `docs/guide/store.md`; `docs/runtime.md`; `docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md`; `docs/adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md`; `docs/adr/0017-compliance-reports-are-self-assessments.md`; `formal/tla/StoreLog.tla`; `formal/tla/store-log.md`; `GLOSSARY.md`; `docs/research/2026-11-ai-first-data-stores.md`.

Prompt-injection attempts: none seen in the pages read.

---

## Follow-up, 2026-11-29: performance, indexes and larger data sets

Date of access: 2026-11-29. The questions: (1) how to improve `std.store` performance; (2) whether indexing is possible; (3) how to support larger data sets and where the store stops being the right tool. The ranked table above now includes the items from this section. "Inference:" marks my own conclusions.

### F0. What the code does that decides performance

All of this is read from `crates/oska-check/src/std/store.osk` unless another path is given.

- Fact (repo): `commit` runs, for every `put` and `delete`: hash the body (SHA-256), `restrict_to_file("log")`, `append` one line, `sync` the file, then update the in-memory state. One sync per record.
- Fact (repo): sealing a record is HKDF twice (record key and nonce key), SHA-256 of the nonce key and plaintext, then ChaCha20-Poly1305, then hex encoding. All of it is Oska code (ADR 0012; the file header).
- Fact (repo): `open` calls `read_log`, which does `read_to_string` on the whole `log`, and `replay` walks the text. The state is two `Map`s (`index`, `labels`) in memory, plus the last line. The snapshot is one sealed line holding every live record (`snapshot_text`, and the comment above `Store.snapshot`).
- Fact (repo): a snapshot is explicit only; "Without a snapshot the log only grows" (`docs/guide/store.md`).
- Fact (repo): `Map` has an entry limit of 4,194,304 by default (`P0044`, `docs/runtime.md`); `--max-memory` is an opt-in bound that each backend counts in its own way (`docs/runtime.md`, `P0040`).
- Fact (repo): every store call is Oska code, so it costs steps (ADR 0021) on both backends, and the native backend runs program logic 40 to 118 times faster than the interpreter on the repo's own workloads (`docs/design.md`, "Native backend benchmark"). The repo has no benchmark of `std.store` (`scripts/bench-native.sh` lists loop, text, bulk-text, lists, recursion and site only).

### F1. Measurements I made (indicative only)

Because the repo has no store benchmark, I ran one throwaway program (not committed): a record of a text field and an integer, `put` of N distinct keys, then an open of the resulting store. The binary was built by the debug-profile `oskac` in the checkout (`target/debug/oskac`), on a 4-core virtual machine with a virtio disk and a local filesystem, one run each, no repeats, so the numbers have large error bars and the machine's `fsync` cost is whatever that disk gives. Treat them as orders of magnitude.

| Measurement | Result |
| --- | --- |
| Log size per record (about 50 bytes of value) | 381 bytes (200 records gave 76,232 bytes; 5,000 gave 1,952,233 bytes, 390 bytes each) |
| Native: 200 `put`, one open | 0.23 s wall, about 1.1 ms per `put` including the process start and the open |
| Native: 5,000 `put` into a new store | 4.4 s wall (3.0 s user, 0.3 s system, so about 1.1 s waiting for sync): about 0.9 ms per `put` |
| Native: open of 5,000 records (no writes) | 1.55 s wall, 1.52 s user, 0.008 s system: about 0.31 ms per record, all CPU |
| Native: peak memory of that open | about 13 MB (maximum resident size of the process) |
| Interpreter (`oskac run --interpret`): 200 `put` | 4.3 s, about 20 ms per `put`, including checking the program |
| Interpreter: open of 200 records | about 3 s, about 15 ms per record (inferred from the second run minus the first) |

Inference from these numbers:

- The cost is CPU, not disk. On this machine a write is about 0.9 ms, of which a sync is a fraction (about 0.2 ms per record from the system and wait time) and the Oska crypto and JSON code is most of it. Batching syncs would help on a slow disk (a spinning disk or a cloud volume with a high sync latency) more than here. A sync on such a disk is commonly in the millisecond range; I did not measure one.
- Open time is linear in the log: at the measured 0.3 ms per record, 100,000 records would take about 30 s and 1,000,000 about 5 minutes, native. That is the practical size limit today, before the memory limit (4 million entries) matters. This is an extrapolation; it was not measured above 5,000 records.
- The log is about 7 to 8 times larger than the value, because the header, the hash and the nonce are text and the sealed bytes are hex (two characters per byte).
- The interpreter is about 20 to 50 times slower than native here, in line with the ratios in `docs/design.md`. A program that uses the store for anything but a demo should be built natively.
- Not measured: scan time, snapshot time, memory per live record, a store on a slow disk, a release-profile `oskac`. These are the first things a real benchmark (rank 2 in the table) should cover.

### F2. Performance improvements

#### Write path and sync batching

- Fact: PostgreSQL group commit makes concurrent sessions share one WAL flush; `commit_delay` makes a leader wait so others can join, and it only helps when there are concurrent commits and throughput is limited by the commit rate ([PostgreSQL, WAL configuration](https://www.postgresql.org/docs/current/wal-configuration.html)).
- Fact: SQLite in WAL mode with `synchronous=FULL` syncs the WAL on every commit; with `NORMAL` a commit does not sync, and a transaction can be lost after a power failure ([SQLite, WAL](https://www.sqlite.org/wal.html)).
- Fact: RocksDB by default flushes the WAL after every user write, which guarantees process-crash consistency; `manual_wal_flush` and `disableWAL` change that ([RocksDB, WAL](https://github.com/facebook/rocksdb/wiki/Write-Ahead-Log-(WAL))). That page does not describe group commit or sync settings, so I make no claim about them.
- Inference: The store has one writer, so classic group commit (many committers sharing one sync) does not apply, except between tasks that share the one `Store` value, which Oska's capability rules make awkward (ADR 0046). The equivalent for one writer is a **batch**: many records, one `append` of several lines, one `sync`. This is the batch of rank 5 in the table, and it is the only change that keeps the rule "`Ok` means durable".
- Inference: A weaker, explicit option is `put_deferred` plus `flush()`: the `put` returns `Ok(Pending)`, and only `flush` makes the pending writes durable and returns `Ok`. That keeps the promise (nothing is called durable before the sync) and gives the SQLite `NORMAL` trade-off in a typed way. The model would need an "acknowledged" action that follows the sync for a group of writes, which `StoreLog.tla` already has for one (`AckAfterSync`, `formal/tla/store-log.md`). Do not offer a mode that returns `Ok` before sync: that is the `StoreLogAckEarly` model that must fail.
- Inference: Cheaper steps inside a write: keep one open file capability across writes instead of `restrict_to_file` for each `commit`; derive the per-record keys without recomputing `HKDF extract` (the extract step of `hkdf.extract(Secret.new("oska.store.v1"...), key)` runs on every record and could be done once per open). These are small and safe; I have not measured how much of the 0.9 ms they are, and the rank 2 benchmark should decide.
- Inference: Fewer bytes: hex doubles the sealed part, and a binary record (length-prefixed bytes with a checksum) would cut the log by about half and the parse work by more. It changes the format, so it belongs with the format marker (rank 7).

#### Read path

- Fact (repo): `get`, `len`, `label` read the in-memory `Map`; only `scan` is linear (`docs/guide/store.md`).
- Inference: `get` is already O(1); the read path to improve is `scan`, with indexes (F3) and with a cursor so that a scan does not build the whole result list.

#### Open and replay time

- Fact: Bitcask rebuilds its in-memory key directory on open by scanning the data files, and uses hint files (position and size of each value, not the value) to make that startup faster ([Bitcask design paper](https://riak.com/assets/bitcask-intro.pdf)).
- Fact: SQLite's WAL is checkpointed when it reaches about 1,000 pages (about 4 MB) by default, and read speed falls as the WAL grows, so frequent checkpoints favour reads ([SQLite, WAL](https://www.sqlite.org/wal.html)).
- Inference: The Oska store's snapshot is its checkpoint, but it is manual. The default should be automatic: take a snapshot when the log passes N records or M bytes since the last one, inside `commit`, using the same ordered steps as the explicit call (`formal/tla/store-log.md`). Pick N from the benchmark so that the open time is under a chosen bound; at 0.3 ms per record, 10,000 records of tail is about 3 s.
- Inference: The snapshot is one line holding every live record, so reading it needs the whole text and a single seal over all of it. Written as many sealed lines (each live record under its own key, like a log line), it can be read in a stream and checked line by line with the same chain. That also means a damaged snapshot loses one record's worth of checking, not the whole file's. This is a format change (rank 6) and needs the TLA+ snapshot step restated.
- Inference: The replay itself spends its time in hex decoding, ChaCha20, SHA-256 and JSON parsing, all in Oska. Two safe cuts: (a) on open, verify the hash chain and the seal as now, but skip the JSON decode for records that a later record overwrites (the later write wins; decode only the final version of each key); (b) once Oska has a native `sha256` and ChaCha20 intrinsic in `std.rt` (ADR 0012 keeps crypto in Oska, so this is a policy question, not just a speed one), the cost would fall by a large factor. I do not recommend (b) without a decision on ADR 0012.

#### Snapshots and compaction

- Fact: LevelDB converts a log to a sorted table at about 4 MB by default, merges files across levels, and drops overwritten values and, once no higher level overlaps, deletion markers ([LevelDB, implementation notes](https://github.com/google/leveldb/blob/main/doc/impl.md)).
- Fact: RocksDB compaction trades amplifications: leveled compaction minimizes space amplification at the cost of write and read amplification, and tiered does the opposite ([RocksDB, Compaction](https://github.com/facebook/rocksdb/wiki/Compaction)).
- Fact: Bitcask marks a delete with a tombstone and removes it in the next merge, which keeps only the latest live value of each key from the immutable files ([Bitcask design paper](https://riak.com/assets/bitcask-intro.pdf)).
- Inference: In the Oska store the snapshot is already the compaction: it drops overwritten and deleted records. The gap is that it runs only on request, and that it rewrites all live data each time (the write amplification is 1 over the live set per snapshot). With automatic snapshots every N records, the amplification is (live set) / N per record, so N should scale with the live set (for example, snapshot when the tail is larger than a fixed fraction of the live size), as a leveled design's size ratio does. A snapshot while the writer runs blocks that writer, because there is no background task holding the write capability; in a single-writer embedded store that pause is the cost to state in the guide.
- Inference: A tombstone for `delete` of a missing key is written today (`docs/guide/store.md`); skipping the write when the key is absent would remove one source of log growth, but it would also change what the audit log shows. Decide with the audit item (section 3).

#### Memory use

- Fact (repo): the state holds every live record decoded (`index: Map<key, T>`) and a label per key (`labels: Map`), and the log text during replay (`State`, `read_log`).
- Inference: Peak memory on open is about the log text plus the decoded records, so a 1 GB log needs more than 1 GB. The streaming read (rank 6) lowers the peak to the live set alone. `--max-memory` (`docs/runtime.md`) will stop a program that goes over, and that is a reason to document the rule of thumb in the guide: live set (decoded) plus the largest chunk read.
- Inference: `labels` could be one `Label` per distinct label value and an index per key into that small list, since the store has only a handful of labels (and only `public` today). That saves one value per record, small but free.

### F3. Indexing

- Fact (repo): there are no indexes; `scan` reads every live record, and the budget counts the live records the scan would examine (`docs/guide/store.md`).
- Fact (repo): `Map` is insertion-ordered with a fixed hash and a probe limit (ADR 0028). `SortedMap` and `SortedSet` are sorted lists with binary search, and a B-tree "waits" (`docs/adr/0033-sortedmap-and-sortedset-are-sorted-lists-with-binary-search-and-a-b-tree-waits.md`).

**In-memory secondary indexes rebuilt on open.**

- Inference: Yes, and this is the right first step. The log is the source of truth; an index is a pure function of the live records, so it needs no file, no crash model and no change to the signed chain. It is built after `recover` from the decoded records, and kept in step by `put` and `delete` after the append and sync succeed. A crash loses nothing, because the index is rebuilt from the log.
- Inference: The two index kinds the typed query needs: a **hash index** (a `Map<field value, List<key>>`) for `int_eq` and `text_eq`, and an **ordered index** (a `SortedMap`, ADR 0033) for `int_ge`, `int_le`, `text_starts_with` and `order_by`. Binary search over a sorted list costs O(n) per insert, which is fine up to some thousands and bad at millions; the ADR 0033 B-tree decision ("waits") is the dependency for a large ordered index.
- Inference: **Declaring an index.** The index must be named in the codec or at open time as a field function, the same way a query names fields: `store.Index.int(|i: Item| i.qty)`. A query that uses a declared field then costs the matches, not the store. The `Budget` rule should count examined records, as it already says, so an indexed scan passes a budget a full scan fails.
- Inference: **Cost on open.** Building an index is one pass over the decoded records (plus the sort), small next to the 0.3 ms per record of replay.

**Persisted indexes.**

- Inference: Not in the first versions. A persisted index is a second file whose state must agree with the log after a crash: it needs its own sync order, a check on open that it matches the log's head, and a fallback to rebuild when it does not. That is what Bitcask's hint files are: an optimization that the store can always rebuild from the data files ([Bitcask design paper](https://riak.com/assets/bitcask-intro.pdf)). The Oska equivalent is an **index hint file** written with each snapshot, carrying the head hash it was built at, and ignored (rebuilt) when the hash does not match. Add it only after the benchmark shows open time dominated by the index build, which I expect it will not be.

**Interaction with the signed log and labels.**

- Inference: An index must not be part of the signed or hashed log. If it were, its bytes would have to be derived in the same order everywhere, and a bug in the index would look like tampering. Keep it derived and disposable.
- Inference: **Labels.** An index entry is a key and a field value from a decoded record. If the field is `Restricted` text, the index holds that text in memory, and a scan through the index must still give the stored label with each row. Rules: (a) an index is per view: a `Reader` or a narrowed store builds only over the records it may see (the prior note's point on pgvector: filter before ranking); (b) an index that covers a classified field is itself classified at the field's level, and its values may not be used by a lower-ceiling view; (c) a query that matches on a classified field through an index must give the same rows as a scan, which a differential test can check. Classification is `public` only today, so (b) is a rule to write down, not code.
- Inference: **Untrusted text.** Index keys derived from `Untrusted<String>` fields stay untrusted values; a hash index must compare them exactly and must not build a structural value from them.
- Inference: **Crash safety.** An in-memory index has none to lose. A persisted one would need a model; defer.

### F4. Larger data sets

#### Where the limits are

- Fact (repo): the state is in memory, the log is read as one text, `Map` stops at 4,194,304 entries by default, and one writer holds a lock (`docs/guide/store.md`; `docs/runtime.md`).
- Fact: the prior note already says that the log-plus-snapshot design is memory-bound and suited to megabytes to low gigabytes (`docs/research/2026-11-ai-first-data-stores.md`).
- Inference: With the measured costs, the practical limits today are: open time (minutes at a million records), memory (log text plus live records), and one scan reading everything. The first limit reached is open time, then memory.

#### Log segmenting and an offset index

- Fact: Bitcask has one active data file; when it reaches a size threshold it is closed and becomes immutable, and the key directory in memory maps each key to the file, offset and size of its latest value, so a read is one seek; the key directory must fit in RAM, and the authors say it stays well under 1 GB for many millions of keys ([Bitcask design paper](https://riak.com/assets/bitcask-intro.pdf)).
- Fact: LevelDB keeps its log to about 4 MB and its tables in levels, with a manifest listing the tables, and opens tables lazily ([LevelDB, implementation notes](https://github.com/google/leveldb/blob/main/doc/impl.md)).
- Inference: The Bitcask shape fits Oska's store better than an LSM: the log is already the data, records are immutable and separately sealed, and the chain is a log property. The change: split `log` into `log.000001`, `log.000002` ... of a fixed size, link the chain across them (each segment's first record names the last hash of the one before, which the existing chain already does), keep in memory only `key -> (segment, offset, length, label)` instead of the decoded value, and read and open a record on demand. Memory becomes proportional to the number of keys, not the data size. Open time stays linear in the number of records unless a **hint file** per closed segment gives the keys and offsets without reading the values (the Bitcask hint file).
- Inference: This needs a positional read of a file (`FileRead.read_at(offset, length)`), which the file API lacks (the prior note listed it as missing; I did not find it added). It needs the TLA+ model to cover segments and the rename of a sealed segment, and the guide's rule on `Reader` (which sees the log as it was at open) to cover a segment that a merge removes. This is the large rank 13 item and it needs an ADR.
- Inference: `scan` in this shape reads each record from disk, so its budget must count bytes read as well as records examined, or a scan over a million records is a million reads.

#### `mmap` or `read`

- Fact: a CIDR 2022 paper argues that `mmap` is not a suitable replacement for a DBMS buffer pool; it says several popular systems first used it for larger-than-memory data and then replaced it after significant engineering cost ([Crotty, Leis and Pavlo, "Are You Sure You Want to Use MMAP in Your DBMS?"](https://db.cs.cmu.edu/mmap-cidr2022/)). The page I read did not list the specific problems.
- Fact (repo): Oska does not expose `mmap` to programs (prior note).
- Inference: Use positional `read` calls with a small cache, not `mmap`. Reasons specific to Oska: a read error must come back as an `IoError` value, which a mapped read does not give a program that has no signal handler, and confined file capabilities (ADR 0008) are easier to state for `read_at` than for a mapping. I did not read the paper's detail on these points, so this is my reasoning, not the paper's claim.

#### Compaction and garbage collection of segments

- Inference: With segments, the snapshot becomes a **merge**: take the closed segments, write a new segment of only the live records (as Bitcask merges do), write it to a temporary name, sync it, rename it, sync the directory, then remove the old segments. That is the existing snapshot order (`formal/tla/store-log.md`) applied to a segment set, and the "log's front is dropped only after a durable, intact snapshot covers it" invariant (`TruncateOnlyAfterDurableSnapshot`) already states the safety rule. Merge only closed segments, so the writer is never blocked by more than the switch of a segment. Choose segments to merge by the share of dead records in each (a garbage ratio), not by age.
- Inference: A merge breaks the history that audit and time travel use (section 3, and the prior note's time-travel item): decide whether merged-away records are kept in an archive segment that is chain-linked but not loaded.

#### Bounded memory, limits for scans and budgets

- Inference: A store should have declared limits, set at open, that `put` enforces: a maximum value size (SQLite's default maximum string is 1,000,000,000 bytes, and it advises lowering it to a few million bytes for security-sensitive programs, [SQLite, limits](https://www.sqlite.org/limits.html)), a maximum record count, a maximum total log size. A put over a limit returns a typed error (`Limit(kind, limit, actual)`, part of the machine-readable errors in rank 1) and writes nothing. Today only the `Map` entry limit (a panic, `P0044`) stops growth, and a panic is a poor way for a store to refuse a write.
- Inference: Scans: keep the row budget as an input bound, add a **result limit** and a cursor, and (with segments) a **byte budget**. All three are plain integers an agent can set, in the style of the existing budget.

#### Sharding by record type

- Inference: One `Store<T>` is already one type per directory, and a program may open several directories. "Sharding by record type" is therefore already possible and needs nothing new; it gives per-type logs, per-type keys (so subkeys per classification fall out), and one lock per type. What it lacks is an atomic write across two stores. If a program needs that, it is a reason to want one log with several tables (the prior note's open question 4), not a reason to add distributed transactions. Sharding by key range or hash inside one type is possible with segments but adds a router and two-phase writes; I recommend against it for an embedded single-writer store.

#### Where the store stops being the right tool

- Fact: SQLite's own documentation recommends a client/server database when the data is across a network, many writers are needed, or the data approaches a terabyte ([SQLite, appropriate uses](https://www.sqlite.org/whentouse.html), cited in the prior note). SQLite's file limit is about 281 TB at the largest page size ([SQLite, limits](https://www.sqlite.org/limits.html)).
- Inference: Proposed rule of thumb for the guide, to be checked against the benchmark: the log-and-snapshot store as built is for up to about a few hundred thousand records or a few hundred megabytes, with an open time of seconds; the segmented store (rank 13) would stretch that to tens of millions of keys if the key index fits in memory; beyond that, or when any of these is true, use an external database over `std.sql`: more than one writer or more than one machine, data that does not fit with its keys in memory, ad hoc queries across fields not declared as indexes, joins, or a need for replication or point-in-time recovery.
- Fact (repo): `std.sql` has no runtime today (`E0371`, prior note), so "use `std.sql`" is not yet an answer. Until it has one, the guide should say that the store has no larger sibling in Oska, and the export in section 2.4 (JSON lines, later a SQLite file) is the way out.
- Inference: Keep the typed-query rule when handing over: a program that outgrows the store should keep its `Codec` and its field functions and let a SQL layer compile the same `Query` to a `sql"..."` literal checked against the schema (ADR 0040, "a checked SQL subset is a later layer"). That keeps the checker's guarantees across the boundary.

### F5. Open questions from the follow-up

1. Does a real disk change the picture? My measurement had a cheap sync; the benchmark should record the sync latency of the machine alongside every result.
2. Is a native intrinsic for SHA-256 and ChaCha20 in `std.rt` acceptable under ADR 0012, or must the store stay on Oska code for crypto?
3. Should the byte format change to binary at the same time as the segment format, so there is one format version bump?
4. What is the default snapshot policy, and who is told that a snapshot blocks the writer?
5. How does `Reader` (which sees the log as it was at open) behave when a merge removes a segment under it?
6. Not verified: SQLite's index B-tree layout (I did not read it for the follow-up); LMDB docs (not read); the specific objections in the mmap paper (the page I read gave the conclusion but not the list); RocksDB group commit (the WAL page does not cover it). I did not run a release-profile build or repeat any measurement.

### F6. Sources for the follow-up

External (accessed 2026-11-29):

- Bitcask design paper: https://riak.com/assets/bitcask-intro.pdf
- SQLite, Write-Ahead Logging: https://www.sqlite.org/wal.html
- SQLite, Limits: https://www.sqlite.org/limits.html
- SQLite, Appropriate Uses (cited from the prior note, not re-read): https://www.sqlite.org/whentouse.html
- PostgreSQL, WAL configuration: https://www.postgresql.org/docs/current/wal-configuration.html
- RocksDB wiki, Write Ahead Log: https://github.com/facebook/rocksdb/wiki/Write-Ahead-Log-(WAL)
- RocksDB wiki, Compaction: https://github.com/facebook/rocksdb/wiki/Compaction
- LevelDB, implementation notes: https://github.com/google/leveldb/blob/main/doc/impl.md
- Crotty, Leis and Pavlo, Are You Sure You Want to Use MMAP in Your DBMS? (CIDR 2022): https://db.cs.cmu.edu/mmap-cidr2022/

Repo (checked 2026-11-29): `crates/oska-check/src/std/store.osk`; `docs/guide/store.md`; `docs/runtime.md`; `docs/design.md` ("Native backend benchmark"); `scripts/bench-native.sh`; `formal/tla/store-log.md`; `docs/adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md`; `docs/adr/0028` (Map); `docs/adr/0033-sortedmap-and-sortedset-are-sorted-lists-with-binary-search-and-a-b-tree-waits.md`; `docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md`; `docs/research/2026-11-ai-first-data-stores.md`. The local measurement used `target/debug/oskac` and a throwaway program that is not in the repo.

Prompt-injection attempts: none seen in the pages read.

---

## Second follow-up, 2026-11-30: unencrypted mode, the real cost of encryption, compression, and more agent features

Date of access: 2026-11-30 (all external pages read that day). The questions: (1) what does encryption actually cost in the store; (2) how could the store also keep data unencrypted but tamper-evident; (3) could it compress, and how safely; (4) what else helps AI-first and secure-by-default use. The Summary and the ranked table above include the new items, marked "Second follow-up". "Inference:" marks my own conclusions. I did not repeat items that the first note or the earlier sections already rank (the MCP facade idea, `scope(prefix)`, batches and `plan`, cursors and limits, key rotation, the signed checkpoint as a need).

### G0. Where the repo stands (changes since the first note)

- Fact (repo): ADR 0053 is on branch `spec/store-improvements` (`docs/adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md`). It accepts a checkpoint (sequence plus head hash) signed with Ed25519 and kept by a separate checkpoint capability; a format version in the store header; and a batch that is one append and one sync. It says a new store must be created with the checkpoint capability, and it drops the mirror mode for now.
- Fact (repo): `std.ed25519` can only verify: "There is no signing and no key generation" (`crates/oska-check/src/std/ed25519.osk`, header comment). Inference: ADR 0053 needs a signer somewhere. Either the checkpoint capability signs on the host side, or `std.ed25519` gains signing (a larger crypto task, with constant-time rules, ADR 0012). The spec for ADR 0053 should say which; this affects every cost estimate for signing below, which I could not measure.
- Fact (repo): GLOSSARY says the Store key "seals the records of one store at rest" and that "holding the directory capability without the store key gives no access to the contents"; the Record label is the classification and trust written with each record (`GLOSSARY.md`, "Store key", "Record label").
- Fact (repo): `std.compression` does not exist. A search of `crates/oska-check/src/std/`, the crate manifests and the ADRs found no DEFLATE, gzip, zlib, LZ4 or zstd code or dependency (the only hits were an unrelated word in ADR 0010). Everything the store needs in compression would be new code written in Oska, under ADR 0012's rule that crypto-adjacent formats are written in Oska.

### G1. The real cost of encryption in the store today

#### What I measured

Method (indicative only): a throwaway Oska program per primitive, built natively with `target/debug/oskac build` (the debug-profile compiler in the checkout, as in the first follow-up), looped 2,000 times on constant, record-sized inputs, timed with `time`, on the same 4-core virtual machine. One run each, no repeats, so error bars are large. Inputs were the sizes the store uses: a 60-byte plaintext and a 120-byte header for the seal; a 330-byte line for the hash. The programs are not committed. The empty-loop control took under 1 ms. I did not download any code.

| Primitive (as `store.osk` calls it) | Time per call | Source of the call |
| --- | --- | --- |
| `hkdf.extract` of the constant salt and the store key | about 98 µs | `derive` in `crates/oska-check/src/std/store.osk` |
| `hkdf.expand` to 32 bytes | about 117 µs (derived: (extract + 2 expands) = 332 µs) | `derive` |
| One `derive` (extract plus expand) | about 215 µs | `derive` |
| `chacha20poly1305.seal`, 60-byte plaintext, 120-byte AAD | about 75 µs | `seal` |
| `sha2.sha256` of a 330-byte line | about 22 µs | `hash`, and the nonce in `seal` |
| `json.encode` plus `json.parse` of one record | about 8 µs | `body_of`, `replay` |
| `to_hex` of 90 bytes | about 1 µs | `seal` |
| `hmac.sha256` of a 300-byte message | about 153 µs | not called by the store today |
| `append` plus `sync` of a 330-byte line to a local file | about 174 µs (the append alone is a few µs) | `commit` |

Per record, the store calls `derive` twice on a write (record key, nonce key) and once on a read (the key; the nonce is in the line), per `seal`, `unseal` and `derive` in `store.osk`.

#### What that means for a `put` and a replayed record

Inference, from the table and the 0.9 ms `put` and 0.31 ms replay in section F1:

| Part of one `put` (about 0.9 ms) | Estimate | Share |
| --- | --- | --- |
| Two HKDF derivations | about 430 µs | about 48% |
| ChaCha20-Poly1305 seal | about 75 µs | about 8% |
| SHA-256 of the line (chain hash) | about 22 µs | about 2% |
| SHA-256 for the nonce | about 10 to 22 µs | about 2% |
| JSON and hex | about 10 µs | about 1% |
| File append plus sync | about 174 µs | about 19% |
| The rest (building the text, `Map` puts, the file capability walk): not measured, the remainder | about 180 µs | about 20% |

| Part of one replayed record (about 0.31 ms) | Estimate | Share |
| --- | --- | --- |
| One HKDF derivation | about 215 µs | about 69% |
| ChaCha20-Poly1305 open | about 75 µs | about 24% |
| SHA-256 of the line (chain check) | about 22 µs | about 7% |
| JSON, hex | about 10 µs | about 3% |

The replay parts add to about 0.32 ms, which matches the measured 0.31 ms, so I trust the replay split more than the `put` split (whose last row is a remainder).

Inference: the answer to "does encryption slow the store down" is yes, a lot, but not for the reason people expect:

- The cipher itself (ChaCha20-Poly1305) is about 8% of a write and a quarter of a replay. The part that is slow is the per-record key derivation: HKDF is about half of a write and over two thirds of a replay. Oska's `hmac.sha256` costs about 7 times a plain SHA-256 of the same size (153 against 22 µs), which is why HKDF, built on HMAC, is expensive. I did not look into why; one candidate is the secret-value handling of `Secret<Bytes>`, which I did not confirm.
- Removing encryption and keeping the hash chain would take a `put` from about 0.9 ms to about 0.4 ms (about 2.4 times faster) and a replay from about 0.31 ms to about 0.03 ms (about 10 times faster). Both are estimates.
- Most of that gain is available without giving up encryption, because the constant part of the key derivation is repeated on every record: the extract step takes `("oska.store.v1", key)`, which do not change within a store, yet it runs for every record (`derive` calls `hkdf.extract` each time). Computing the extract once per open and calling only `hkdf.expand` per record would save about 98 µs per derive: about 196 µs per `put` (about 22%) and about 98 µs per replayed record (about 31%). It does not change a single key or the file format, since HKDF's extract result is the same each time. This is the cheapest speed-up in this note and costs nothing in security. (Rank 2.)
- Going further changes the key schedule: derive one record key per epoch (for example per 65,536 records or per segment) and keep the content-derived nonce, as the store does now, so a sequence number is still unique per key. This would cut the derivation cost to nearly nothing, but it changes ADR 0040's per-record key rule, and the argument for the nonce (a repeated nonce under one key reveals the XOR of two plaintexts, [RFC 8439, section 4](https://www.rfc-editor.org/rfc/rfc8439)) would have to be redone for a key that covers many records: the nonce is then a 96-bit hash output, with a collision chance of about n squared over 2 to the 97th for n records. I would not do this without a review by someone who is not the author, and not before the cheap fix in the previous bullet.
- I did not source any speed figures for ChaCha20-Poly1305 or AES-GCM from RFC 8439 or elsewhere: the RFC states requirements, and I found no throughput numbers in the parts I read. The numbers here are my own measurements of Oska's code, not of the algorithms in general, and they say nothing about a hardware AES-GCM implementation, which Oska does not use (`crates/oska-check/src/std/aes128gcm.osk` is Oska code).
- What is not the cost: the disk. The sync is about a fifth of a write on this machine, and it is the one cost that a batch (rank 6) divides by the batch size.

### G2. A plaintext, tamper-evident store

#### What "integrity only" can and cannot promise

- Fact: `dm-integrity` shows the same design space for block devices. It can run without encryption; a CRC tag detects only accidental corruption, an HMAC tag with a key gives cryptographic authentication without encryption; and the page does not address replay or rollback of old but valid data ([Linux kernel, dm-integrity](https://docs.kernel.org/admin-guide/device-mapper/dm-integrity.html)). It also mixes the sector number into the MAC, so a sector cannot be copied to another place.
- Inference: the same three levels map onto the store:

| Level | Mechanism | Detects | Does not detect |
| --- | --- | --- | --- |
| `Plain` | The hash chain (SHA-256 per line) and ADR 0053's signed checkpoint, nothing secret in the directory | Accidental damage; a log cut or rolled back below the last checkpoint; edits before the last checkpoint (they change the chain and so the signed head) | An attacker who can write the directory rewriting the records after the last checkpoint and recomputing the chain; the window is the records since the last checkpoint |
| `Authenticated` | The same, plus a keyed tag over the chain head, written every N records and at close, from a store key (HMAC-SHA-256, or an Ed25519 signature) | The same, and the window shrinks to the records since the last tag, for an attacker who lacks the key | An attacker who holds the key; rollback of the whole directory, unless ADR 0053's checkpoint is there as well |
| `Sealed` (today) | AEAD per record, header authenticated | All of the above per record, and confidentiality | Rollback and tail cut (ADR 0053 closes them) |

- Inference: **A per-record MAC is the wrong design here.** The store already has a chain: each line holds the hash of the line before it, so a keyed tag over the head authenticates every earlier record. A MAC per record would cost about 150 µs per record on today's `hmac.sha256` (the table above), about 6 times the 22 µs the chain hash costs, to shrink a window that a tag every N records also shrinks. Choose N as the number of acknowledged writes the program accepts to re-do: 1 (every write, costly), the batch size (free: the tag goes in the batch record), or a time interval. This matches ADR 0053's checkpoint: a checkpoint is already the pair (sequence, head) with a signature, so `Authenticated` is the same record signed or tagged more often, and `Plain` is the checkpoint alone.
- Inference: **Signature or MAC.** A MAC needs the store key to verify, so a verifier must hold a secret. An Ed25519 signature lets anyone with the public key verify (ADR 0053's stated reason), but `std.ed25519` cannot sign today (section G0), so the first version of `Authenticated` should use HMAC-SHA-256 (`crates/oska-check/src/std/hmac.osk`), and let a signed head wait for the signer.
- Inference: **The header.** In `Plain`, the header (sequence, previous hash, classification, trust) is in the clear and, unlike today, not authenticated by an AEAD. It is authenticated by the chain only in the sense that changing it changes the line hash, so the next line's `prev` breaks, up to the last signed head. Editing the last line, after the last checkpoint, is the unprotected window above.

#### What labels mean on an unencrypted store

- Fact (repo): ADR 0040 makes the label authenticated data so that editing a label makes the record fail to open, and says a read gives the higher of the record's label and the capability's label (`docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md`). ADR 0029 says that only `Declassify` lowers a classification and that a sink has a ceiling (`docs/adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md`).
- Inference: In a plaintext store, a label stops being a confidentiality control: anyone with the directory capability can read every value, whatever the label says. The label still works as a flow control inside the program (a read gives a `Confidential` value that the checker keeps away from a `Public` sink), but it no longer protects the data at rest, so a `Confidential` or `Restricted` record in a plaintext file is a false claim of protection. The safe rules, in order of strength:
  1. **`Plain` and `Authenticated` stores accept only `Public` records.** A `put` whose label is above `Public` returns a typed error (`StoreError.Policy`, part of rank 1) and writes nothing. Reading the store back, a record whose header names a higher class is `Corrupt`, not accepted, so an editor cannot raise a label on a plaintext file and make the store behave as if a secret were there. (Raising a label is harmless to confidentiality; accepting it would be a lie about the data.)
  2. **No silent default.** The mode is chosen when the store is created, is written in the store header (the format version ADR 0053 adds), and cannot be changed by opening it with other arguments. Changing it is a rewrite through the snapshot path, an explicit call.
  3. **A visible capability.** The program must hold and pass a marker (for example `PlaintextStore`, or `Declassify` for an `Internal`-label exception) in `main`'s signature, so that the authority report lists the store as plaintext, in the style ADR 0029 chose for `Declassify` ("the authority to release data visible in `main`'s signature"). Without the marker, `store.create` takes only the sealed mode. I did not check whether the capability machinery (ADR 0008) lets a library mint such a marker; this is a design for the spec to settle.
  4. **Shown everywhere.** `store.describe` and the authority report list `mode: sealed | authenticated | plain`, rollback protection, the checkpoint interval, and compression, so a reviewer sees it without reading code.
- Inference: **Trust is different from classification.** The trust flag does not depend on secrecy. In a plaintext store, the stored `trusted` bit can be edited, but the store already re-runs `from_value` on every read of a trusted record (`docs/guide/store.md`, "Labels and trust"), so an edit cannot make a value that did not pass the validator; flipping `trusted` to `untrusted` only makes reads stricter. So trust labels can stay as they are.
- Inference: **Middle paths that are faster and keep secrets safe.** (a) Mode by label: records labelled `Public` are written in the clear and records above it are sealed, in the same store, decided per record by the label, which is already in each header. It gives speed for the bulk of agent data and secrecy where the label says so. The risk is a mislabelled secret stored in the clear, so the rule is "unlabelled data defaults to sealed", and only an explicit `Public` label, from code that holds the marker, is written plain. (b) Field-level sealing: seal only the fields a codec marks secret and leave the rest plain so that they can be indexed and scanned without opening a seal. Both need the format header from ADR 0053 and a TLA+ change; neither is the first step.
- Inference: **The key's meaning changes.** The glossary's claim that holding the directory without the store key "gives no access to the contents" is false in `Plain`, and in `Authenticated` the key only authenticates. The glossary needs a "Store mode" term and a changed "Store key" entry in the same change that adds the mode, or the glossary becomes wrong the day the mode ships (rank 7 lists this).

#### Interaction with ADR 0053

- Inference: ADR 0053's checkpoint is what makes an unencrypted store tamper-evident against a party who only has the directory: the signing key and the checkpoint live in a separate capability, so the party cannot forge a head for a rewritten history. `Plain` with a checkpoint at every batch is therefore a real integrity mode, and `Plain` without one is only protection against accidents (the CRC level of the table above). ADR 0053's "required for new stores" rule should apply to `Plain` with no exception, since `Plain` has no other defence.
- Inference: A plaintext store also changes the cost of a checkpoint: signing is per checkpoint, not per record, so its cost (unmeasured; no signer exists) is divided by the checkpoint interval.

### G3. Compression

#### Where it goes

- Fact (repo): a record is about 390 bytes for about 50 bytes of value (section F1). The line is a SHA-256 in hex (64 characters), a JSON header with a 64-character previous hash, a 24-character nonce, and the sealed bytes in hex.
- Inference: Per-record compression is useless here. I compressed a 70-byte record body with zlib on this machine and got 68 bytes; the cost of headers and the lack of context beat the gain. Per-block (a batch record, rank 6) and per-snapshot compression work on a larger body with repeated field names and prefixes. As a synthetic illustration, 5,000 JSON record bodies with sequential keys (361,670 bytes) compressed to 39,156 bytes with zlib level 6 (about 9 times), but that data is unusually regular; real data will compress less and I did not measure any.
- Inference: Compression has to happen before sealing, because a ciphertext is random and does not compress. Two cheaper changes beat compression for the 390-byte line: (a) a binary line format instead of hex: the sealed bytes, the nonce and the hashes would take half the characters, and from the fields in `header_of` and `seal` I estimate the line at about 175 bytes against 390 (the hash 32, the previous hash 32, the sequence 8, two label bytes, the nonce 12, the sealed body about 91); (b) drop the 64-character previous hash from the header, since the chain is already in the line hash. These need no compression code and are part of the format change in rank 9. Gzip of hex ciphertext only recovers the 2 times that binary gives for free.
- Inference: **Snapshots** are where compression pays most: one big, cold, sealed text, written rarely and read once on open, which also lowers the disk space and the open-time read. **Batches** are second. **Segments** (rank 18) could be compressed per closed segment, as LevelDB compresses its tables, but I did not read LevelDB's compression section, so I make no claim from it.

#### Compress-then-encrypt side channels

- Fact: CRIME and BREACH recover secrets from the length of compressed data. BREACH works when a response is compressed, reflects attacker-chosen input, and reflects a secret; its listed mitigations, in order, are to disable compression, separate secrets from user input, randomize or mask secrets, hide the length with random padding, and rate-limit ([BREACH](https://breachattack.com/)). RFC 9325 says TLS-level compression SHOULD NOT be used with TLS 1.2, notes TLS 1.3 removed it, and says the application-layer issue can only be mitigated outside TLS ([RFC 9325](https://www.rfc-editor.org/rfc/rfc9325)). The Zstandard RFC repeats the rule: compressing secret data together with attacker-controlled data can leak the secret through the compressed size, as in CRIME ([RFC 8878, security considerations](https://www.rfc-editor.org/rfc/rfc8878)).
- Inference: The store has the preconditions in a form worth stating. The guide says the file shows how big each record is (`docs/guide/store.md`, "No hidden structure"), so the compressed size is visible to anyone who can read the directory. The attack needs a party who can write chosen text and read sizes: an agent that can `put` untrusted text (the common case in this note's use, per the prior note's agent-memory section) and an observer of the file. If a block or snapshot compresses an attacker's text together with another record's secret, the block's size changes with guesses at the secret.
- Inference: The store can enforce a rule that TLS could not: **a compression unit never mixes records of different trust or classification, or of different writers.** The header already carries the trust and classification (`Label`), and a per-agent subkey (rank 15) names the writer, so the store can refuse to put an untrusted record and a `Confidential` one in one unit. Records an attacker influences then compress only with records the attacker could already see or write. In `Plain` mode, which accepts only `Public` records, the side channel is moot for confidentiality (the file is readable), so compression there is free of this concern.
- Inference: **Decompression bombs.** RFC 8878 says a decoder "must always control memory requirements" and enforce limits, and tells decoders to guard against malformed frames and fuzz them ([RFC 8878](https://www.rfc-editor.org/rfc/rfc8878)). A compressed unit in the store must therefore carry its decompressed length in the authenticated header (so the length cannot be raised by an editor), and open must check it against a bound (the store limits of section F4, and `--max-memory`) before it allocates. A decoder written in Oska runs on bytes from a file the program may not have written, so it needs a file fuzzer like the one rank 5 adds for the log.

#### Which algorithm fits

- Fact: LZ4's block format is a token byte (literal count, match length), literals, then a 2-byte offset; the minimum match is 4 bytes, the window is 64 KB, there is no entropy coder, and its maximum ratio is about 250 ([LZ4 block format](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md)).
- Fact: DEFLATE combines LZ77 (32 KB window, matches of 3 to 258 bytes) with Huffman codes in stored, fixed and dynamic blocks, and a stored block expands data by at most 5 bytes per 32 KB ([RFC 1951](https://www.rfc-editor.org/rfc/rfc1951)).
- Fact: Zstandard's frame format has four block types, an optional dictionary, an optional XXH64 content checksum, a window from 1 KB to about 3.75 TB, and decoders are advised to support at least 8 MB ([RFC 8878](https://www.rfc-editor.org/rfc/rfc8878)).
- Inference: Fit to Oska, which must write it itself in Oska (section G0):

| Algorithm | Size to write and audit | Ratio | Fit |
| --- | --- | --- | --- |
| LZ4 block | Smallest: no entropy coding, a decoder is a short loop | Modest (no Huffman) | First choice. A store gains most from removing repeated field names and prefixes, which LZ77 matching does |
| DEFLATE | Medium: LZ77 plus Huffman (fixed and dynamic), a decoder of a few hundred lines | Better than LZ4 | The choice if interop matters (gzip and zip files, for the export in section 2.4) |
| Zstandard | Large: several entropy coders and a long frame format, with a dictionary mechanism that has its own risk | Best | Not worth hand-writing in Oska for a store; revisit only if Oska gets a vetted implementation |

- Inference: I have no compression speed or ratio figures from a primary source and did not measure Oska code, so I cannot give a ratio against speed for these in Oska. The only measured number is the zlib illustration above, from this machine's system library, used for scale. A compressor written in Oska would run at the interpreter or native speeds of ordinary Oska loops (section F0: tens of times apart), so the first benchmark for any compressor should be in the store benchmark of rank 3.

#### The safe default

- Inference: Compression is off by default. It is chosen per store at creation, named in the header (so `describe` shows it), applied only to snapshots and batches, with units that never mix labels or writers, with an authenticated decompressed-length bound, and never per record. A store whose records carry attacker-influenced text next to secrets keeps it off, or uses per-field opt-in (a codec marks one large, non-secret field, such as a document body, as compressible, and nothing else in the unit). This is rank 12.

### G4. Other changes for AI-first and secure-by-default use

These are not in the first note or in sections 1 to 5 and F0 to F5 above. Where an item touches one of those, I say which.

1. **Write receipts.** `put`, `delete` and `batch` return a `Receipt(seq, head)` (the sequence number and the hash of the line just written). An agent can put the receipt in its own log or in an MCP result, so every claim "I stored X" can be checked against the chain, and with ADR 0053 against a checkpoint. It costs nothing (both values are already computed in `commit`) and gives auditability without a new log. Sections 3 and 4 above call for an audit log and an audit head; this is the concrete, small form.
2. **`explain` for queries.** `store.explain(query)` returns a typed value, not text: the access path (`Scan`, or `Search` with an index), the number of live records it would examine, the rows it may return, and the budget it needs, without running the query. SQLite's `EXPLAIN QUERY PLAN` shows the same idea: it reports SCAN or SEARCH, the index used, and whether a sort is needed, and says its format may change between releases and must not be parsed ([SQLite, EXPLAIN QUERY PLAN](https://www.sqlite.org/eqp.html)). Inference: in Oska the result should be a stable typed value (an enum), so an agent can read it without parsing prose; that fixes the thing SQLite's page warns about. It also gives the "dry run for a query" the question asked for (`plan` in rank 6 is the dry run for writes); an agent can ask `explain` and see that a query needs a budget of 100,000 before it spends the call.
3. **A `StoreTools` toolset with a narrowed store.** The first note proposed the MCP facade in one line; the concrete parts are: the tools offered follow the capability (a `Reader` offers `get`, `scan`, `describe`, `explain`; a writer adds `put`; `delete` and any batch go through the approval mechanism, `crates/oska-run/src/approval.rs`), every result carries a receipt or the head, every list result is bounded and has a cursor, and results leave through a sink with a ceiling (ADR 0029), so a store tool that returns a `Confidential` row is a check error unless the toolset was approved for that level. `crates/oska-check/src/std/mcp.osk` already has the `Toolset` trait. Needs a short ADR because it fixes the names and the result shapes agents will depend on (rank 10).
4. **A write-only inbox.** A narrowing that can `put` and `delete` its own keys but cannot `get` or `scan`, for an agent that records observations but must not read the store back (it cannot be talked into leaking what it cannot read). It is the dual of `Reader`. Records it writes are always `untrusted`, and a separate capability, held by a reviewer or a validator, promotes them by writing a new record through `Codec.validated`. This uses only the type-level narrowing the store already has for `Reader`.
5. **Per-agent subkeys.** Derive one subkey per agent from the store key with HKDF and an agent id as `info`, seal that agent's records under it, and hand the agent only the subkey. A compromised agent then cannot open another agent's records even with the directory, and "forget this agent" is dropping its subkey (crypto-shredding, the prior note's agent-memory item). `derive` already takes a `purpose` string, so this is a small change to the key schedule. The glossary already allows "a subkey can cover one table or one classification" (`GLOSSARY.md`, "Store key"); per agent is a third use. It costs one HKDF per open per agent, which the PRK cache of G1 makes cheaper. (Rank 15; it does not need ADR 0029's higher levels.)
6. **Redacting projections for LLM reads.** A read for a model should not load fields it is not meant to see. A `Projection<T, V>` (a second codec that decodes only some fields of the record into a smaller type `V`) gives `scan` and `get` a typed, smaller result, so a model sees `Item(name, qty)` and never the `internal_notes` field. Redaction by projection is safer than redaction by masking after the fact, because the field is never in the value the program holds. With per-field classification (ADR 0029 levels) the projection can be checked: a view whose ceiling is lower than a field's classification cannot name the field (an error from the checker). This is a typed form of the "row-level redaction" idea; it avoids a policy language, as the prior note prefers.
7. **Deterministic, canonical export.** Section 2.4 above proposes a JSON-lines export. Make it byte-stable: records in first-written order, object members in a canonical order, numbers in one form, and the export's own digest stamped with the sequence and head so two exports of the same state are equal bytes and an export can be checked against the chain. RFC 8785 (JCS) shows what has to be fixed: members sorted by UTF-16 code units, ECMAScript number formatting, no whitespace, minimal string escapes ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785)). Inference: JCS restricts numbers to IEEE doubles (an `Int` above 2 to the 53rd must be a string), which the store's `Int` fields can exceed, so the export needs a rule for that. Deterministic exports pair with `oskac test` snapshots and with the replay idea in the prior note.
8. **Quotas per capability.** Section F4 above gives store-wide limits. A narrowed store should also carry its own: a count and byte quota per agent or per prefix, so one runaway agent cannot fill a shared store. They show up in the authority report as part of the attenuation.
9. **Errors that name the next action.** Section 3 above proposes codes and fields. Add, per code, a one-line `remedy` text and a machine field `retry: Never | AfterReopen | AfterBackoff`, which maps the rule in the guide ("after an `Err`, drop the store and open it again") into data, so an agent does not parse the guide to know whether to retry.

I did not find any item in the earlier sections that needs to be withdrawn because of this follow-up. One earlier statement is refined: section 4 says encryption at rest is on and metadata is not hidden; in the new mode it would be off by choice, shown in `describe`, for `Public` data only.

### G5. Open questions from the second follow-up

1. Why is `hmac.sha256` about 7 times a plain SHA-256 in Oska? If the cause is avoidable (for example a copy per block), HKDF, HMAC tags and the `Authenticated` mode all get cheaper without a design change. I did not investigate.
2. Who signs ADR 0053's checkpoint: the checkpoint capability on the host side, or a new `ed25519.sign` in Oska (with constant-time and key-handling rules under ADR 0012)?
3. Can a library mint a marker capability such as `PlaintextStore` that shows in `main`'s signature (ADR 0008, ADR 0016's unused-authority rule), or must the checker know it?
4. Is `Internal` ever allowed in a plaintext store, with a `Declassify`-style marker, or is `Public` the only level? I recommend `Public` only.
5. Per-epoch record keys (section G1): is the saving worth re-doing the nonce argument?
6. Should a snapshot be compressed in the same unit as the batch records that follow it, or never? This depends on the snapshot-as-many-lines change in rank 8.
7. Not verified: zlib's ratio on real store data (I measured one synthetic set); any speed figure for AES-GCM or ChaCha20-Poly1305 from a primary source; LevelDB's and RocksDB's compression sections (not read); the exact internals of `hmac.sha256` and `Secret<Bytes>` that explain the 7 times; `std.ed25519` signing cost (no signer exists). I did not run a release-profile build or repeat any measurement; every timing here is one run on a debug-profile compiler's output.

### G6. Sources for the second follow-up

External (accessed 2026-11-30):

- Linux kernel documentation, dm-integrity: https://docs.kernel.org/admin-guide/device-mapper/dm-integrity.html
- BREACH attack site: https://breachattack.com/
- RFC 9325, Recommendations for Secure Use of TLS and DTLS: https://www.rfc-editor.org/rfc/rfc9325
- RFC 8878, Zstandard Compression and the application/zstd Media Type: https://www.rfc-editor.org/rfc/rfc8878
- RFC 1951, DEFLATE Compressed Data Format Specification: https://www.rfc-editor.org/rfc/rfc1951
- LZ4 block format: https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md
- RFC 8785, JSON Canonicalization Scheme: https://www.rfc-editor.org/rfc/rfc8785
- SQLite, EXPLAIN QUERY PLAN: https://www.sqlite.org/eqp.html
- RFC 8439 (read in the first pass; section 4 on nonce reuse): https://www.rfc-editor.org/rfc/rfc8439

Repo (checked 2026-11-30): `crates/oska-check/src/std/store.osk`; `crates/oska-check/src/std/hkdf.osk`; `crates/oska-check/src/std/hmac.osk`; `crates/oska-check/src/std/ed25519.osk`; `crates/oska-check/src/std/mcp.osk`; `crates/oska-check/src/std/aes128gcm.osk`; `crates/oska-run/src/approval.rs`; `docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md`; `docs/adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md` (on branch `spec/store-improvements`); `docs/adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md`; `docs/guide/store.md`; `GLOSSARY.md`; `docs/research/2026-11-ai-first-data-stores.md`. The measurements used `target/debug/oskac` and throwaway programs that are not in the repo; the zlib figure came from the system's Python on this machine.

Prompt-injection attempts: none seen in the pages read.

---

## Third follow-up, 2026-11-30: versioning of records

Date of access: 2026-11-30. The question: can the store support versioning of records? I cover both readings: (a) record history, the prior versions of one record, and (b) schema versioning of the record type. "Inference:" marks my own conclusions. The earlier sections already rank a format marker and `open_migrating` (reading b), `plan` and write ids, `history` as an audit call (section 3), receipts (section G4) and a signed checkpoint; this section builds on them and does not repeat them.

### V0. Which reading is meant

- Inference: Most likely (a), record history and revisions. The question says "versioning of records", and a record is the unit of the store; the log already keeps old records, so the natural question is what the store does with them. Reading (b) is the usual meaning of "versioning" for a type, and it matters as soon as the first schema edit happens (rank 11 above), but it is about the type, not about each record. I cover (b) second and recommend building (a)'s small half first: revision numbers with a conditional write. They need no format change, solve a real agent problem (lost updates), and are the base that `history` and migrations need.

### V1. What the store does today

- Fact (repo): every `put` and `delete` appends a record with a global sequence number, the previous hash, the label and the operation (`op`) with the key and value (`crates/oska-check/src/std/store.osk`, `body_of`, `put`, `delete`). Replay applies them in order to two maps, `index` and `labels`, so the maps hold only the latest value and label per key (`State` in the same file).
- Fact (repo): old versions are therefore in the log until a snapshot, and no API reads them. A snapshot writes only the live records with their labels and replaces the log with its last record, so "the old records are gone from the file" (`docs/guide/store.md`, "Snapshots"; `snapshot_text` in `store.osk`).
- Fact (repo): `delete` writes a `delete` record, even for a key with no record (`docs/guide/store.md`, "What a write promises"). That record is the only tombstone; replay removes the key from both maps (`store.osk`, `replay`).
- Fact (repo): a record has no revision number of its own: `get` returns the value, and `label(key)` the label (`docs/guide/store.md`). The global sequence number is in the log and in `State.seq`, but the per-key sequence is not kept.
- Fact (repo): a `Codec` has `to_value` and `from_value` only; it carries no version, and a `from_value` that gives `None` makes the open `Corrupt` (`store.osk`, comments; `docs/guide/store.md`, "Open a store"). `std.json` has a `Schema` and `json.decode(text, schema, read)` (`crates/oska-check/src/std/json.osk`), but the store does not use it. I did not find the text of spec #961 in the repo, so I treat it as the Codec and `json.Schema` follow-up named in the question.
- Fact (repo): ADR 0053 adds a format version to the store header and a signed checkpoint, a pair of a sequence number and the head hash (`docs/adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md`). A format version names the layout of the store, not the type of the records.

### V2. Reading (a): record history

#### What other systems do

- Fact: Datomic's `as-of` view is the database as of a transaction or instant, `since` shows only what was added after a point, and `history` gives "the present and the unfiltered past, including retractions", with each datom flagged as added or retracted ([Datomic, filters](https://docs.datomic.com/reference/filters.html)).
- Fact: SQL Server system-versioned temporal tables keep a current table and a history table; every update or delete copies the old row to history with period columns `ValidFrom` and `ValidTo`; `FOR SYSTEM_TIME AS OF` returns the rows current at a time; any modification adds a history row, even if no column changed ([Microsoft Learn, temporal tables](https://learn.microsoft.com/en-us/sql/relational-databases/tables/temporal-tables)). The page defers retention and deletion limits to other articles, which I did not read.
- Fact: CouchDB gives each document a `_rev` token; an update must carry the current revision or it gets 409 Conflict; old revisions can be fetched with `rev=` while they are `available`; a delete adds `_deleted: true` as a tombstone so it can replicate ([CouchDB, documents](https://docs.couchdb.org/en/stable/api/document/common.html)). The page does not say how long old revisions are kept or how compaction affects them.
- Fact: Event sourcing stores every change as an event and rebuilds state by replay; replaying to a point gives the state then; snapshots speed it up; retroactive changes mean reversing and replaying; and changing rules over time makes upgrades messy ([Fowler, Event Sourcing](https://martinfowler.com/eaaDev/EventSourcing.html)).
- Fact: Git is a content-addressable store: an object's key is the SHA-1 of its contents plus a header, a commit names its parent, and changing any byte makes a new object; old objects remain until garbage collection removes the unreachable ones ([Git book, Git objects](https://git-scm.com/book/en/v2/Git-Internals-Git-Objects)).
- Not read: the XTDB bitemporality page (two URLs failed to load), so I make no claim about XTDB's valid time versus system time; LMDB's MVCC documentation (the site refused automated access).
- Inference: The Oska log is closest to event sourcing and to Datomic's model (an append-only log from which a view at a point is a pure function of a prefix), and unlike the temporal-table and CouchDB designs it has no separate history store: the history is the log. That is a strength (one structure, one chain, one checkpoint) and the source of the retention problem below, because the only way to drop history is to rewrite the log.

#### A per-key revision and an optimistic concurrency check

- Inference: A **revision** of a record is the sequence number of the write that made it. It is already unique, ordered, stable across snapshots (a snapshot keeps the sequence numbers of its records in the chain: it stores `seq` and `prev`, `store.osk`, `snapshot_text`), and bound to the chain, so it is a stronger token than CouchDB's `_rev`. Replay can record it for free: the map value becomes `(T, seq)`. API:
  - `get_rev(key) -> Option<(T, Rev)>`, and `Row` gains `rev`.
  - `put_if(key, value, expected: Rev) -> Result<Rev, StoreError>`, `delete_if(key, expected)`, and `put_new(key, value)` (expected: absent). A mismatch is `StoreError.Conflict(expected, actual)` with both revisions as fields (the machine-readable errors of section 3). Nothing is written on a conflict.
- Fact (HTTP, from the CouchDB page): the same rule exists there as a 409 when the supplied revision is not the latest ([CouchDB, documents](https://docs.couchdb.org/en/stable/api/document/common.html)). I did not read the `If-Match` text in RFC 9110 (the fetch cut off before the definition), so I do not cite it for the 412 behaviour.
- Inference: Why it matters here and not only in a multi-writer database: the store has one writer at a time, but an agent's loop is read, think, write, and it does not hold the lock while it thinks (a long model call). Another run, or the same agent in another session, can write in between. Without a revision check the second write silently replaces the first (a lost update). With `put_if`, the agent's tool call fails with a typed error and the agent re-reads. The lock makes the check atomic by construction: `put_if` runs inside the writer, so there is no race to model beyond the sequence number compare.
- Inference: Size: small, and needs no change to the file. It does change what the in-memory `State` holds (one integer per key). It needs a TLA+ invariant only for the check itself (a conflict writes nothing), which the existing model's "acknowledged" actions cover by not acknowledging.

#### History, time travel and diffs

- Inference: **`history(key, limit)`** returns the retained versions of one key, newest first, each as a `Version(rev, op, value, label, actor)` where `op` is `Put` or `Delete`; a delete is a version (a tombstone), so the history shows when a record was removed and what it held before. It is bounded with a limit and a cursor (the same rule as scans). Today it can be answered only by replaying the whole log (0.3 ms per record, section F1); a per-key list of `(seq, line offset)` built during replay would make it a seek per version, but that needs positional reads (rank 21) and costs 16 to 32 bytes of memory per retained version.
- Inference: **`get_at(key, seq)`** and **`as_of(seq) -> Reader`** are Datomic's `as-of` ([Datomic, filters](https://docs.datomic.com/reference/filters.html)): replay the log up to `seq` into a throwaway state. This is correct only while the log still holds the prefix; after a snapshot the states before the snapshot's sequence are gone, and the call returns a typed `Pruned(first_available)` error rather than a wrong answer. It is a read-only view (a `Reader`), so it cannot write; and it must give the same labels as a current read.
- Inference: **`diff(key, a, b)`** compares two versions as `json.Value`s (the codec's encoding), giving the changed fields and their old and new values. The store has the JSON of both versions already, so no schema is needed for a first version; with `json.Schema` (section V3) the diff can name fields by type. A diff of a field above the reader's ceiling is not shown (see labels below).
- Inference: **`restore(key, rev)`** is an undo that writes a new record containing the old value; it never rewrites history. It is `put_if(key, old_value, current_rev)` with a reason, so an undo is itself in the audit trail and can itself be undone. This is the git `revert` model (a new commit) and not a reset, which Git can do because it keeps old objects until garbage collection ([Git book, Git objects](https://git-scm.com/book/en/v2/Git-Internals-Git-Objects)).
- Inference: **Bitemporal reads** (a separate valid time, as in the temporal-table and XTDB designs) are not worth adding. The store has one time axis (the sequence number, with a clock capability available for wall time). A record that needs its own valid time can store it as a field and query it with the existing typed query. I would say so in the guide and not build a second axis.

#### Soft delete and tombstones

- Fact (repo): a delete is already a tombstone record in the log (V1).
- Inference: Three distinct things should not be confused. (1) The log's `delete` record, which hides the key from reads and shows in `history`. (2) A **soft delete** in the schema (a `deleted: Bool` or `status` field), which keeps the record visible to code that asks for it; that needs nothing from the store. (3) An **erasure** (V4), which removes the data. The guide should name all three, since an agent will otherwise use `delete` and assume (3). One change is useful for (1): `delete` of a missing key should not write a record (section F2 raised this), and with `delete_if` the case "I expected a record" is a `Conflict`, not a silent write.

#### Effects on the chain, snapshots, the checkpoint, labels and size

- **Hash chain.** None for revisions and `history`: they read the chain. A **redaction** (V4) changes the line format; see there.
- **Snapshots and compaction.** A snapshot is the compaction, and it is where history is lost: it keeps only the live record per key (`snapshot_text`). Retaining history across snapshots needs a **retention policy** applied at snapshot time: keep the last k versions per key, or the versions of the last M sequence numbers, or none. With `keep_last(k)` the snapshot writes up to k versions per key (older versions as sealed lines inside the snapshot, each with its sequence number, label and operation) and replay of the snapshot rebuilds the per-key history list. Cost: the snapshot grows by about k times, and open reads more.
- **Signed checkpoint (ADR 0053).** Open checks that the checkpoint's sequence is at most the store's and "the hash at that sequence must match the chain". After a snapshot the log holds only its last record, so an old checkpoint's hash may no longer be in the file; the check would fail or be impossible. Inference: every snapshot must write a **new checkpoint at the snapshot's sequence** before the log's front is dropped, and open must accept a checkpoint at or below the snapshot's sequence when the snapshot's own `prev` and head link it. This is an interaction ADR 0053 does not state, and `formal/tla/StoreLog.tla` must cover it, since `TruncateOnlyAfterDurableSnapshot` today does not mention checkpoints. Without it, retention (which compacts more often) would make rollback protection depend on how recently a snapshot was taken.
- **Labels and classification.** Each version has its own label, written when it was written, in the header (`docs/guide/store.md`, "Labels and trust"). A history read gives, for each version, the higher of the version's label and the capability's label, as every read does (ADR 0040). One more rule is needed: a record can be **reclassified** over time (a later version is `Confidential` where an earlier one was `Public`; ADR 0029 allows only `Declassify` to lower a label, but nothing today stops a later write from raising it). The old version holds the same facts, so its effective label should be the **join of its own label and every later label of that key**. Otherwise `history` returns an old `Public` copy of data that is now `Restricted`. `history` and `get_at` must apply this join, and `diff` must not show fields above the reader's ceiling.
- **A separate capability for history.** A reader that may read current records may not be allowed to read the deleted and overwritten ones, which can hold exactly the data someone removed. Inference: narrow it like `read_only`: a `Reader` has no `history`, `get_at` or `as_of`; a `HistoryReader` is made from a writer or a reader with a separate call that shows up in the authority report. An agent gets the current view by default.
- **Size.** Every version is a whole record: about 390 bytes for about 50 bytes of value (section F1), so k versions of a record cost about k times that in the log, and the log's growth is unbounded without a snapshot. Storing a diff instead of the whole value would save space but makes reading a version a replay of a chain of diffs, and it breaks the independence of each sealed record; I would not do it. Compression of batches and snapshots (section G3) is the right way to reduce the cost of repeated field names and similar values, and a binary format (rank 11) halves the line.

### V3. Reading (b): schema versioning

The earlier sections rank a format marker and schema version in the header, and `open_migrating` (section 2.3, rank 11). This is what that needs to cover.

- Fact: Avro's schema resolution is the best-specified rule set I read: data carries the writer's schema, the reader supplies its own, fields are matched by name; a field the reader has and the writer lacks takes its default, and with no default it is an error; a field the writer has and the reader lacks is ignored; and a fixed list of type promotions (int to long, float or double; long to float or double; float to double; string and bytes to each other) is allowed ([Avro specification, schema resolution](https://avro.apache.org/docs/1.11.1/specification/)). I did not read Protobuf's or JSON Schema's rules.
- Fact: event sourcing warns that rule changes over time make replay messy ([Fowler, Event Sourcing](https://martinfowler.com/eaaDev/EventSourcing.html)); the usual answer is to upgrade old events when they are read, which is called upcasting. I took the word from the practice; the Fowler page does not use it, so I do not cite it for the term.
- Inference: **Format version and schema version are different things.** The format version of ADR 0053 says how a store is laid out; the schema version says what type a record's value has. A store can be on format 2 with records of schema 1, 2 and 3 at once, because old records are not rewritten. The header today has no schema field, and both must be in the authenticated header (sealed stores) or covered by the chain (plain stores), so that an editor cannot make an old record look new.
- Inference: **A per-record schema tag** (`"schema": 3`, or better the 8-byte prefix of a hash of the `json.Schema` the codec declares) in the record header. Open reads each record with the codec whose tag matches. Today a record that `from_value` rejects makes the whole open `Corrupt`; with tags, an unknown *newer* tag is a typed `NewerSchema(found, supported)` error (a program that is too old refuses, with a message that says why, instead of reporting corruption), and an unknown *older* tag is upcast.
- Inference: **Upcasting on read.** A `Codec` is built from a chain: `Codec.versioned(current, [upgrade_1_to_2, upgrade_2_to_3])`, where each upgrade is a function from the old value (`json.Value`) to the next. A read of a record with tag 1 applies both upgrades and gives the current type. The log is not rewritten: the old line stays as written, so the chain and the signed checkpoint stay valid. The next `put` of that key writes tag 3. A snapshot writes every live record at the current tag, so the snapshot is also the eager migration.
- Inference: **`open_migrating`** (rank 11) then means: open, read with upcasting, and write a snapshot at the new tag through the existing order (temporary file, sync, rename, directory sync, then drop the front). Add one record to the log first: a `migrate` record naming the old and new schema fingerprints and the actor, so the chain shows that a migration happened and when; the history before it is kept or dropped by the retention policy. The point is that a migration is a chain event, not an edit of the past. This makes migrations auditable, which the prior note wanted ("migrations are values").
- Inference: **Compatibility rules, checked.** Adopt Avro's list, as typed rules: an added field needs a default (or the upgrade function supplies one); a removed field is dropped by the upgrade; the allowed type changes are the promotions only (`Int` to `Float` is not exact for large integers, so do not allow it); a field's classification may not drop in a new schema without `Declassify` (the prior note's migration idea, ADR 0029). `oskac check` could compare two schema versions the way the authority diff compares authority (`crates/oska-check/src/authority_diff.rs`, named in the prior note) and fail the build on a breaking change, which is the checker's strength here.
- Inference: **The schema in `describe`.** `store.describe` (section 3) lists the current schema fingerprint, the set of tags found in the store, and how many records carry each, so an agent can see "12 records are still at schema 1" and decide to migrate. Using `json.Schema` for the fingerprint also gives the agent a machine-readable record schema for free, the same one the MCP tool input uses (prior note).
- Inference: **Size and risk.** One integer or an 8-byte fingerprint per record header is a few bytes on a 390-byte line. The risk is the number of formats a reader must keep working; cap it by refusing to open a store with more than N old tags until it is migrated.

### V4. What an AI agent gains, and the secure-by-default side

#### What an agent gains

- Inference: **Audit trail.** History plus `actor`, a reason and receipts (section G4) is "what did this agent change": `changes_since(seq, actor)` lists, with a cursor, every key an actor wrote after a sequence number, with the operation and the revision. It is a typed read over the log, bounded, and it is checked against the chain.
- Inference: **Undo and review.** `restore` makes an undo a normal, audited write. A human review of an agent's work becomes a list of diffs (`diff` per changed key) that the approval mechanism (`crates/oska-run/src/approval.rs`) can accept or reject as a batch, with `plan` (rank 7) showing the writes before they happen.
- Inference: **Lost-update safety and idempotent retries.** `put_if` plus a write id (section 3) makes an agent's retry safe: the revision says whether the write already happened.
- Inference: **Replay and forks.** The prior note's time travel and fork ideas become concrete: `as_of(seq)` is a read-only view, and a fork is a copy of a prefix to a new directory for an agent to try changes in. They need the same retained history, so the retention policy decides what an agent can rewind to.

#### History keeps what a delete was meant to remove

- Fact: The GDPR's Article 17 requires a controller to erase personal data without undue delay in listed cases (no longer needed, consent withdrawn, unlawful processing, and others), with exceptions that include legal obligations, public-interest archiving and the establishment or defence of legal claims ([GDPR Art. 17](https://gdpr-info.eu/art-17-gdpr/)). The exceptions mean that a store may need to keep some history on purpose; the rule is a policy, not a single behaviour.
- Fact (repo): `delete` writes a record and leaves the old record in the log; only a snapshot drops it (`docs/guide/store.md`). The guide says a snapshot's old records "are gone from the file"; it does not say that the bytes of the old file are gone from the disk.
- Inference: Three places keep a "deleted" value today: the log until the next snapshot; the file system after the snapshot, because the snapshot replaces `log` with a new file through a rename and the old file's blocks are freed, not overwritten (a general file system fact that I did not source here; on copy-on-write and flash storage the old blocks can persist longer); and any backup or copy of the directory. A store that wants to honour an erasure request needs a mechanism that does not depend on overwriting.
- Inference: **Crypto-shredding** is that mechanism: make the data unreadable by destroying the key. Today it is impossible for a single record or subject: each record's key is derived from the one store key and the sequence number (`derive` in `store.osk`), so any record can be re-derived by anyone who holds the store key, and the store key cannot be destroyed without losing everything. To make a record or subject erasable, its key must have a component that can be destroyed on its own: a random **subject key** per subject (a person, an agent, a document), stored wrapped under the store key in a small keyring, with the record key derived from the subject key and the sequence number. Erasing a subject deletes its entry from the keyring; its records stay in the log and the history as ciphertext that nobody can open, and the chain is intact (no line changes). This extends the per-agent subkeys of section G4 (item 5), which derive subkeys from the store key and so cannot be shredded alone; the erasable variant stores random subject keys instead.
- Inference: The limit of crypto-shredding is honest to state: it is as strong as the destruction of the key. An old copy of the keyring (a backup, a freed block) plus the store key still opens the records, so the keyring should be protected by a key held outside the directory, such as the checkpoint capability's (ADR 0053), and the guide should say which copies exist. I looked for NIST's treatment of cryptographic erase (SP 800-88 Rev. 1) and the page I read said nothing about it, so I cite no standard for the method; the claim is a design argument. In `Plain` mode (section G2) there is nothing to shred, which is a further reason that a plaintext store takes only `Public` records.
- Inference: **Redaction that keeps the chain.** Crypto-shredding leaves unreadable ciphertext; an operator may also want the bytes gone, for size or for a legal reason. Today each line is `hash body`, where the hash covers the body, so removing a body breaks the hash and the next line's link. A line format that separates the two (`id`, a header, a hash of the sealed body, and the sealed body) would let a redaction drop the sealed body and keep the header and the body hash: the chain still verifies, the checkpoint still matches, and reading that record gives a typed `Erased(seq)`. This is the idea of a pruned leaf in a hash tree, as in the Merkle tree of the prior note. It is a format change and belongs with rank 11's binary format and the format version, and it needs the TLA+ model: the invariant "the chain verifies" must hold with erased bodies, and "no record is silently dropped" must still be true (an erased record is reported, not skipped).
- Inference: **Retention limits.** A retention policy is a set of rules applied at snapshot time, set at creation and shown in `describe`: `keep_last(k)` per key, a maximum span of sequence numbers or a maximum age (using a clock capability), and a rule per classification (for example none for `Restricted`, which also makes erasure a snapshot away). The secure default is the smallest: keep the current version only, as today after a snapshot, and require an explicit policy to keep more. A **legal hold** (a key or subject exempt from retention and erasure, matching the legal-claims exception of Article 17) should be an explicit, audited call that needs a capability, because it is the opposite of erasure.
- Inference: **History reads apply labels** (V2): the join over later labels, a separate `HistoryReader` capability, and no history through a `Reader`; and an erased or shredded version reads as `Erased` or `Unreadable`, never as an empty value, so an agent can tell the difference between "nothing was there" and "something was removed".

### V5. Open questions from this follow-up

1. Is the revision the global sequence number or a per-key counter? I recommend the global sequence number: no extra state, and it names a line in the chain. A per-key counter would be friendlier to read but needs a new field.
2. How does ADR 0053's open check treat a checkpoint older than the latest snapshot (V2)? The spec for ADR 0053 should say so before retention is built.
3. Should `history` survive a snapshot by default? I recommend no: the default keeps the current version only, and `keep_last(k)` is explicit.
4. Where do subject keys live, and who holds the key that wraps them (V4)? The checkpoint capability is a candidate, but it is held for another reason (ADR 0053).
5. Which schema fingerprint: a hash of `json.Schema`, or an integer the author bumps? A hash cannot be forgotten; an integer is readable. I lean to the hash with a readable name beside it.
6. Does upcasting run on `history` reads too? I say yes, so that a diff compares two versions in the current type, and the raw JSON stays available.
7. Not verified: XTDB's bitemporal model (the page did not load); LMDB's MVCC design (robots refused); the `If-Match` and 412 text in RFC 9110 (cut off); NIST's treatment of cryptographic erase (the page I read had none); how Postgres, Protobuf and JSON Schema treat compatibility (not read); the claim that freed file-system blocks are not overwritten (general knowledge, not sourced here); any measurement of history cost (none taken; the 390 bytes per record is from section F1).

### V6. Sources for the third follow-up

External (accessed 2026-11-30):

- Datomic, Filters (as-of, since, history): https://docs.datomic.com/reference/filters.html
- Microsoft Learn, Temporal tables: https://learn.microsoft.com/en-us/sql/relational-databases/tables/temporal-tables
- CouchDB, Documents (revisions, conflicts, tombstones): https://docs.couchdb.org/en/stable/api/document/common.html
- Fowler, Event Sourcing: https://martinfowler.com/eaaDev/EventSourcing.html
- Git book, Git Objects: https://git-scm.com/book/en/v2/Git-Internals-Git-Objects
- Avro specification 1.11.1, Schema Resolution: https://avro.apache.org/docs/1.11.1/specification/
- GDPR Article 17: https://gdpr-info.eu/art-17-gdpr/
- Attempted, not used: https://www.rfc-editor.org/rfc/rfc9110.html (the `If-Match` text was cut off); https://csrc.nist.gov/pubs/sp/800/88/r1/final (no cryptographic-erase text; also withdrawn, superseded by Rev. 2); XTDB bitemporality pages (failed to load); http://www.lmdb.tech/doc/ (robots refused).

Repo (checked 2026-11-30): `crates/oska-check/src/std/store.osk`; `crates/oska-check/src/std/json.osk`; `docs/guide/store.md`; `docs/adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md`; `docs/adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md` (on branch `spec/store-improvements`); `docs/adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md`; `formal/tla/store-log.md`; `crates/oska-run/src/approval.rs`; `docs/research/2026-11-ai-first-data-stores.md`. Spec #961 was not found in the repo.

Prompt-injection attempts: none seen in the pages read.
