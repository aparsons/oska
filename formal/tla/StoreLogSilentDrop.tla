---- MODULE StoreLogSilentDrop ----
(* StoreLog with DropOnlyExplicit = FALSE (in StoreLogSilentDrop.cfg). It is broken on purpose: a snapshot drops its last record with no retention, redaction or erasure. *)
(* TLC must find AckedSurvive violated. The formal step fails if it does not. *)
EXTENDS StoreLog
====
