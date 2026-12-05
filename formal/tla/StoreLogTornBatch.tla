---- MODULE StoreLogTornBatch ----
(* StoreLog with BatchAtomic = FALSE (in StoreLogTornBatch.cfg). It is broken on  *)
(* purpose: a batch is two records with no wrapper, so a crash can keep only the first. *)
(* TLC must find NoHalfBatch violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
