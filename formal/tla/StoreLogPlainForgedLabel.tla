---- MODULE StoreLogPlainForgedLabel ----
(* StoreLog with CheckPlainLabel = FALSE (in StoreLogPlainForgedLabel.cfg). It is broken on  *)
(* purpose: open accepts a raised label in a plaintext file. *)
(* TLC must find PlainPublicOnly violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
