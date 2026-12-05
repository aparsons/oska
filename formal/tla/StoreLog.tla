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
EXTENDS Naturals, Sequences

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
  BatchAtomic         \* TRUE: a batch is one record; FALSE: one record a write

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
  hdr          \* the format version in the header that open read

vars == <<written, logSync, acked, base, phase, snapN, dataSynced,
          crashed, recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

Known == 1
Unknown == 2

Chunk == 2  \* records open reads at a time

Min2(a, b) == IF a < b THEN a ELSE b

\* left: how many records of the same batch still follow this one.
Rec == [lab : 0 .. MaxLabel, ok : BOOLEAN, left : 0 .. 1]
Torn == [lab |-> 0, ok |-> FALSE, left |-> 0]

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

Running == ~crashed /\ ~tampered

Put(l) ==
  /\ Running
  /\ Len(written) < MaxWrites
  /\ written' = Append(written, [lab |-> l, ok |-> TRUE, left |-> 0])
  /\ UNCHANGED <<logSync, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

\* A batch of two writes: one append. With BatchAtomic it is one record,
\* which a crash tears whole or keeps whole; without, two records.
PutBatch(l) ==
  /\ Running
  /\ IF BatchAtomic
       THEN /\ Len(written) < MaxWrites
            /\ written' = Append(written, [lab |-> l, ok |-> TRUE, left |-> 0])
       ELSE /\ Len(written) + 2 <= MaxWrites
            /\ written' = Append(Append(written, [lab |-> l, ok |-> TRUE, left |-> 1]),
                                  [lab |-> l, ok |-> TRUE, left |-> 0])
  /\ UNCHANGED <<logSync, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

\* Sign the sequence and keep it outside the directory. It covers only
\* records a sync made durable (CheckpointAfterSync); without that rule the
\* checkpoint can name a record a crash then loses.
WriteCheckpoint ==
  /\ Running
  /\ cpSeq < IF CheckpointAfterSync THEN logSync ELSE Len(written)
  /\ cpSeq' = IF CheckpointAfterSync THEN logSync ELSE Len(written)
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapWritten, snapDurable, closed,
                 tampered, refused, hdr>>

Sync ==
  /\ Running
  /\ logSync < Len(written)
  /\ logSync' = Len(written)
  /\ UNCHANGED <<written, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

Ack ==
  /\ Running
  /\ acked < IF AckAfterSync THEN logSync ELSE Len(written)
  /\ acked' = acked + 1
  /\ UNCHANGED <<written, logSync, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

SnapTmp ==
  /\ Running
  /\ phase = "none"
  /\ logSync > 0
  /\ phase' = "tmp"
  /\ snapN' = logSync
  /\ snapWritten' = 0
  /\ snapDurable' = 0
  /\ UNCHANGED <<written, logSync, acked, base, dataSynced, crashed,
                 recovered, closed, cpSeq, tampered, refused, hdr>>

\* The writer appends the next line of the snapshot to the temporary file.
SnapLine ==
  /\ Running
  /\ phase = "tmp"
  /\ snapWritten < snapN
  /\ snapWritten' = snapWritten + 1
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, recovered, snapDurable, closed, cpSeq, tampered, refused, hdr>>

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
                 recovered, snapWritten, closed, cpSeq, tampered, refused, hdr>>

Rename ==
  /\ Running
  /\ phase = "tmp"
  /\ snapWritten = snapN
  /\ dataSynced \/ ~SyncSnapshotFirst
  /\ phase' = "renamed"
  /\ UNCHANGED <<written, logSync, acked, base, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

SyncDir ==
  /\ Running
  /\ phase = "renamed"
  /\ phase' = "durable"
  /\ UNCHANGED <<written, logSync, acked, base, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

Truncate ==
  /\ Running
  /\ phase = "durable"
  /\ phase' = "truncated"
  /\ base' = snapN
  /\ UNCHANGED <<written, logSync, acked, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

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
                   ELSE IF intact THEN SubSeq(written, 1, snapN)
                   ELSE IF VerifyChecksum THEN <<>>
                   ELSE [i \in 1 .. snapN |-> Torn]
       IN recovered' = ChunkScan(snap, base + 1, k, torn)
  /\ crashed' = TRUE
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 snapWritten, snapDurable, closed, cpSeq, tampered, refused, hdr>>

\* Seal the active segment: sync it, so every record so far is in a closed,
\* durable segment, and the next record starts a new file.
CloseSegment ==
  /\ Running
  /\ closed < Len(written)
  /\ logSync' = Len(written)
  /\ closed' = Len(written)
  /\ UNCHANGED <<written, acked, base, phase, snapN, dataSynced, crashed,
                 recovered, snapWritten, snapDurable, cpSeq, tampered, refused, hdr>>

\* The attacker's open: the directory holds the first k records of the
\* chain (a cut log, or an older copy put back), and a header version v.
\* Open refuses it when it is shorter than the checkpoint, or the version is
\* unknown, each only if the check is on.
Tamper ==
  /\ Running
  /\ \E k \in 0 .. Len(written), v \in {Known, Unknown} :
       LET no == (CheckCheckpoint /\ k < cpSeq) \/ (CheckVersion /\ v = Unknown)
       IN /\ refused' = no
          /\ recovered' = IF no THEN <<>> ELSE SubSeq(written, 1, k)
          /\ hdr' = v
  /\ tampered' = TRUE
  /\ UNCHANGED <<written, logSync, acked, base, phase, snapN, dataSynced,
                 crashed, cpSeq, snapWritten, snapDurable, closed>>

Done == (crashed \/ tampered) /\ UNCHANGED vars

Next ==
  \/ \E l \in 0 .. MaxLabel : Put(l) \/ PutBatch(l)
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
    /\ \A i \in 1 .. acked : recovered[i] = written[i]

\* What open finds is the first records of what was written, unchanged.
RecoveryIsPrefix ==
  crashed =>
    /\ Len(recovered) <= Len(written)
    /\ \A i \in 1 .. Len(recovered) : recovered[i] = written[i]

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
\* checkpoint, unchanged: a cut log or an older copy was refused.
NoSilentRollback ==
  (tampered /\ ~refused) =>
    /\ Len(recovered) >= cpSeq
    /\ \A i \in 1 .. cpSeq : recovered[i] = written[i]

\* A write that was acknowledged and lies at or below the checkpoint is in a
\* store that opens after a crash or after an attacker's change that open
\* did not refuse: the write is never lost below the checkpoint.
AckedBelowCheckpoint ==
  (crashed \/ (tampered /\ ~refused)) =>
    \A i \in 1 .. Min2(Min2(acked, cpSeq), Len(recovered)) :
      recovered[i] = written[i]

\* A store whose header holds a version open does not know is refused.
KnownVersionOnly ==
  (tampered /\ ~refused) => hdr = Known

\* A crash never leaves half a batch: the last record open takes does not
\* promise another record of its batch.
NoHalfBatch ==
  crashed =>
    (Len(recovered) = 0 \/ recovered[Len(recovered)].left = 0)

=============================================================================
