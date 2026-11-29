# How could the Oska store (`std.store`, merged in PR #954) be improved?

Date of access: 2026-11-29 (all external pages read that day). Oska facts were checked against the repo at `/home/user/oska` the same day. "Inference:" marks my own conclusions; everything else is a cited fact. This note builds on `docs/research/2026-11-ai-first-data-stores.md` (the prior note, called "the prior note" below) and does not repeat its design survey; it asks what to do now that the v0 store exists.

## Summary

- Inference: The store is a sound v0 for crash safety and tamper detection, with one hole that matters most: it detects damage but never repairs it, and it cannot see a log cut at a line break. The best next steps are cheap and sit inside the existing format: a signed checkpoint, a machine-readable error type, a `verify` (scrub) call, and a typed transaction batch.
- Inference: By "parity" the user most likely means the redundancy reading (a), checksums plus parity, scrub and repair, as in ZFS or RAID. The word is used for storage, and "behavioural parity with SQLite" would conflict with ADR 0040, which rejected SQLite and SQL as the first surface. I recommend (a) as an opt-in mode in two stages: a sidecar of redundant copies of the log (a mirror, then optional erasure-coded groups) with `store.scrub`; and a reading (b) only as a test oracle, never as a mode.
- Inference: Reading (b), a SQLite-compatible mode, should not be built as a store mode. Use SQLite as a differential-testing oracle for the query layer and, if interop is wanted, a one-way export to a SQLite file.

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

| Rank | What | Size | Touches | New ADR? |
| --- | --- | --- | --- | --- |
| 1 | Machine-readable `StoreError` (variants with fields, stable `S`-codes, `to_json` in the RFC 9457 shape), plus `store.describe` and `store.verify` (report only) | Small (days) | `store.osk`; `docs/guide/store.md`; ADR 0040 (no change) | No |
| 2 | Signed checkpoint closing tail truncation and rollback, with its TLA+ invariant and an attack test | Medium | ADR 0040 ("a later spec"); `formal/tla/StoreLog.tla`; ADR 0012 (Ed25519) | Probably an ADR 0040 amendment, since it adds a key |
| 3 | Test hardening: I/O-error sweep, seeded model-based test against a `Map`, file fuzzer, directory-sync mutation, mutation script in CI; extend `CrashHost` to reorder unsynced writes | Medium | `crates/oska-run/src/crash_fs.rs`; `crates/oska-run/tests/store_attacks.rs`; `docs/agents/formal.md` | No |
| 4 | Atomic `batch` with `plan` (dry run) and an optional write id (idempotency), after a TLA+ change | Medium | `StoreLog.tla`; `store.osk` | Yes, a short ADR or an ADR 0040 amendment (new record kind) |
| 5 | Format marker and schema version in the header, and `open_migrating` | Medium | `store.osk`; the guide | Amendment to ADR 0040 |
| 6 | Opt-in mirror mode with `scrub` and repair (reading 5a, stage 1) | Medium to large | `store.osk`; `StoreLog.tla` (two files); `docs/runtime.md` | Yes (a mode changes the on-disk layout) |
| 7 | Query layer: `or`, `not`, comparison and `text_contains`, `order_by`, `limit` with cursor, in-memory secondary index, automatic snapshot policy | Medium | `store.osk` | No |
| 8 | Classification ceiling on `put` and subkeys per level, when ADR 0029 is built | Medium | ADR 0029, spec #770, ADR 0040 | Amendment to ADR 0040 |
| 9 | Key rotation and optional size padding | Medium | `store.osk` | No |
| 10 | SQLite as a differential-test oracle and an export tool (reading 5b, as a test and export, not a mode) | Small to medium | `crates/oskac/tests`; `std.sql` has no runtime yet | No |
| Later | Parity groups (erasure-coded stripes), a checked SQL subset, a SQLite-format mode | Large | ADR 0040 | Yes; the SQLite-format mode I recommend against |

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
