---- MODULE StoreLogNoCheckpointCheck ----
(* StoreLog with CheckCheckpoint = FALSE (in StoreLogNoCheckpointCheck.cfg). It is broken on  *)
(* purpose: open does not compare the store with its checkpoint, so a cut log or an older copy opens. *)
(* TLC must find NoSilentRollback violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
