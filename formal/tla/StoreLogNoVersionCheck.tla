---- MODULE StoreLogNoVersionCheck ----
(* StoreLog with CheckVersion = FALSE (in StoreLogNoVersionCheck.cfg). It is broken on  *)
(* purpose: open accepts a header version it does not know. *)
(* TLC must find KnownVersionOnly violated. The formal step fails if it does not.       *)
EXTENDS StoreLog
=============================================================================
