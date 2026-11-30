---- MODULE StoreLogCheckpointEarly ----
(* StoreLog with CheckpointAfterSync = FALSE (in StoreLogCheckpointEarly.cfg). It is broken on  *)
(* purpose: a checkpoint covers a record before its sync, so a crash leaves a store shorter than its checkpoint. *)
(* TLC must find CrashMeetsCheckpoint violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
