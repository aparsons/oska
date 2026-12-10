---- MODULE StoreLogNoSnapshotCheckpoint ----
(* StoreLog with SnapCheckpoint = FALSE (in StoreLogNoSnapshotCheckpoint.cfg). It is broken on  *)
(* purpose: a snapshot that drops versions is renamed into place before the checkpoint covers it. *)
(* TLC must find RetentionBelowCheckpoint violated. The formal step fails if it does not.      *)
EXTENDS StoreLog
====
