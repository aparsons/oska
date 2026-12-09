---- MODULE StoreLogEraseKeepsKey ----
(* StoreLog with EraseDropsKey = FALSE (in StoreLogEraseKeepsKey.cfg). It is broken on purpose: erasure leaves the keyring entry's key and the capability's copy. *)
(* TLC must find ErasedKeyGone violated. The formal step fails if it does not. *)
EXTENDS StoreLog
====
