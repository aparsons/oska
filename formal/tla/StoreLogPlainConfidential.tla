---- MODULE StoreLogPlainConfidential ----
(* StoreLog with GuardPublic = FALSE (in StoreLogPlainConfidential.cfg). It is broken on  *)
(* purpose: a plaintext store takes a put above Public. *)
(* TLC must find PlainPublicOnly violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
