# Oska

Oska is a secure-by-default programming language designed for AI agents to write and humans to review. These terms describe its security model.

## Authority

**Capability**:
An unforgeable value that grants authority to perform one kind of effect, such as reading files, opening network connections, reading the clock, or generating random numbers. Holding a capability is the only way to perform its effect.
_Avoid_: permission, effect handler, token

**Ambient authority**:
Authority available to code without being explicitly handed to it, such as global state or unrestricted system calls. Oska has none.

**Root of authority**:
The program's entry point, `main`. The runtime grants `main` exactly the capabilities its signature declares, and every other capability in the program comes from those.
_Avoid_: root token, `Root`

**Attenuation**:
Producing a narrower capability from one you already hold, for example a directory capability from `Fs`. Attenuation never widens authority.
_Avoid_: derive, narrow, restrict (as nouns for the concept)

**Directory capability**:
A capability confined to one directory and everything beneath it, such as `DirRead`. All access to a directory goes through one.
_Avoid_: restricted Fs, sandboxed filesystem

**File capability**:
A capability confined to a single file, such as `FileRead`. Using it takes no path.

**Acme capability**:
`Acme`, which grants nothing itself and only attenuates: `restrict_to(domain)` gives an `AcmeDomain`, which permits that domain and the names beneath it. `Client.issue_within` (and `require_names`) refuses an order for any other name before a request is made; plain `issue`, `new_order` and `renew` take no `AcmeDomain` and do not enforce one, and `oskac check` lists each narrowing with its domain (ADR 0025, ADR 0036).
_Avoid_: certificate permission

**Host capability**:
A capability confined to one host and one port, `HostConnect`. It alone can connect, and `connect()` takes no destination. `Net` and `NetConnect` only attenuate to one, with `restrict_to(host, port)` (ADR 0025). A loopback listener, `LoopbackListen`, is the listening counterpart, for a local test server.
_Avoid_: restricted NetConnect, connect-to-any

**Stub resolver**:
`std.dns`, the name resolver written in Oska that `connect()` uses on both backends. It is a public module, and its two prelude methods, `HostConnect.exchange_datagram` and `NetConnect.system_name_servers`, are public (ADR 0026). The trust configuration for TLS is `x509.TrustConfig`, and a test's `t.net_attempts()` lists where code tried to connect.
_Avoid_: system resolver, `RootStore`, `net_requests`

**Budget**:
The capability to spend model tokens and calls, which a model client such as `std.llm` takes. Its counters live in the runtime, so every copy of a budget draws from the same ones. `main`'s is unlimited, and `limit` attenuates it to a child budget that draws from its parent and never has more than the parent has left. It counts tokens, not money.
_Avoid_: quota, allowance (for the capability), wallet

**Reservation**:
The tokens and one call that a budget holds for a request before it is sent. It is settled once: a debit spends what the reply used and returns the rest, and a release returns everything. A reservation the budget, or any budget it was limited from, cannot cover is refused with `OverBudget`, before anything is spent.

**Spend**:
To use up tokens and calls of a budget: what a reservation's debit does. What a budget has spent includes what every budget limited from it has spent.
_Avoid_: charge, consume (for budgets)

**Capability-bearing type**:
A type that is a capability or that contains one, directly or transitively. This includes containment through type arguments, as in `List<Stdout>`, and closures that capture a capability.

**Authority**:
For a function, the set of capabilities it can reach through its capability-bearing parameters. For a package, the union of the authority of its public functions, counted in built-in capability kinds. Which directory or file a capability is confined to is the caller's choice and is not part of a package's authority.

**Authority safety**:
The property that running a function performs only effects of capability kinds in its authority, or of kinds that the closures passed to its `cap fn` parameters captured. It is one of the three theorems stated for Oska Core, with progress and preservation (ADR 0018).
_Avoid_: capability safety, effect soundness

**Widening**:
A change after which a function's, a program's or a dependency's authority includes a capability kind it did not have, or a broader kind in place of a narrower one. A new trust assertion outside a test is a widening too (ADR 0079). A widening must be approved before the build or the authority gate accepts it.
_Avoid_: escalation, upgrade (for this concept)

**Unused authority**:
A capability-bearing parameter, or a field of a `cap struct`, that a function never uses, either directly or by passing it on. The function declares more authority than it exercises, so its authority report overstates what it does. The release check rejects it.
_Avoid_: dead capability, over-privilege (for this concept)

**Authority baseline**:
A saved record of a program's authority report that later reports are compared with. It is committed with the program, and updating it is how a widening is approved. Without an authority policy that approval is advisory.
_Avoid_: authority snapshot, authority lockfile

**Authority policy**:
A signed file that holds the authority baseline, the approved dependencies, the grant, classification ceilings, protected paths, a version number that only goes up, the weakening entries a person permits and the guard base of the Stop gate. A person signs it, and `check`, `run`, `test --integration`, `build`, `release`, `profile --main` and the Stop hook verify it when a policy key is configured. Decided in ADR 0078.
_Avoid_: permission file, manifest (a manifest is the security manifest)

**Policy key**:
The SSH Ed25519 key pair of an authority policy. A person keeps the private half where the agent's tools cannot read it. The verifier reads the public half from the Oska home or `--policy-key`; configuring it turns enforcement on.

**Workspace**:
The directories that the tools a policy limits are assumed to be able to write: the current directory, the checked directory, and every repository or package around either. Whatever sits directly in any directory above the current or checked directory is inside too. The home directory and the file system's root are never a workspace. A policy key inside the workspace is refused.
_Avoid_: project directory, sandbox (for this concept)

**Advisory**:
The label of a result with no policy key: whoever can write the program can also write what it is compared with, so nothing stops them from approving their own change.
_Avoid_: unenforced mode, soft fail

**Weakening guard**:
`oskac check --guard <base>`: a syntactic report of changes that make a program less checked, such as removed tests, removed or textually weakened contracts, a larger `[approved]` list or a new audit site. It exits 3 unless every entry is permitted by the signed authority policy. It does not see a rewrite that is weaker in place. Decided in ADR 0078.
_Avoid_: test protection, anti-cheat

**Agent profile**:
`oskac run --profile=agent`: a fail-closed bundle of a signed authority policy, the grant, default run limits, no subprocesses and a trusted approver. It never falls back to a weaker mode. Decided in ADR 0080. Not built yet.
_Avoid_: sandbox (it adds no OS isolation)

**Security manifest**:
A signed, machine-readable statement bound to a compiled artifact. It says which properties the checker established, which the runtime enforces and which are only assumed. The `proven` tier stays empty. Decided in ADR 0080. Not built yet.
_Avoid_: SBOM, proof

**Trace**:
A record of every capability result of one run, made with `--record` and fed back by `oskac replay`. Values above Public are encrypted, and each task has its own log. Decided in ADR 0080. Not built yet.
_Avoid_: log, recording

**Authority grant**:
The most authority an embedder allows one piece of code to have for one run. Unlike an authority baseline, it is set by the embedder, is not committed with the code, and cannot be updated by the code's author: code whose authority goes past it is refused, never approved.
_Avoid_: grant file, sandbox policy, allowlist (for this concept)

