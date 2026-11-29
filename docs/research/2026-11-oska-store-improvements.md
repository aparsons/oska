# How could the Oska store (`std.store`, merged in PR #954) be improved?

Date of access: 2026-11-29 (all external pages read that day). Oska facts were checked against the repo at `/home/user/oska` the same day. "Inference:" marks my own conclusions; everything else is a cited fact. This note builds on `docs/research/2026-11-ai-first-data-stores.md` (the prior note, called "the prior note" below) and does not repeat its design survey; it asks what to do now that the v0 store exists.

## Summary

- Inference: The store is a sound v0 for crash safety and tamper detection, with one hole that matters most: it detects damage but never repairs it, and it cannot see a log cut at a line break. The best next steps are cheap and sit inside the existing format: a signed checkpoint, a machine-readable error type, a `verify` (scrub) call, and a typed transaction batch.
- Inference: By "parity" the user most likely means the redundancy reading (a), checksums plus parity, scrub and repair, as in ZFS or RAID. The word is used for storage, and "behavioural parity with SQLite" would conflict with ADR 0040, which rejected SQLite and SQL as the first surface. I recommend (a) as an opt-in mode in two stages: a sidecar of redundant copies of the log (a mirror, then optional erasure-coded groups) with `store.scrub`; and a reading (b) only as a test oracle, never as a mode.
- Inference: Reading (b), a SQLite-compatible mode, should not be built as a store mode. Use SQLite as a differential-testing oracle for the query layer and, if interop is wanted, a one-way export to a SQLite file.
- Inference (follow-up of 2026-11-29): Performance and scale are limited by two things in the code today, not by the format: every write is its own `append` plus `sync`, and every open reads the whole log into one text and replays it in Oska code (about 0.3 ms per record native, measured in the follow-up). The cheapest wins are a benchmark baseline, a batch with one sync, an automatic snapshot policy and in-memory indexes. Data larger than memory needs a different engine shape (segments plus an offset index) and a new ADR; past a few million records or a few GB, or when more than one writer is needed, the right tool is an external database through `std.sql`, once that has a runtime.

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

This table was re-ranked on 2026-11-29 to include the follow-up items (marked "follow-up"); the first version had ten rows.

| Rank | What | Size | Touches | New ADR? |
| --- | --- | --- | --- | --- |
| 1 | Machine-readable `StoreError` (variants with fields, stable `S`-codes, `to_json` in the RFC 9457 shape), plus `store.describe` and `store.verify` (report only) | Small (days) | `store.osk`; `docs/guide/store.md`; ADR 0040 (no change) | No |
| 2 | Follow-up: a store benchmark (`scripts/bench-native.sh` workloads for put, open, scan, snapshot at 1k, 10k, 100k records) and a "limits and when to leave" section in the guide | Small | `scripts/bench-native.sh`; `docs/design.md`; `docs/guide/store.md` | No |
| 3 | Signed checkpoint closing tail truncation and rollback, with its TLA+ invariant and an attack test | Medium | ADR 0040 ("a later spec"); `formal/tla/StoreLog.tla`; ADR 0012 (Ed25519) | Probably an ADR 0040 amendment, since it adds a key |
| 4 | Test hardening: I/O-error sweep, seeded model-based test against a `Map`, file fuzzer, directory-sync mutation, mutation script in CI; extend `CrashHost` to reorder unsynced writes | Medium | `crates/oska-run/src/crash_fs.rs`; `crates/oska-run/tests/store_attacks.rs`; `docs/agents/formal.md` | No |
| 5 | Atomic `batch` (one append, one sync: the group commit for a single writer) with `plan` (dry run) and an optional write id (idempotency), after a TLA+ change | Medium | `StoreLog.tla`; `store.osk` | Yes, a short ADR or an ADR 0040 amendment (new record kind) |
| 6 | Follow-up: automatic snapshot policy (after N records or M bytes), snapshot written as many lines instead of one, and streaming replay (read the log in chunks, not as one text) | Medium | `store.osk`; the file API (a ranged or line read); `docs/runtime.md`; `StoreLog.tla` (snapshot shape) | Amendment to ADR 0040 |
| 7 | Format marker and schema version in the header, and `open_migrating` | Medium | `store.osk`; the guide | Amendment to ADR 0040 |
| 8 | Query layer (`or`, `not`, comparisons, `text_contains`, `order_by`, `limit` with cursor) with declared in-memory secondary indexes: hash index for equality, ordered index for range and `order_by`, rebuilt on open | Medium | `store.osk`; ADR 0033 (sorted lists, B-tree waits); ADR 0028 (`Map`) | No |
| 9 | Opt-in mirror mode with `scrub` and repair (reading 5a, stage 1) | Medium to large | `store.osk`; `StoreLog.tla` (two files); `docs/runtime.md` | Yes (a mode changes the on-disk layout) |
| 10 | Classification ceiling on `put` and subkeys per level, when ADR 0029 is built | Medium | ADR 0029, spec #770, ADR 0040 | Amendment to ADR 0040 |
| 11 | Key rotation and optional size padding | Medium | `store.osk` | No |
| 12 | SQLite as a differential-test oracle and an export tool (reading 5b, as a test and export, not a mode) | Small to medium | `crates/oskac/tests`; `std.sql` has no runtime yet | No |
| 13 | Follow-up: larger-than-memory shape: log in segments, an in-memory offset index (key, segment, offset, length) with values read on demand, merge of old segments, hint files for fast open | Large | the file API (positional read); `store.osk`; `StoreLog.tla` (segments); ADR 0040 | Yes |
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
