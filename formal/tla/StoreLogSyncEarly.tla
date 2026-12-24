---- MODULE StoreLogSyncEarly ----
(* StoreLog with SyncAfterLines = FALSE (in StoreLogSyncEarly.cfg). It is broken on  *)
(* purpose: the snapshot's data is synced before its last lines are written, so the rename and the drop of the log's front rest on a file that is not whole. *)
(* TLC must find TruncateOnlyAfterWholeSnapshot violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