**Pure function**:
A function with no capability-bearing parameters and no parameter whose type is or holds a bounded type parameter, whose type argument could be capability-bearing. It cannot perform effects, and it is deterministic.

**Tool**:
One operation that an agent, such as an MCP client or a model, may call by name, with JSON arguments that match its input schema. A tool reaches only what its toolset holds.
_Avoid_: function, command, action (for this concept)

**Toolset**:
A value that describes a set of tools and runs them: a `cap struct` holding only the attenuated capabilities its tools need, implementing `std.mcp`'s `Toolset` trait.
_Avoid_: server, tool registry (for the value itself)

**MCP server**:
An Oska program that calls `std.mcp`'s `serve` with a toolset: it speaks MCP over standard input and output, one JSON-RPC message per line, and returns when standard input closes. It serves two protocol eras, the modern one (2026-07-28, each request carrying its own `_meta`) and the legacy one (2025-11-25, which starts with `initialize`).
_Avoid_: agent (the client is the agent), plugin

**Derived annotation**:
A tool's `readOnlyHint`, `destructiveHint` or `openWorldHint`, which `serve` computes from the capabilities the checker found the tool reaches. A program has no way to set one by hand, so a hint is never more permissive than the tool's authority.
_Avoid_: hint (alone), claimed annotation (a derived one is never claimed)

**Protocol era**:
One of the two versions of the MCP wire protocol that `serve` speaks. The modern era (2026-07-28) is stateless: every request carries its protocol version and client capabilities in `_meta`. The legacy era (2025-11-25) starts with `initialize` and has `ping`. `initialize` chooses the legacy era for the rest of the session.
_Avoid_: mode, version (alone)

**Session**:
What `std.mcp`'s `handle` remembers between messages: the server's info, the tools as listed when the session began, and whether the client chose the legacy era. It is a value that `handle` takes and returns, not a connection.
_Avoid_: connection, client state

**Per-tool authority**:
The authority report's entry for one tool of a toolset: the capabilities the code that runs that tool can reach, computed from its arm of the `match` on the tool's name, not the union of the whole toolset.
_Avoid_: tool permissions, tool annotations (for this concept)

**Pre-state value**:
A value in a postcondition captured with `old(...)` when the function is entered, before a mutating method changes its receiver. Not built yet.
_Avoid_: previous value

**Program input**:
Data given to `main` that grants no authority, such as `Args`.
_Avoid_: calling it a capability

**Mutating method**:
A method that declares `var self`. It can change its receiver in place, and can only be called on a `var` binding.
_Avoid_: inout, mut ref

**Prelude**:
The built-in declarations, written in Oska, that every program can use without importing them, such as `Int`, `Option`, `Result`, and the capabilities that `main` takes for common work. A type that a program declares itself shadows a prelude name in that program (ADR 0052). `Budget`, `Sched`, `Spawn`, `TestContext` and the approval types are not in it: they are in `std.budget`, `std.sched`, `std.proc`, `std.test` and `std.approval`. It holds no function that does I/O, and the manifest's `edition` key versions it.
_Avoid_: stdlib (for this subset), builtins, ambient names

**Edition**:
The version of the prelude that a package is written for, a year in a string such as `"2026"`, set by the `edition` key of the manifest. A manifest without the key means the current edition. A change that can alter what existing code means ships in a new edition. An edition `oskac` does not know is `E0439`, and the lockfile records the edition of each package.
_Avoid_: release, language version, prelude version

**Checked program**:
A program the checker has accepted, with every name, method call, and conversion already resolved, and every expression and slot typed. Both the interpreter and the native backend run only checked programs.
_Avoid_: IR, compiled program

**Panic**:
A runtime failure that stops the current task and cannot be caught, such as integer overflow or an out-of-bounds index. A panic means the program has a bug; an `Err` returned from `main` does not.
_Avoid_: exception, crash

**Ord**:
The prelude trait of a type whose values have one total order, through `cmp(self, other) -> Ordering`. `<`, `<=`, `>` and `>=` work on every `Ord` type. The integer types, `Bool`, `String` (by Unicode code point), `Option<T>` and `List<T>` are `Ord` (the last two when `T` is). `Float` and `Secret<T>` are not.
_Avoid_: Comparable, PartialOrd

**Ordering**:
The enum `Less`, `Equal`, `Greater`, which `cmp` returns and a custom sort key gives to `sorted_by`.
_Avoid_: Comparison, sign

## Untrusted data

**Untrusted value**:
Text or bytes that came from outside the program, through a capability or a program input. Text and byte operations keep a value untrusted. Converting it to a validated type, or reading a number or a `Bool` out of it, gives a trusted value.
_Avoid_: tainted, dirty, unsafe input

**Bytes**:
The prelude's buffer of raw bytes, for binary data that is not text. It is a value, like every Oska value, and it carries the same trust flag as text.
_Avoid_: byte array, blob, binary string

**Array**:
`Array<T, N>`: a value of exactly `N` items of type `T`, where the length `N` is part of the type, so `Array<U8, 32>` and `Array<U8, 64>` are different types and assigning one to the other is a compile error. It is copied on write like a `List` and its items keep their trust flag. Unlike a `List`, its length never changes. Arrays are outside Oska Core (ADR 0071).
_Avoid_: fixed list, vector, buffer

**Length parameter**:
A generic parameter that stands for an array length, declared `const N: Int` beside type parameters. A length is an integer literal, a length parameter, or a sum or product of those (ADR 0071); a module `const` is not a length yet. The checker solves it at each call.
_Avoid_: const generic, size parameter, dimension

**Map**:
`Map<K, V>`, in the prelude (no `use`): a value that holds entries and finds one by its key. Keys need `Eq` and `Hash`; ADR 0028 refuses `Float` and secret values as keys: a secret key is refused now (`E0351`, `E0354`), a `Float` key once `Float` exists. Like a list, it is copied on write. It has an entry limit (`P0044`), and keys that collide under every hash it tries panic with `P0045`.
_Avoid_: dictionary, hash table, hash map

**Entry**:
One key and its value in a map. `entries()` gives them in insertion order.
_Avoid_: pair, item, member (a `std.json` member is a different type)

**Set**:
`Set<T>`, in the prelude (no `use`): a value that holds distinct items in insertion order. Items need `Eq` and `Hash`; ADR 0032 refuses `Float` and secret values as items. It is built over a `Map` and shares its limits (`P0044`, `P0045`). There is no literal: `Set.of(list)` builds one. `a.union(b)`, `a.intersection(b)` and `a.difference(b)` give a new set in `a`'s order (union: `a`'s items, then `b`'s new ones). Its items are not `Entry` values: `Entry` stays `Map`-only.
_Avoid_: hash set

**Deque**:
`Deque<T>`, in the prelude (no `use`): a value that holds items in a line, with amortized O(1) `push_back`, `push_front`, `pop_back` and `pop_front`. A pop on an empty deque gives `None`. It has an item limit (`P0051`). There is no literal: `Deque.of(list)` builds one.
_Avoid_: queue, stack, ring buffer

