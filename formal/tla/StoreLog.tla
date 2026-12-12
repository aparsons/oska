------------------------------ MODULE StoreLog ------------------------------
(* The crash model of `std.store` (ADR 0040, spec #842): an append-only,  *)
(* hash-chained log, a snapshot that lets the log's front be dropped, and *)
(* a crash that loses what no sync made durable. store-log.md beside it   *)
(* is the design this model checks and the file operations it fixes.      *)
(*                                                                         *)
(* Records are numbered from 1 and never change. The writer:               *)
(*  - Put: appends a record with a label to the log file (in the cache).   *)
(*  - Sync: makes every record appended so far durable.                    *)
(*  - Ack: tells the caller a write is done. It is allowed only for a      *)
(*    record that Sync made durable (AckAfterSync).                        *)
(*  - Snapshot, in order: write a temporary file with the first logSync    *)
(*    records (SnapTmp), sync its data (SyncSnap), rename it to the        *)
(*    snapshot's name (Rename), sync the directory so the rename is        *)
(*    durable (SyncDir), and only then drop those records from the log     *)
(*    file (Truncate). SyncSnapshotFirst makes Rename wait for SyncSnap.   *)
(* A crash at any step keeps, of the log file, the durable records and any *)
(* of the records after them, and the last of those may be torn. A rename  *)
(* that no directory sync has made durable may or may not have happened.   *)
(* A snapshot whose data no sync made durable may be torn. Then the store  *)
(* opens: it takes the snapshot if its checksum holds (VerifyChecksum),    *)
(* then reads the log as far as each record's checksum and its place in    *)
(* the chain hold. A torn record has no valid checksum.                    *)
(*                                                                         *)
(* The checkpoint (ADR 0053, spec #1044): WriteCheckpoint signs the        *)
(* durable sequence and keeps it outside the store directory, so a crash  *)
(* and an attacker on the directory cannot change it. Open checks it       *)
(* (CheckCheckpoint): a store with fewer records than the checkpoint is    *)
(* refused. Tamper is that attacker: it puts back an older copy of the     *)
(* directory, or cuts the log at a record boundary (both leave a valid     *)
(* chain of the first k records), and may write an unknown format version  *)
(* in the header (CheckVersion: open refuses it). A record's hash chain    *)
(* makes a fork differ at its sequence; the model reads a record's         *)
(* identity as its hash, so a copy that is not a prefix is not modelled.   *)
(* A batch is one append: with BatchAtomic it is one chain record, torn   *)
(* whole or not at all; without it, two records, and a crash may keep      *)
(* only the first (NoHalfBatch).                                           *)
(*                                                                         *)
(* History (ADR 0056, ADR 0057, spec #1073): a record has a key, 0 or 1;  *)
(* the revision of a key is the sequence of its last record. Key 1 holds   *)
(* the records of one subject, sealed under a subject key that the keyring *)
(* wraps. A snapshot may drop superseded versions of a key (retention: it  *)
(* keeps all, or only the current one; a held subject is exempt). A        *)
(* dropped, redacted or erased record keeps its place, key and label, so   *)
(* the chain and every revision verify, and reads as gone. The checkpoint  *)
(* is written first at a snapshot (SnapCheckpoint): the snapshot is only   *)
(* renamed into place once the checkpoint covers it, so every dropped      *)
(* version lies at or below the checkpoint. Hold, Redact and Erase wait    *)
(* for a snapshot in progress (the writer's lock). Erase destroys the      *)
(* keyring entry's key and the erasure capability's copy of it.            *)
(*                                                                         *)
(* The store mode (ADR 0055, spec #1072) is fixed at create: "sealed" or   *)
(* "plain" (Authenticated differs from Plain only by a keyed tag, which    *)
(* the engine tests cover; for what a record may be it is the same line).  *)
(* A plaintext store holds only Public records: with GuardPublic a put of  *)
(* a higher label writes nothing (MayPut). The file is in the clear, so    *)
(* Tamper may edit a record's label; open reads a label above Public in a  *)
(* plaintext store as corrupt (CheckPlainLabel). PlainPublicOnly is the    *)
(* invariant. The history actions are independent of the mode: a record's  *)
(* label is its own, whatever happens to its body.                         *)
(*                                                                         *)
(* The model assumes dropping the log's front is atomic and durable (the   *)
(* log is a sequence of files and the old one is removed with a directory  *)
(* sync); store-log.md says so. Tampering with a file is not modelled: the *)
(* attack tests of the engine cover it.                                    *)
(*                                                                         *)
(* Spec #1045 adds three things, each additive:                            *)
(*  - The snapshot is written as many lines. SnapLine writes the next      *)
(*    line to the temporary file; the file is complete when snapWritten    *)
(*    reaches snapN. SyncSnap makes the lines written so far durable. With *)
(*    SyncAfterLines it waits for the last line (the engine writes the     *)
(*    whole file, then syncs once).                                        *)
(*  - Open reads the log in chunks (Chunk records at a time) and carries   *)
(*    the chain across chunk boundaries. A chunk that ends early ends the  *)
(*    read. ChunkScan is Scan in pieces; the invariants prove it finds     *)
(*    what a whole read would.                                             *)
(*  - The log is a sequence of segments. CloseSegment seals the active     *)
(*    one: it syncs it, then the next record starts a new file. A closed   *)
(*    segment is durable (ClosedSegmentsDurable).                          *)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
  MaxWrites,          \* the most records one run writes
  MaxLabel,           \* labels are 0 .. MaxLabel
  AckAfterSync,       \* TRUE: a write is acknowledged only after Sync
  SyncSnapshotFirst,  \* TRUE: the snapshot's data is synced before Rename
  SyncAfterLines,     \* TRUE: SyncSnap waits until every line is written
  VerifyChecksum,     \* TRUE: open refuses a record or snapshot that is torn
  CheckCheckpoint,    \* TRUE: open refuses a store shorter than its checkpoint
  CheckpointAfterSync,\* TRUE: a checkpoint covers only records Sync made durable
  CheckVersion,       \* TRUE: open refuses a format version it does not know
  BatchAtomic,        \* TRUE: a batch is one record; FALSE: one record a write
  SnapCheckpoint,     \* TRUE: a snapshot is renamed only after the checkpoint covers it
  EraseDropsKey,      \* TRUE: erasure destroys the keyring entry's key and the capability's copy
  DropOnlyExplicit,   \* TRUE: a snapshot drops only the versions that retention chose
  GuardPublic,        \* TRUE: a plaintext store refuses a put above Public
  CheckPlainLabel     \* TRUE: open reads a plaintext record above Public as corrupt

VARIABLES
  written,     \* every record written, in order; the first logSync are durable
  logSync,     \* records durable in the log file
  acked,       \* writes acknowledged to the caller
  base,        \* records dropped from the front of the log file
  phase,       \* snapshot: "none", "tmp", "renamed", "durable", "truncated"
  snapN,       \* records the snapshot covers
  dataSynced,  \* the snapshot's data is durable
  crashed,     \* the machine crashed and the store opened again
  recovered,   \* the records open found
  snapWritten, \* lines written to the temporary snapshot file
  snapDurable, \* lines of it that a sync made durable
  closed,      \* records in closed segments (the active segment follows)
  cpSeq,       \* the sequence of the latest signed checkpoint
  tampered,    \* an attacker changed the directory and the store opened
  refused,     \* open refused the store
  hdr,         \* the format version in the header that open read
  ring,        \* the subject's keyring entry: "none", "active", "held", "erased"
  ringKey,     \* the keyring holds the subject's wrapped key
  capKey,      \* the erasure capability still holds its state for the subject
  snapDrop,    \* the versions the snapshot being written drops (retention)
  dropped,     \* versions a renamed snapshot dropped
  redacted,    \* versions that a redaction replaced with their body hash
  erased,      \* versions of the subject whose key an erasure destroyed
  mode         \* the store mode, fixed at create: "sealed" or "plain"

vars == <<written, logSync, acked, base, phase, snapN, dataSynced,
          crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
          ring, ringKey, capKey, snapDrop, dropped, redacted, erased, mode>>

\* The history variables and the mode, for the actions that leave them alone.
hist == <<ring, ringKey, capKey, snapDrop, dropped, redacted, erased, mode>>

Public == 0
Known == 1
Unknown == 2

Chunk == 2  \* records open reads at a time

Min2(a, b) == IF a < b THEN a ELSE b

\* left: how many records of the same batch still follow this one.
\* key: 0 or 1 (the subject's); gone: the body was dropped, redacted or erased.
Rec == [lab : 0 .. MaxLabel, ok : BOOLEAN, left : 0 .. 1, key : 0 .. 1, gone : BOOLEAN]
Torn == [lab |-> 0, ok |-> FALSE, left |-> 0, key |-> 0, gone |-> FALSE]
Gone(r) == [r EXCEPT !.gone = TRUE]
New(l, k, left) == [lab |-> l, ok |-> TRUE, left |-> left, key |-> k, gone |-> FALSE]

\* The highest sequence of a key in the first n records of a sequence of records.
Rev(r, n, k) ==
  LET S == {i \in 1 .. n : r[i].key = k}
  IN IF S = {} THEN 0 ELSE CHOOSE m \in S : \A j \in S : j <= m

\* A write that retention, a redaction or an erasure really removed: each
\* action puts its versions in a marker set when it runs.
Lost(i) == i \in dropped \/ i \in redacted \/ i \in erased

\* What open found at sequence i is what was written, or, for a record that
\* was explicitly removed, the same record with its body gone.
Same(r, i) == r[i] = written[i] \/ (Lost(i) /\ r[i] = Gone(written[i]))

\* Retention that keeps the last `keep` versions of each key among the first n
\* records drops the older ones, except the held subject's. The current
\* version of a key is never dropped. keep = 1 keeps only the current one (the
\* default of ADR 0056); keep = MaxWrites keeps everything.
Superseded(n, keep) ==
  {i \in 1 .. n :
     /\ Cardinality({j \in i + 1 .. n : written[j].key = written[i].key}) >= keep
     /\ ~(written[i].key = 1 /\ ring = "held")}

\* What a snapshot that is renamed (or later) already promises: open must not
\* take a store shorter than the snapshot, because the checkpoint covers it.
SnapFloor == IF phase \in {"renamed", "durable", "truncated"} THEN snapN ELSE 0
Floor == IF cpSeq > SnapFloor THEN cpSeq ELSE SnapFloor

TypeOK ==
  /\ written \in Seq(Rec)
  /\ Len(written) <= MaxWrites
  /\ \A i \in 1 .. Len(written) : written[i].ok
  /\ logSync \in 0 .. Len(written)
  /\ acked \in 0 .. Len(written)
  /\ base \in 0 .. logSync
  /\ phase \in {"none", "tmp", "renamed", "durable", "truncated"}
  /\ snapN \in 0 .. logSync
  /\ dataSynced \in BOOLEAN
  /\ crashed \in BOOLEAN
  /\ recovered \in Seq(Rec)
  /\ snapWritten \in 0 .. snapN
  /\ snapDurable \in 0 .. snapWritten
  /\ closed \in 0 .. Len(written)
  /\ cpSeq \in 0 .. Len(written)
  /\ tampered \in BOOLEAN
  /\ refused \in BOOLEAN
  /\ hdr \in {Known, Unknown}
  /\ ring \in {"none", "active", "held", "erased"}
  /\ ringKey \in BOOLEAN
  /\ capKey \in BOOLEAN
  /\ snapDrop \subseteq 1 .. MaxWrites
  /\ dropped \subseteq 1 .. MaxWrites
  /\ redacted \subseteq 1 .. MaxWrites
  /\ erased \subseteq 1 .. MaxWrites
  /\ mode \in {"sealed", "plain"}

Init ==
  /\ written = <<>>
  /\ logSync = 0
  /\ acked = 0
  /\ base = 0
  /\ phase = "none"
  /\ snapN = 0
  /\ dataSynced = FALSE
  /\ crashed = FALSE
  /\ recovered = <<>>
  /\ snapWritten = 0
  /\ snapDurable = 0
  /\ closed = 0
  /\ cpSeq = 0
  /\ tampered = FALSE
  /\ refused = FALSE
  /\ hdr = Known
  /\ ring = "none"
  /\ ringKey = FALSE
  /\ capKey = FALSE
  /\ snapDrop = {}
  /\ dropped = {}
  /\ redacted = {}
  /\ erased = {}
  /\ mode \in {"sealed", "plain"}

Running == ~crashed /\ ~tampered

\* A write to key 1 names the subject, whose keyring entry must be there and
\* not erased.
Writable(k) == k = 0 \/ ring \in {"active", "held"}

\* A plaintext store takes only Public records (ADR 0055): with GuardPublic a
\* put of a higher label is a typed error and writes nothing.
MayPut(l) == mode = "sealed" \/ l = Public \/ ~GuardPublic

Put(l, k) ==
  /\ Running
  /\ Writable(k)
  /\ MayPut(l)
  /\ Len(written) < MaxWrites
  /\ written' = Append(written, New(l, k, 0))
  /\ UNCHANGED <<logSync, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

\* A batch of two writes: one append. With BatchAtomic it is one record,
\* which a crash tears whole or keeps whole; without, two records.
PutBatch(l, k) ==
  /\ Running
  /\ Writable(k)
  /\ MayPut(l)
  /\ IF BatchAtomic
       THEN /\ Len(written) < MaxWrites
            /\ written' = Append(written, New(l, k, 0))
       ELSE /\ Len(written) + 2 <= MaxWrites
            /\ written' = Append(Append(written, New(l, k, 1)), New(l, k, 0))
  /\ UNCHANGED <<logSync, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

\* Sign the sequence and keep it outside the directory. It covers only
\* records a sync made durable (CheckpointAfterSync); without that rule the
\* checkpoint can name a record a crash then loses.
WriteCheckpoint ==
  /\ Running
  /\ cpSeq < IF CheckpointAfterSync THEN logSync ELSE Len(written)
  /\ cpSeq' = IF CheckpointAfterSync THEN logSync ELSE Len(written)
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed, tampered, refused, hdr, hist>>

Sync ==
  /\ Running
  /\ logSync < Len(written)
  /\ logSync' = Len(written)
  /\ UNCHANGED <<written, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

Ack ==
  /\ Running
  /\ acked < IF AckAfterSync THEN logSync ELSE Len(written)
  /\ acked' = acked + 1
  /\ UNCHANGED <<written, logSync, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

SnapTmp ==
  /\ Running
  /\ phase = "none"
  /\ logSync > 0
  /\ phase' = "tmp"
  /\ snapN' = logSync
  /\ snapWritten' = 0
  /\ snapDurable' = 0
  /\ \E keep \in 1 .. MaxWrites : snapDrop' = Superseded(logSync, keep)
  /\ UNCHANGED <<written, logSync, acked, base, dataSynced, crashed,
                 recovered, closed, cpSeq, tampered, refused, hdr,
                 ring, ringKey, capKey, dropped, redacted, erased, mode>>

\* The writer appends the next line of the snapshot to the temporary file.
SnapLine ==
  /\ Running
  /\ phase = "tmp"
  /\ snapWritten < snapN
  /\ snapWritten' = snapWritten + 1
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

\* A sync makes the lines written so far durable. With SyncAfterLines it
\* waits for the last line; without it, it may come early and leave later
\* lines unsynced (the step the writer must not drop).
SyncSnap ==
  /\ Running
  /\ phase \in {"tmp", "renamed", "durable", "truncated"}
  /\ snapDurable < snapWritten
  /\ snapWritten = snapN \/ ~SyncAfterLines
  /\ dataSynced' = TRUE
  /\ snapDurable' = snapWritten
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, crashed,
                 recovered, snapWritten, closed, cpSeq, tampered, refused, hdr, hist>>

Rename ==
  /\ Running
  /\ phase = "tmp"
  /\ snapWritten = snapN
  /\ dataSynced \/ ~SyncSnapshotFirst
  /\ cpSeq >= snapN \/ ~SnapCheckpoint
  /\ phase' = "renamed"
  /\ dropped' = dropped \union snapDrop
  /\ UNCHANGED <<written, logSync, acked, base, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
                 ring, ringKey, capKey, snapDrop, redacted, erased, mode>>

SyncDir ==
  /\ Running
  /\ phase = "renamed"
  /\ phase' = "durable"
  /\ UNCHANGED <<written, logSync, acked, base, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

Truncate ==
  /\ Running
  /\ phase = "durable"
  /\ phase' = "truncated"
  /\ base' = snapN
  /\ UNCHANGED <<written, logSync, acked, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

\* What open finds. snap is the snapshot's records (empty when it is absent
\* or refused). It reads the log file's records base+1 .. k, the next one
\* only when it continues the chain and, with VerifyChecksum, is not torn.
RECURSIVE Scan(_, _, _, _, _)
Scan(rec, i, e, k, torn) ==
  IF i > e THEN rec
  ELSE LET d == IF torn /\ i = k /\ k > logSync THEN Torn ELSE written[i]
       IN IF i <= Len(rec) THEN Scan(rec, i + 1, e, k, torn)
          ELSE IF i = Len(rec) + 1 /\ (d.ok \/ ~VerifyChecksum)
               THEN Scan(Append(rec, d), i + 1, e, k, torn)
               ELSE rec

\* The same read in chunks of Chunk records: the chain is carried from one
\* chunk to the next, and a chunk that ends before its last record (a torn or
\* broken one) ends the read.
RECURSIVE ChunkScan(_, _, _, _)
ChunkScan(rec, i, k, torn) ==
  IF i > k THEN rec
  ELSE LET e == Min2(i + Chunk - 1, k)
           r == Scan(rec, i, e, k, torn)
       IN IF Len(r) < e THEN r ELSE ChunkScan(r, e + 1, k, torn)

\* Which snapshot a crash leaves under the snapshot's name.
NewSnapshotVisible ==
  IF phase \in {"durable", "truncated"} THEN {TRUE}
  ELSE IF phase = "renamed" THEN BOOLEAN
  ELSE {FALSE}

SnapshotIntact == IF snapDurable = snapN THEN {TRUE} ELSE BOOLEAN

Crash ==
  /\ Running
  /\ \E k \in logSync .. Len(written), torn \in BOOLEAN,
        useNew \in NewSnapshotVisible, intact \in SnapshotIntact :
       LET snap == IF ~useNew THEN <<>>
                   ELSE IF intact
                        THEN [i \in 1 .. snapN |->
                                IF i \in snapDrop \/ (~DropOnlyExplicit /\ i = snapN)
                                THEN Gone(written[i]) ELSE written[i]]
                   ELSE IF VerifyChecksum THEN <<>>
                   ELSE [i \in 1 .. snapN |-> Torn]
       IN recovered' = ChunkScan(snap, base + 1, k, torn)
  /\ crashed' = TRUE
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr, hist>>

\* Seal the active segment: sync it, so every record so far is in a closed,
\* durable segment, and the next record starts a new file.
CloseSegment ==
  /\ Running
  /\ closed < Len(written)
  /\ logSync' = Len(written)
  /\ closed' = Len(written)
  /\ UNCHANGED <<written, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, cpSeq, tampered, refused, hdr, hist>>

\* The attacker's open: the directory holds the first k records of the
\* chain (a cut log, or an older copy put back), and a header version v.
\* In a plaintext store the attacker may also edit the label of record j
\* (j = 0: none) to l, since the line is in the clear. Open refuses it when it
\* is shorter than the checkpoint, the version is unknown, or a plaintext
\* record names a label above Public, each only if the check is on.
Tamper ==
  /\ Running
  /\ \E k \in 0 .. Len(written), v \in {Known, Unknown}, older \in BOOLEAN :
     \E j \in 0 .. k, l \in 0 .. MaxLabel :
       LET \* in a plaintext store the line is in the clear, so the attacker may
           \* also edit the label of record j (j = 0: none) to l
           forge == mode = "plain" /\ j > 0
           no == (CheckCheckpoint /\ k < cpSeq) \/ (CheckVersion /\ v = Unknown)
                 \/ (CheckPlainLabel /\ forge /\ l > Public)
           \* an older copy may predate the snapshot's drops
           view == [i \in 1 .. k |->
                      IF i \in dropped /\ ~older THEN Gone(written[i]) ELSE written[i]]
       IN /\ (forge \/ (j = 0 /\ l = Public))
          /\ refused' = no
          /\ recovered' = IF no THEN <<>>
                           ELSE IF forge THEN [view EXCEPT ![j].lab = l]
                           ELSE view
          /\ hdr' = v
  /\ tampered' = TRUE
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, cpSeq, snapWritten, snapDurable, closed, hist>>

\* The writer's lock: no change of the keyring or redaction while a snapshot
\* is between its first write and its truncation.
Idle == phase \in {"none", "truncated"}

\* The subject's first record needs its key: a random key, wrapped, held by
\* the keyring and the erasure capability.
\* Subjects need a sealed store (S0020): a key's wrap needs the seal.
AddSubject ==
  /\ Running /\ Idle
  /\ mode = "sealed"
  /\ ring = "none"
  /\ ring' = "active" /\ ringKey' = TRUE /\ capKey' = TRUE
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
                 snapDrop, dropped, redacted, erased, mode>>

\* Legal hold: exempts the subject from retention, erasure and redaction.
Hold ==
  /\ Running /\ Idle
  /\ ring = "active"
  /\ ring' = "held"
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
                 ringKey, capKey, snapDrop, dropped, redacted, erased, mode>>

Release ==
  /\ Running /\ Idle
  /\ ring = "held"
  /\ ring' = "active"
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
                 ringKey, capKey, snapDrop, dropped, redacted, erased, mode>>

\* Erasure (ADR 0057): the keyring entry is erased and its wrapped key
\* removed, and the erasure capability drops its own copy; the model takes the
\* steps as one (a crash between them leaves the key unreadable all the same).
\* A held subject is refused: the guard needs "active". Every version of the
\* subject is then explicitly lost.
Erase ==
  /\ Running /\ Idle
  /\ ring = "active"
  /\ ring' = "erased"
  /\ ringKey' = ringKey /\ ~EraseDropsKey
  /\ capKey' = capKey /\ ~EraseDropsKey
  /\ erased' = {i \in 1 .. Len(written) : written[i].key = 1}
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
                 snapDrop, dropped, redacted, mode>>

\* Redaction of one durable version replaces its body with its body hash. It
\* needs the erasure capability (ADR 0057). The model keeps no state for the
\* capability itself, only for its copy of a subject's key, so the action is
\* that of a program that holds it; the checker enforces who may call it.
\* It spares a held subject.
Redact(i) ==
  /\ Running /\ Idle
  /\ i \in 1 .. logSync
  /\ ~(written[i].key = 1 /\ ring = "held")
  /\ redacted' = redacted \union {i}
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr,
                 ring, ringKey, capKey, snapDrop, dropped, erased, mode>>

Done == (crashed \/ tampered) /\ UNCHANGED vars

Next ==
  \/ \E l \in 0 .. MaxLabel, k \in 0 .. 1 : Put(l, k) \/ PutBatch(l, k)
  \/ AddSubject \/ Hold \/ Release \/ Erase
  \/ \E i \in 1 .. MaxWrites : Redact(i)
  \/ WriteCheckpoint
  \/ Sync \/ Ack \/ SnapTmp \/ SnapLine \/ SyncSnap \/ Rename \/ SyncDir \/ Truncate
  \/ CloseSegment
  \/ Crash \/ Tamper
  \/ Done

Spec == Init /\ [][Next]_vars

\* A write that was acknowledged is in what open finds.
AckedSurvive ==
  crashed =>
    /\ Len(recovered) >= acked
    /\ \A i \in 1 .. acked : Same(recovered, i)

\* What open finds is the first records of what was written, unchanged except
\* for a version that retention, redaction or erasure removed.
RecoveryIsPrefix ==
  crashed =>
    /\ Len(recovered) <= Len(written)
    /\ \A i \in 1 .. Len(recovered) : Same(recovered, i)

\* Every record that open takes has a valid checksum and chain link.
ChainValid ==
  crashed => \A i \in 1 .. Len(recovered) : recovered[i].ok

\* No record comes back with a lower label than it was written with.
NoLabelDowngrade ==
  crashed =>
    \A i \in 1 .. Min2(Len(recovered), Len(written)) :
      recovered[i].lab >= written[i].lab

\* The log's front is dropped only when a durable, intact snapshot covers it.
TruncateOnlyAfterDurableSnapshot ==
  base > 0 => (phase = "truncated" /\ dataSynced /\ base <= snapN)

\* The log's front is dropped only when every line of the snapshot is durable.
TruncateOnlyAfterWholeSnapshot ==
  base > 0 => snapDurable = snapN

\* A closed segment is durable: no record in one is lost to a crash.
ClosedSegmentsDurable == closed <= logSync

\* A crash never leaves a store shorter than its checkpoint, so open never
\* refuses a store that only crashed.
CrashMeetsCheckpoint ==
  crashed => Len(recovered) >= cpSeq

\* An opened store that an attacker changed has every record up to the
\* checkpoint, and up to a snapshot that was renamed into place, unchanged: a
\* cut log or an older copy was refused. The checkpoint written first at the
\* snapshot is what makes the second part hold.
NoSilentRollback ==
  (tampered /\ ~refused) =>
    /\ Len(recovered) >= Floor
    /\ \A i \in 1 .. Floor : Same(recovered, i)

\* A write that was acknowledged and lies at or below the checkpoint (or the
\* renamed snapshot) is in a
\* store that opens after a crash or after an attacker's change that open
\* did not refuse: the write is never lost below the checkpoint.
AckedBelowCheckpoint ==
  (crashed \/ (tampered /\ ~refused)) =>
    /\ Len(recovered) >= Min2(acked, Floor)
    /\ \A i \in 1 .. Min2(Min2(acked, Floor), Len(recovered)) :
         Same(recovered, i)

\* A store whose header holds a version open does not know is refused.
KnownVersionOnly ==
  (tampered /\ ~refused) => hdr = Known

\* A crash never leaves half a batch: the last record open takes does not
\* promise another record of its batch.
NoHalfBatch ==
  crashed =>
    (Len(recovered) = 0 \/ recovered[Len(recovered)].left = 0)

\* A plaintext store never holds a record above Public, written or opened.
PlainPublicOnly ==
  mode = "plain" =>
    /\ \A i \in 1 .. Len(written) : written[i].lab = Public
    /\ ((crashed \/ (tampered /\ ~refused)) =>
         \A i \in 1 .. Len(recovered) : recovered[i].lab = Public)

\* A revision is never lost: the last sequence of each key among the
\* acknowledged writes is still the key's revision after open (a removed
\* version keeps its place and key).
RevisionsKept ==
  (crashed \/ (tampered /\ ~refused)) =>
    \A k \in 0 .. 1 :
      Rev(recovered, Min2(acked, Len(recovered)), k) = Rev(written, Min2(acked, Len(recovered)), k)

\* A version that a snapshot dropped lies at or below the checkpoint, which was
\* written first, so open can check the snapshot against it and the chain.
RetentionBelowCheckpoint == \A i \in dropped : i <= cpSeq

\* An erased subject's wrapped key is in neither the keyring nor the erasure
\* capability's state, so a copy of the directory holds no way to read it.
ErasedKeyGone == ring = "erased" => (~ringKey /\ ~capKey)

\* A held subject is never erased, and a snapshot in progress never drops
\* its versions.
HeldKept ==
  ring = "held" =>
    /\ ringKey /\ capKey
    /\ phase \in {"tmp", "renamed", "durable"} => \A i \in snapDrop : written[i].key = 0

=============================================================================
