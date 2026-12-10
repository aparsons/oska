---- MODULE StoreLogSnapshotRollback ----
(* StoreLog with SnapCheckpoint = FALSE (in StoreLogSnapshotRollback.cfg). It is broken on purpose: a snapshot is renamed before the checkpoint covers it, so an attacker puts back an older copy that open accepts. *)
(* TLC must find NoSilentRollback violated. The formal step fails if it does not. *)
EXTENDS StoreLog
====