**SortedMap**:
`SortedMap<K, V>`, in the prelude (no `use`): a value that holds entries in ascending key order, over a sorted `List` with binary search (O(log n) `get`, O(n) `put` and `remove`). Keys need `Ord` (ADR 0034); `Float` and `Secret` keys are refused. `first` and `last` give an `Option`. A repeated key in `SortedMap.of(entries)` keeps the last value. A bad user `Ord` gives a wrong answer, never a memory error. There is no literal and no entry-limit panic. A B-tree is a later option (ADR 0033).
_Avoid_: ordered map, tree map

**SortedSet**:
`SortedSet<T>`, in the prelude (no `use`): a value that holds distinct items in ascending order, over a sorted `List` with binary search. Items need `Ord`; `Float` and `Secret` are refused. `SortedSet.of(list)` drops repeats. There is no literal. See `SortedMap` and ADR 0033.
_Avoid_: tree set, ordered set

**SortedEntry**:
One key and its value in a `SortedMap`, as `to_list()`, `first()` and `last()` give them: a struct with `key` and `value`. Not an `Entry`, which stays `Map`-only.
_Avoid_: pair, item, member

**Insertion order**:
The order in which a map's keys were first added. Iteration always follows it, on every platform and both backends. Updating a key keeps its place; removing it and adding it again moves it to the end. `SortedMap` and `SortedSet` are the exception: they iterate in key order.
_Avoid_: hash order, sorted order

**Validator**:
A function that inspects an untrusted value and, only if the value passes its checks, returns a trusted value of a validated type, such as an `Email`.
_Avoid_: sanitizer

**Trust assertion**:
An explicit, audited point where code declares untrusted text or bytes trusted, normally inside a validator.
_Avoid_: untaint, sanitize, cast

**Audit site**:
A place in the source where code deliberately weakens a guarantee, such as a trust assertion or a secret exposure. Tooling lists every audit site for review.
_Avoid_: escape hatch (informal)

**Secret value**:
A value whose contents are never displayed, logged, interpolated, or compared with `==`. Making a value secret is not an audit site; the only way to read it is an explicit, auditable exposure.
_Avoid_: sensitive, private

**Secret integer**:
A secret value of a fixed-width unsigned integer type: `Secret<U8>`, `Secret<U32>` or `Secret<U64>`. Code may compute with it in constant time, but never branch on it, index with it, divide by it, shift by it, or order it.
_Avoid_: constant-time int, CtU32

**Cryptographic key**:
A secret value of the prelude's key type, which can be neither copied nor shared and is wiped when it goes out of scope. Reading its bytes is an audit site, and so is a named copy. Decided in ADR 0063; the use-once rule is in ADR 0082. The prelude type is `CryptoKey` until user-defined `Key` types can coexist (ticket #1058); `CryptoKey` is built.
_Avoid_: key bytes, secret buffer (for a private or symmetric key)

**Constant time**:
The property of code that no conditional branch or memory address depends on a secret value, and no secret is a divisor or a shift amount, so the path the code takes and the memory it touches do not reveal the secret. It holds for native code, not for the interpreter, and not for what the hardware does with the instructions.
_Avoid_: timing-safe, side-channel free

**Default AEAD**:
The authenticated encryption mode that `std.aead` uses when a program names none: AES-GCM-SIV, which leaks only that two messages were equal when a nonce repeats. A program can name another mode, and FIPS mode refuses the default. Decided in ADR 0070 and not built yet.
_Avoid_: default cipher, default algorithm

**Classification**:
A flag on text and bytes that says how far the data may travel: `Public`, `Internal`, `Confidential` or `Restricted`, in that order. Decided in ADR 0029 and built; it is separate from an untrusted value and from a secret value, and a value can have any combination.
_Avoid_: sensitivity level, label, tainted, sensitive

**Ceiling**:
The highest classification that a sink capability accepts, `Public` by default. Attenuation can only lower it, and raising it above the baseline is a widening, shown in the authority report as `HostConnect<Internal>`. Decided in ADR 0029.
_Avoid_: clearance, limit

**Control classification**:
The highest classification of the conditions that decide whether a point in a function runs. A value written, and a sink called, at that point takes at least that classification, so a branch on classified data cannot leak through what it controls. Decided in ADR 0083; not built.
_Avoid_: implicit flow, program counter, taint

**Refined type**:
A base type with a condition, such as an `Int` between 0 and 100, made only by a checked constructor. A guard on the same condition lets the checker skip the run-time check and report the construction as `statically checked`. Decided in ADR 0084; not built.
_Avoid_: subset type, constrained type, newtype

**Declassification**:
Lowering a classification on purpose. Only code that holds a `Declassify` capability can do it, and every use is an audit site. Decided in ADR 0029 and built.
_Avoid_: downgrade, unclassify, redact

**Store**:
A typed, embedded record database that one program opens through a directory capability and a store key. It keeps a hash-chained append-only log and a snapshot, holds one writer at a time, and is queried with typed values, never with query text. Decided in ADR 0040 and built as `std.store`; it is separate from `std.sql`, which talks to an external database.
_Avoid_: database engine, DB, datastore

**Store key**:
The secret value that seals the records of one store at rest in the Sealed mode. Holding the directory capability without the store key gives no access to the contents of a Sealed store, and a subkey can cover one table or one classification. An Authenticated store uses it only to tag the log, and a Plain store has none.
_Avoid_: password, master key

**Checkpoint**:
A signed pair of a sequence number and the head hash of a store's log at that sequence. Open checks it against the log, so a log that was cut short or replaced by an older copy of the directory is refused instead of opening without an error. Decided in ADR 0053. It is not the snapshot, which is the store's own compact copy of its records.
_Avoid_: save point, backup, anchor

**Checkpoint capability**:
The capability that holds the checkpoint key and the place of a store's checkpoint, kept apart from the directory capability so that a copy of the store directory alone cannot be rolled back unseen. A new store needs one to be created and opened. Decided in ADR 0053.
_Avoid_: signing key, anchor

**Store segment**:
One file of a store's log. The writer appends to the active segment and closes it at a size limit; a closed segment is never written again and only a merge replaces it. Sequence numbers and the hash chain run unbroken across segments. The first segment is the file `log`, the others `log.<first sequence number>`. A segment's sealed header is decided in ADR 0054 and not built; the merge is built (ticket #1097). A segment is read on demand by the offset index.
_Avoid_: shard, chunk, log file (alone)

**Read chunk**:
The run of bytes of one store file (the log or the snapshot) that open reads at one time, 32 KiB, cut at its last line break so that it holds whole lines. Open replays a chunk's lines and drops the chunk before it reads the next, so its memory is a few chunks and the live records, not the file; a line longer than a chunk is read whole. It is a way of reading, not a part of the store on disk, and it is not a store segment. Built in ticket #1089 (ADR 0054's streaming replay). A read on demand of one record is a ranged read of one line, not a chunk.
_Avoid_: segment, block, page

**Offset index**:
The in-memory map from each key of a store to where its record's line is (file, byte offset, length, sequence number, line hash) and its label, so that a value is read from disk when asked for and not held in memory, and checked against that hash and label when it is read. It is rebuilt on every open: from the records, or, for a closed segment that has a hint file that opens under the key and agrees with the segment's size and its first and last record, from the hint, which is checked and never decides what a read returns. Built as an opt-in (`store.open_large`, `read_large`) in ticket #1096, ADR 0054. A hint file lets open skip a closed segment.
_Avoid_: key directory, persisted index

**Active segment**:
The one store segment the writer appends to. It is closed, and the next one started, when it passes the segment size limit (4 MiB by default, set per open by the writer). A merge never takes it. Decided in ADR 0054.
_Avoid_: current file, head file

**Merge**:
The writer's replacement of a run of adjacent closed segments by one segment, which drops dead records and keeps each live record's sealed line unchanged. It runs with the store key and never moves a checkpoint down. `Store.merge()` takes all the closed segments (and does nothing when the active segment is empty); a merge that a crash cut short leaves merged-away segments that open does not read. Decided in ADR 0054, built in ticket #1097.
_Avoid_: compaction, vacuum, snapshot (a snapshot is the store's own compact copy of its records)

**Skip line**:
A sealed line in a merged segment that stands for a run of dropped records: the first and last sequence number of the run and the record hash at its end, and nothing about what the records held. It keeps the hash chain checkable across the gap. Decided in ADR 0054, built in ticket #1097.
_Avoid_: tombstone, gap marker

**Hint file**:
A cache beside a closed segment, `hint.<first record>`, that lists for each key the segment touched where its record's line is, its hash and its label, sealed under the store key (no value, no key or label in the clear), so that open on demand can skip reading the segment. It is used only if it opens and agrees with the segment's first and last record, and a missing or bad one costs time and never changes what the store holds. Built in ticket #1098, ADR 0054.
_Avoid_: index file, annotation

**Block**:
A run of consecutive live records in a merged segment that share one label and one writer, ended whenever either changes and at a skip line. It is the only unit that compression or export may take. The merge does not split on the actor a record names, so today a block is a run of one label; `Merged.blocks` lists them. Decided in ADR 0054, built in ticket #1097.
_Avoid_: chunk, page

**Checkpoint key**:
The key that signs a store's checkpoint: Ed25519, or ML-DSA-65 for a store made with `new_mldsa`, or ML-DSA-87 for one made with `new_mldsa87` (ADR 0053 amendment). It is held by the checkpoint capability and its public half is named in the store's marker. It is replaced on purpose with `store.replace_key`, or with a key recovery when it is lost.
_Avoid_: signing key, store key (that is the key that seals records)

**Key recovery**:
The `KeyRecovery` capability: it names a lost checkpoint key by its public half and lets `store.recover_key` move the store to a new checkpoint key after checking the checkpoint and the log. It shows in the authority report as its own line, and a function that gains one is a widening. Give it only to the person who runs a recovery.
_Avoid_: recovery key, signing key, admin key

**Batch**:
Several writes of a store as one record: one append and one sync, so a crash keeps all of them or none. Written with `Store.batch`, in format version 3. A merge keeps a batch's line whole, and an offset index gives all its keys the one place.
_Avoid_: transaction, group commit

**Store mode**:
How a store protects its records on disk, fixed when the store is created and shown by `describe` and in the authority report. Sealed (the default) encrypts and authenticates each record with the store key. Authenticated writes records in the clear and makes the log tamper-evident with the hash chain and a keyed tag. Plain writes records in the clear and relies on the hash chain and the checkpoint. Authenticated and Plain stores accept only `Public` records.
_Avoid_: encryption setting, security level, plaintext flag

**Revision**:
The sequence number of the write that last changed one key of a store. A conditional write names the revision it expects and fails with a typed conflict if the key has changed since. A key with no record has revision 0. Built (`get_rev`, `put_if`, `delete_if`).
_Avoid_: version number, etag

**Change feed**:
The keys of a store that changed after a sequence number, read a page at a time with `changes_since(seq, limit)`. Each key is listed once, at the revision of its last change, oldest first, with whether the change was a delete and its label. A page holds at most the limit and never more than 1000. The **cursor** is the page's `next`, the sequence number to ask after for the next page.
_Avoid_: event stream, watch, subscription

**Retained history**:
What a store can still answer about the past: the changes after the sequence number its snapshot ends at (every change when it has no snapshot). A question older than that is the typed error `TooOld` (`S0013`), never a partial answer. With the default retention policy it is the only history there is. `history` and `get_at` read the versions a snapshot keeps (the current version of each live key by default), through the history capability.
_Avoid_: backlog, audit log

**Schema version**:
The number a versioned store codec writes in every record's header (`schema`), 1 or more; a record with none is version 0. A record of an older version is read through upcasters, one for each version up to the codec's; one that cannot be read is the typed error `Schema` (`S0016`). It is not the store's format version, which belongs to the files and not to the record type.
_Avoid_: migration number, revision (a revision is a sequence number)

**Upcaster**:
A declared step from one schema version to the next, given as the schema the old version was written with and either a function from the old JSON to the new, or no function (`Upcaster.direct`) when the change is compatible by Avro's rules, which the store checks when it opens (`Incompatible`, `S0017`). A read applies them in order, and nothing is rewritten on disk.
_Avoid_: converter, adapter

**Migration**:
The one-time move of a store to its codec's schema version (`open_migrating`): a `migrate` record in the chain naming the old and new fingerprints and the actor, then a snapshot at the new version. Reading an older record through an upcaster is not a migration; it rewrites nothing.
_Avoid_: conversion

**Schema fingerprint**:
The SHA-256 of a schema's structure (kinds, field names and order, which fields are required, string choices) with its descriptions left out, written in the header beside the schema version. A record whose fingerprint is not the one of its version's schema is refused, because the schema changed and the version did not.
_Avoid_: schema hash, checksum

**History capability**:
The authority to read the past of a store's keys with `history` and `get_at`, apart from the capability that opened the store: `store.History`, made from a directory capability and a key prefix. It narrows by prefix and works only in the store whose directory it reaches; anything else is the typed error `Denied` (`S0014`). It has no label of its own.
_Avoid_: audit capability, read-history flag

**Erasure capability**:
The authority that holds the wrapping key of a store's subject keys, in a directory of its own outside the store's: `store.Erasure`. Writing a subject's records and destroying (`erase`), holding and releasing a subject need it; reading the past does not give it, and it does not give the past. Apart from the history capability and the checkpoint capability (ADR 0057).
_Avoid_: key manager, delete capability

**Subject key**:
A random key that seals one subject's records in a sealed store. It is kept in the keyring wrapped under the wrapping key and is unwrapped only in memory; destroying it (`erase`) erases the subject's records from the store and from every copy of it (`put_subject`, `erase`).
_Avoid_: user key, record key

**Legal hold**:
A state of a subject's keyring entry, put with `hold` and lifted with `release` through the erasure capability, each a log record with the actor and a reason code. A held subject cannot be erased or redacted (`Held`, `S0026`) and its replaced records are kept by retention at a snapshot. `describe` counts held subjects. It is a rule of the store, not a guard against a copy of the wrapping key.
_Avoid_: freeze

**Wrapping key**:
The random 256-bit key, held by the erasure capability and never in the store's directory, from which each subject key's wrapping key is derived. Erasure is only as strong as the destruction of it and of every copy of the capability's directory.
_Avoid_: master key, store key (that is another key)

**Version**:
One write or delete of a key that history still holds: its revision (the sequence number), its operation (`put`, or `delete` for a tombstone), its actor and its label as read, which is joined with the labels of every later version of the key and the store's floor, and for a put its value.
_Avoid_: revision (that is the number)

**Restore**:
Writing an old version of a key again as a new write, with `restore` or `restore_if` (the latter only if the key is still at a revision). The old version stays. The new write has the joined label of the version as read and never a lower one. A redacted or erased version cannot be restored (`Redacted`, `Erased`).
_Avoid_: rollback, undo, revert

**Diff**:
Two versions of one key side by side, each with the label it reads with (joined with every later version). The store does not compare their values.
_Avoid_: patch, delta

**Actor**:
The name a program gives with `set_actor` for who writes: a user or an agent. It is sealed in the record and shown in a version. The store does not check it, so it is only as true as the program that opened the store.
_Avoid_: author, user id

**Tombstone**:
The record that a `delete` writes. It hides the key from reads and shows in the change feed as a deleted change with a label that joins its own with the label of what it removed. The store keeps it until the next snapshot. It is not a soft delete in the schema, and not an erasure.
_Avoid_: soft delete

**Retention policy**:
The rule, chosen when a store is created, that says which old versions of a record a snapshot keeps: only the current version (the default), the last k versions of each key, the versions of the last M sequence numbers, or a rule for each classification. A subject on legal hold is exempt: a snapshot keeps its replaced records. It is shown in `describe`. A snapshot is the only place where versions are dropped.
_Avoid_: expiry, TTL, history setting

**Redaction**:
Taking one older version's body out of what the store reads, with `redact` and the erasure capability. The redaction is itself a record in the log with its actor and a reason code, so the chain stays valid; the version keeps its sequence number, key and label and reads as `Redacted`. The sealed body leaves the live files at the next snapshot, and stays in earlier backups and freed blocks. It is not a delete, which writes a tombstone and keeps the earlier versions.
_Avoid_: scrub, wipe

**Record label**:
The classification and trust that a store writes with each record and restores on read. A read gives the higher of the record label and the classification of the capability that opened the store; only `Declassify` lowers it. Decided in ADR 0040. Built with the trust flag and the classification (ADR 0029).
_Avoid_: row security, policy, tag

**Scoped handle**:
A store handle made by attenuation from a `Store`, which holds a subset of its authority (ADR 0008, ADR 0081). There are three: `st.read_only()` (a `Reader`, which reads and cannot write), `st.scope(prefix)` (a `Scoped`, which reads and writes only keys that start with the prefix) and `st.inbox()` (an `Inbox`). None can be turned back into a `Store`. A program gives one to an agent, here the program or model that holds the handle, not the MCP client that a toolset serves.
_Avoid_: sub-store, namespace, view

**Inbox**:
The scoped handle that only appends: `st.inbox()` gives an `Inbox<T>` with `append(key, value)`, which never replaces a record. It reads nothing, so a holder can report to a store and not read it. Decided in ADR 0081.
_Avoid_: mailbox, queue, drop box

**Projection**:
A read of a store record for a model with named fields removed before anything is built for it. It is attenuation of a read: it carries the label of the whole record and its trust flag unchanged and never lowers them. A name that is not a field of the record is refused. Decided in ADR 0081.
_Avoid_: view, mask, redacted read

**Write receipt**:
What a store write returns, `store.Receipt(seq, head)`: the sequence number of the record the write appended and the hash of its line, the head of the log right after it. A reviewer finds the log's line at `seq` and checks it against `head`. A failed write returns its typed error and no receipt.
_Avoid_: acknowledgement, transaction id

**Query plan**:
What `explain` returns for a query, a `Plan`: the access (a scan or an index), the index, the conditions, an estimate of the records the run would read, the budget and the error the run would give. It is a fixed size, holds no key, value or label, and runs nothing.
_Avoid_: query text, execution plan (a store runs no optimiser)

**Export**:
The live records of a store, or of the keys under a prefix, as one canonical JSON text with each record's label and the SHA-256 of that text (`export`, `export_scope`). Two exports of one state are byte-equal. It is the state, not the log, and a record sealed under a subject key is not in it.
_Avoid_: dump, backup (an export is not a copy of the store)

**Approval**:
A person's yes to one consequential action, such as a tool deleting a file, recorded with the action's summary and details. Only an approver makes one, and it is single use: the tool it is given to consumes it, and the runtime refuses a second use. It is not the approval of a widening, which is a change to an authority baseline that a reviewer makes before a build.
_Avoid_: consent, confirmation token

**Approver**:
Who an approval comes from: the person at a terminal, asked over standard error with the answer read from standard input, or a test's scripted stand-in. An approver over standard input is only as strong as whoever controls that stream, so under the agent profile an approver must be a channel the agent cannot write, such as the terminal device or a host interface (ADR 0079).

**Approval summary**:
The trusted text that says what an approval is for, shown above its untrusted details. Both are shown with control and bidirectional characters made visible, so neither can disguise the action.

**Sink**:
An API where data leaves the program or affects how it behaves, such as SQL queries, process execution, HTML output, filesystem paths, network hosts, or logs.

**Sink literal**:
A string literal tagged with the name of a sink, such as `sql"..."`. It provides the text for a structural position and can never interpolate values.
_Avoid_: tagged string, raw query

**Data position**:
An argument to a sink that is treated only as data. It accepts untrusted values. Examples are SQL parameters, escaped HTML text, and process arguments.

**Structural position**:
An argument to a sink that decides code, commands, paths, or destinations. It rejects untrusted values. Examples are SQL query text, a program name, `TrustedHtml`, an attenuation directory, and a network host.

**Pattern**:
The text of a regular expression, the argument of `regex.compile`. It is a structural position: it must be trusted text, so untrusted text as a pattern is `E0300`. `regex.escape` makes any text a pattern that matches exactly that text. A replacement template is a structural position in the same way.
_Avoid_: regex string, expression (for the text)

**Regex**:
A compiled pattern that matches in time proportional to the length of the input times the size of the pattern. It has no backreferences and no lookaround. A match is leftmost-first and reports byte offsets.
_Avoid_: regexp, regular expression (for the compiled value)

## Knowledge graphs

Not built yet. The terms follow RDF 1.1 Concepts and fix how Oska will hold them (the first spec is `std.rdf` with SHACL-core; the plan is in the knowledge graph research note).

**Iri**:
A validated type for the name of a thing in a graph: an absolute IRI under RFC 3987, at most 2,048 bytes, that also passes the look-alike rules of ADR 0068. Text read from a file is untrusted; only the validator gives an `Iri`. Not built yet.
_Avoid_: URI, URL, identifier (for the value)

**Literal**:
A value in the object place of a triple: its lexical form (text), a datatype `Iri` and an optional language tag. Two literals are equal when all three are equal, so `"01"` and `"1"` of the same datatype differ. Numbers and booleans are parsed from the lexical form when asked, never at read time, so a `Float` never sits inside a `Set`. Not built yet.
_Avoid_: typed value, scalar

**Triple**:
A subject, a predicate and an object: the subject is an `Iri` or a blank node, the predicate an `Iri`, the object an `Iri`, a blank node or a `Literal`. Not built yet.
_Avoid_: statement, fact, edge

**Graph**:
A `Set<Triple>`. N-Triples reads and writes one. A graph is the unit that SHACL validates. Not built yet.
_Avoid_: knowledge base, model

**Dataset**:
One default `Graph` plus named graphs, found by their label (an `Iri` or a blank node) in a `Map`. N-Quads reads and writes one. A dataset has a total triple cap as well as the cap on each graph. Not built yet.
_Avoid_: quad store, graph collection

**Shapes graph**:
A `Graph` of SHACL constraints that a data `Graph` is checked against. It is data, so it is untrusted when read from a file; only `std.shacl` may compile a `sh:pattern` from it (ADR 0044, amendment of 2026-12-06). Not built yet.
_Avoid_: schema, ruleset

## Packages

**Module**:
One source file. Its items, methods and struct fields are private to it unless marked: an item or method with `pub(pkg)` or `pub`, a field with `pub`. The methods of an `impl` belong to the module the `impl` is in.

**Package**:
A set of modules published together from one git repository and named by its URL. Its `pub` items are its API, and its authority is counted over that API alone.
_Avoid_: crate, library (for this concept)

**Manifest**:
The file in which a package states its identity, its edition, its direct dependencies, and the authority approved for each one.
_Avoid_: package file, config

**Package cache**:
A local directory that holds fetched packages, keyed by package URL and version tag. The build reads packages from it and never from the network.
_Avoid_: vendor directory, registry

**Lockfile**:
The record of the exact version, edition, commit, content hash and computed authority of every package in the dependency graph.

**Direct dependency**:
A package named in the manifest. Only direct dependencies need authority approval.

**Dependency alias**:
The snake_case key under which the manifest names a direct dependency, and the first segment of a `use` path into it (`use json.x`). It is never `pkg` or `std`.
_Avoid_: import name, package name (for this concept)

**Approved authority**:
The capability kinds that the manifest's `[approved]` table lists for a direct dependency. It covers the dependency's whole subgraph, and a package whose authority goes past it fails the build. Written in the words of an authority baseline.
_Avoid_: permissions, allowlist (for this concept)

**Canonical listing**:
The ordered record of a package's files that its lockfile hash covers: sorted path, mode and contents, with no time stamp or owner. The same files give the same bytes on every platform.
_Avoid_: archive hash, tarball hash

## Execution

**Interpreter**:
The toolchain's way of running a checked program directly, with no executable. It is the reference for what every program does, except that a program in Oska Core is judged by Oska Core's semantics (ADR 0018).
_Avoid_: VM, evaluator

**Native backend**:
The part of the toolchain that compiles a checked program into a standalone executable for a platform, with no outside assembler or linker. On Linux the executable uses no C library; on macOS it calls the system only through `libSystem`, the one library macOS supports calling the kernel through (ADR 0015); on Windows it calls only `kernel32`, `ntdll`, `ws2_32` for sockets, `ProcessPrng` and `GetAdaptersAddresses` of `iphlpapi` (ADR 0020, amended by ADR 0026). A program it cannot compile yet is refused, never compiled wrongly.
_Avoid_: codegen, JIT

**Supported platform**:
An operating system and processor that `oskac` is released for: Linux on aarch64 and x86_64, macOS on aarch64 and x86_64, and Windows on x86_64. Every feature works the same on each, natively, with the same security guarantees.
_Avoid_: OS

**glibc build**:
The Linux `oskac` that links glibc dynamically, so it runs only where glibc 2.35 or newer is installed. It is one of two builds of `oskac` for the Linux supported platform, and the faster one, so the installer picks it wherever it can run (ADR 0022).
_Avoid_: dynamic build, the Linux binary

**musl build**:
The Linux `oskac` that is a static executable with musl inside it, with no dynamic loader and no shared library, so it runs on any Linux, an empty container included. It is a variant of the Linux supported platform, not a platform of its own: it takes the same target platforms and builds the same bytes as the glibc build. It runs at about the same speed on aarch64, and up to about 1.2x slower on x86_64 for the site build and more for text-heavy work (ADR 0022; `docs/research/2026-11-musl-oskac-performance.md`).
_Avoid_: static build, Alpine build, musl platform, musl target (for `oskac`'s own build)

**Parallel task**:
A task that runs at the same time as other tasks of its scope, on a worker. A task that captures no capability may always run in parallel. A task that captures a capability runs in parallel only in a scope that holds `Sched`, and otherwise in spawn order (ADR 0046).
_Avoid_: thread, async task, green thread

**Worker**:
One of the fixed number of operating-system threads that run parallel tasks. A task that waits gives its worker back (ADR 0046).
_Avoid_: thread pool member, executor

**Seeded scheduler**:
The `Sched` a test receives as `t.sched`. It picks the order of tasks from a seed, so a failing run reproduces and another seed explores another interleaving (ADR 0046).
_Avoid_: random scheduler, fuzzer

**Parity gate**:
The rule that a feature is done only when it works natively, with the same output and the same security guarantees, on every supported platform. Where operating systems differ, Oska defines the result: its own error wording, `/` in paths, no newline translation and its own exit codes.

**Host**:
The supported platform `oskac` itself is running on. Unlike an embedder, it is a platform, not a program.

**Embedder**:
A program outside Oska that runs code a model wrote, in a sandbox it controls, and supplies the tools that code may call, as code-mode agents do. Oska meets an embedder as a tool provider, as the language of the model's code, or as a checker of that code.
_Avoid_: host, code-mode host, MCP host (for this concept), agent harness

**Target**:
What `oskac build --target` writes for: a supported platform, `wasm32`, a WebAssembly module with WASI 0.1, or `android-aarch64` or `android-x86_64` (ADR 0072; both Android targets are Not built yet). `wasm32` and the Android targets are not supported platforms, are never in `--target all`, and have a refused set (ADR 0047, ADR 0072).
_Avoid_: triple, architecture, backend (for the thing chosen with `--target`)

**Refused set**:
What a target cannot honour yet. For `wasm32` it is capabilities: `HostConnect`, `NetConnect`, `Net`, `NetListen`, `LoopbackListen`, `Spawn` and `Sched`. A program that can reach a call that needs one does not build for that target, under every flag. One table in the checker lists them, and the docs read it.
_Avoid_: unsupported list, blocklist, denylist

**Target platform**:
The supported platform an executable is built for. Any host can build for any target platform, and the same program built by the same `oskac` gives the same bytes on every host.
_Avoid_: triple, arch

**Android binding**:
A function that a program calls to reach one Android framework API. It is generated from a pinned description of the API, so its name and signature are checked at build time, and its JNI call lives only in the runtime. The build output lists every binding that a program can reach (ADR 0072). Not built yet.
_Avoid_: JNI call (for what a program writes), native method, wrapper

**Runtime**:
What runs alongside a program to provide what the language promises it: memory, text, panics, the capabilities `main` is granted, filesystem confinement and the test host. For native executables it is `std.rt`, an Oska module owned by the toolchain and compiled into every executable, which no program can import; the interpreter provides the same itself.
_Avoid_: libc, runtime library

**System-call intrinsic**:
A body-less function in the runtime that performs one operating-system call. It is the only way native code reaches the operating system, and naming one anywhere outside the runtime is an error.
_Avoid_: syscall wrapper

**Differential suite**:
The tests that run every program of a corpus on both the interpreter and the native backend and fail on any difference in output, exit code, panic or files written.
_Avoid_: parity tests, golden tests (for this suite)

**Float**:
The number type for fractions, IEEE 754 binary64. Every result of every operation on it is a pinned result (ADR 0027). There is no implicit conversion to or from `Int`.
_Avoid_: double, real, decimal

**Canonical NaN**:
The one NaN that every `Float` operation makes. `to_bits` returns its bit pattern, so no program can see which operation produced it.
_Avoid_: NaN payload, quiet NaN (for this concept)

**Pinned result**:
A result that the spec fixes down to the bits, so it is the same on the interpreter and on every supported platform. All `Float` operations and all `std.math` functions have one; each `std.math` function is pinned in the fast tier and, where it has one, in the exact tier (ADR 0027).
_Avoid_: deterministic result, approximate result

**Instant**:
A point on the Unix timeline, in `std.time`: a count of milliseconds since 1970-01-01T00:00:00Z, from year 1 to year 9999, with no leap seconds (ADR 0043). `time.now(clock)` reads one from a `Clock`. It names no zone and no calendar.
_Avoid_: timestamp, datetime (for a point with no zone), epoch time

**Duration**:
A signed count of milliseconds between two instants, in `std.time`. A day, a week or an hour is an exact number of milliseconds. A month or a year is not a duration: it is a calendar step on a date.
_Avoid_: interval, timespan, period

**Civil time**:
A date, a time of day or a date-time as people write them on a wall clock, in the proleptic Gregorian calendar, with no zone and no offset. It names an instant only together with a zone or an offset. A civil time in a zone can be a **gap** or a **fold** (ADR 0043).
_Avoid_: local time (for the type), naive time, wall time

**Zone data**:
The IANA time zone database at one named release, compiled into the toolchain as generated Oska source and refreshed with each `oskac` release. A program never reads the host's zoneinfo. `time.zone_data_version()` names the release; a zone is exact from 1970 (ADR 0043).
_Avoid_: tzdata (for the compiled form), zoneinfo, Olson database

**Gap and fold**:
The two cases in which a civil date-time in a zone is not one instant. A gap is a local time that does not exist, because the clocks went forward. A fold is a local time that occurs twice, because the clocks went back. `std.time` returns each as an explicit result with both candidates, and never picks one (ADR 0043).
_Avoid_: ambiguous time, invalid time, DST bug

**Obfuscation pass**:
A native-backend pass, chosen with `oskac build --obfuscate`, that reshapes a compiled program's machine code to raise the cost of static analysis: encrypted string and constant literals decrypted on first use, flattened control flow, opaque predicates, junk instructions and reordered basic blocks. It never changes a program's output, exit code or panics; the differential suite runs with it on. Not built yet.
_Avoid_: packer, protector (for this concept; "stack protector" is a different, always-on mitigation)

**Embedded asset**:
A file bundled into a compiled program with `oskac build --embed` or an `[[embed]]` entry in `oska.toml`. It is read back at run time through `std.embedded.read` and an embedded asset handle, never a bare name, and `--embed-compress`, `--embed-encrypt` and `--embed-obscure` each apply to every embedded asset in a build, never to one asset alone (ADR 0060).
_Avoid_: resource (for this concept), bundled file

**Embedded asset handle**:
The typed value that `std.embedded.asset("name")` returns, once the checker has proved at check time that `"name"` names an actual embedded asset. `std.embedded.read` accepts only this handle, never a bare string, so it fails only on a decode error, never on a missing name (ADR 0060).
_Avoid_: asset reference, resource id

**Obscured asset**:
An embedded asset run through `--embed-obscure`: encryption whose key is compiled into the binary. It raises the cost of a casual scan (`strings`, a hex viewer) but gives no real confidentiality, unlike `--embed-encrypt`, whose key is supplied from outside the binary. The key and the decrypted bytes both exist in the running process, so anyone who runs the program under a debugger can recover them regardless (ADR 0060).
_Avoid_: encrypted asset (reserved for `--embed-encrypt`'s externally supplied key)

**Oska Core**:
The formal calculus that defines the typing and running of a subset of Oska. It has no generics or traits and grows one construct at a time; the core IR export refuses any program outside it. Its semantics is executable, and it is the reference that the interpreter is judged by for programs in that subset (ADR 0018).
_Avoid_: core language, kernel, mini-Oska

**Core IR**:
The versioned form of a checked program in Oska Core that Oska Core's executable semantics reads. Unlike the checked program, which is internal to the toolchain, its shape is stable, and a change to it is a new version.
_Avoid_: checked program (for this export), core AST

## Installation

**Managed install**:
An `oskac` that the installer put in place and recorded in its install receipt. Only a managed install updates or uninstalls itself; any other copy is left alone.
_Avoid_: system install, global install

**Update checker**:
The toolchain's own Oska program that fetches the signed release index and verifies releases for `oskac self check` and `oskac self update`. It is compiled when `oskac` is built and carried inside it, and it runs as a separate process holding only the network and file authority it needs.
_Avoid_: updater daemon, auto-updater

## Diagnostics

**Release check**:
`oskac check --release`: the stricter check a program must pass before it ships. Besides every ordinary error, it rejects code that is fine while working but must not ship, such as `dbg`, `todo()` and unused authority.
_Avoid_: lint, warning (Oska has neither)

**Fix applicability**:
How safe a diagnostic's fix is to apply without a person reading it: `machine` when it is certainly right, `maybe` when it is a guess at what was meant, such as the closest name to an unknown one, and `placeholders` when the program checks afterwards but code is left to write, such as `todo()` arms. It is set by the code and the situation the fix is offered in, and the code catalog records the rule.
_Avoid_: confidence, safety level

**Contract status**:
What the checker knows about one `requires` or `ensures` clause, in the JSON report of `oskac check`: `runtime-checked` (evaluated each time the function runs; the only status produced today), `proved` (shown to hold for every allowed input; reserved) or `counterexample` (an input that breaks it; reserved). A proof never removes the run-time check without an explicit flag.
_Avoid_: verification level, proof state, contract mode

**Flow path**:
The places in one function that a flagged value passes through, from where it got its trust flag, classification or secrecy to the place a rule refuses it, listed with a diagnostic.
_Avoid_: taint trace, taint path, stack trace

**Vacuous contract**:
A `requires` or `ensures` clause, or set of `requires` clauses, that promises nothing or can never hold. The release check rejects it. Decided in ADR 0085.
_Avoid_: empty contract, meaningless contract, trivial contract, contract lint

## Tooling

**Language server**:
The long-running `oskac lsp` process that editors and agents ask about Oska code over the editor protocol: errors, where a name is defined and used, and a value's type and authority.
_Avoid_: LSP (the protocol, not the server), Claude LSP server (the server is the same for every editor; Claude Code reaches it through the plugin)

**Error node**:
A place in the syntax tree that stands for source text the parser could not read, so that the text around it still parses. A tree that holds one is for tools that read broken code, such as the language server and `oskac check`; build and run refuse any program whose tree holds one, and the checker reports no type error for code inside one.
_Avoid_: partial AST, recovered node, placeholder

**Position index**:
The table the checker keeps, beside its report, of what is at each place in the source: the type, the definition a name resolves to, every use of a definition, and the authority a function holds. The language server answers hover, go to definition and find references from it.
_Avoid_: symbol table (that is what the checker builds before it), cache

**Stale answer**:
A language server answer taken from the position index of the last check that had no syntax error, given while the file does not parse and marked as out of date to the client.
_Avoid_: cached answer, fallback result

**Snapshot**:
The stored rendering of a value that a test's `t.assert_snapshot(value)` compares the value with: one file per assertion, `snapshots/<test-file>/<test-name>.snap`, committed with the tests. The test runner, never the test, reads and writes it, and `oskac test --update` writes the new and changed ones. Only this sense: a value captured with `old(...)` is a pre-state value, and a saved authority report is an authority baseline.
_Avoid_: golden file, fixture (for this concept)

**Snapshot update**:
`oskac test --update`: writing each snapshot that is missing or differs from its value instead of failing the test, and listing what was written. It never deletes a snapshot, and its result is reviewed as a diff like any other change.
_Avoid_: accepting, blessing

**Profile**:
The report of `oskac profile`: the steps and the values each function takes and makes, counted, never timed, so the same program gives the same profile on every platform. It holds names, positions and counts only. A profile never fails a build.
_Avoid_: trace, benchmark, timing

**Step profile**:
A profile of **steps** by function and call site, in exclusive steps (its own) and inclusive steps (with its callees). A step is the unit of ADR 0021.

**Value size**:
The size of a value in a profile, by one formula over its contents: 16 bytes a value, one more per byte of a text or `Bytes`, 16 more per item, field or capture. Not the allocator's bytes.
_Avoid_: heap size, allocation size

**Coverage**:
The share of a program's lines that a test run executed, counted per function, with the lines that never ran listed. It is line coverage only: whether each side of a branch ran is a different measure and has no term yet. It describes one run, not how good the tests are. A **tracefile** is the LCOV file `--coverage-lcov` writes for other tools, in the format of the `geninfo` man page.
_Avoid_: test coverage, code coverage (they suggest it grades the tests)

**Algorithm policy**:
A manifest-level list of the cryptographic algorithms a program may use, each with the date after which it warns and the date after which it fails. The default follows NIST IR 8547, and the `cnsa-2.0` profile follows CNSA 2.0. Decided in ADR 0061; built as `[crypto] policy` and checked by `oskac check`.
_Avoid_: crypto config, cipher list

**Crypto report**:
The compiler's CycloneDX CBOM of every cryptographic algorithm and parameter set that a program can reach, each with its call site, its quantum status and the policy's verdict. Like the authority report, it is an output of the compiler, not a self-assessment. Decided in ADR 0062; built as `oskac crypto`.
_Avoid_: crypto inventory, CBOM (for the report as a whole)

**Crypto baseline**:
A saved crypto report that later reports are compared with. It is committed with the program, and updating it is how a new or changed algorithm is approved. Decided in ADR 0062; built as `oskac crypto --baseline` and `--update-baseline`, and any change fails the comparison.
_Avoid_: crypto snapshot, authority baseline (a different file)

**Flaky test**:
A test that passes and fails on the same code. It is fixed at its cause: a rerun, a skip and a quarantine are not allowed, and no check reruns a failed test by itself.
_Avoid_: intermittent failure, random failure, retry

**Merge gate**:
The one required CI check that passes only when every check a change needs has passed or was correctly skipped. It is not the **Parity gate**, which is a rule about features, nor the authority gate, which refuses an unapproved widening.
_Avoid_: gate (alone), required check

## Compliance

**Self-assessment**:
A report in which the project judges itself against one outside standard, such as SLSA or ISO/IEC 5230, and cites a pinned commit or release for each claim. No third party performed or certified it.
_Avoid_: audit, certification, attestation (for this report)

**Finding**:
A gap in a self-assessment that is rated High or Medium by likelihood times impact. Only findings lower a self-assessment's determination.
_Avoid_: issue, defect, non-conformity (when the gap is rated Low)

**Observation**:
A gap rated Low, or advice where nothing is unmet, in a self-assessment. Unlike a finding, an observation does not lower the determination, even when it records an unmet requirement.
_Avoid_: minor finding, note, suggestion

**Determination**:
A self-assessment's verdict: Conforms, Partially conforms or Does not conform, given beside the standard's own measure, such as an SLSA Build level or a Scorecard score. Only findings can move it below Conforms.
_Avoid_: rating, score, grade (for the headline verdict)

**Parameter set**:
One fixed choice of sizes and security strength within a post-quantum algorithm, such as ML-KEM-768 or ML-DSA-87. A parameter set fixes the lengths of its keys, ciphertexts and signatures, and a value of one set is never accepted where another is expected. The ML-KEM and ML-DSA sets are listed in ADR 0065.
_Avoid_: key size, security level, variant (for the set itself)

**Associated length**:
A length that a trait declares, such as `const EK: Int` in `Kem`, and that each impl gives a value. Generic code reads it as `A.EK` where `A` is a type parameter bound to the trait, or as `Self.EK` inside the trait. A value may be a literal, a sum or product, or another associated length of the impl's own type parameters, so `Hybrid<A, B>` has `A.EK + B.EK`. Decided in the amendment to ADR 0071; built.
_Avoid_: const generic (for a length declared in a trait)

**Length specialization**:
The checker's pass that copies a function that depends on a length once per concrete type, with each length replaced by a literal. The interpreter and the native backends never see a length that is not a literal. Decided in the amendment to ADR 0007; built.
_Avoid_: monomorphization (outside this term)

**Policy profile**:
A named list of the algorithms and parameter sets that a program may offer or accept, in order of preference. The `default`, `cnsa-2.0` and `compat` profiles are policy profiles, and a planned opt-in `hedge` profile would be the only one to offer HQC. Not the **Profile** of `oskac profile`.
_Avoid_: cipher suite list, crypto config

**Compat profile**:
The policy profile that alone allows the smallest parameter sets, ML-KEM-512 and ML-DSA-44, for peers that offer nothing larger. A program must choose it, and the crypto report flags each use. The `default` and `cnsa-2.0` profiles reject those sets.
_Avoid_: legacy mode, weak mode
