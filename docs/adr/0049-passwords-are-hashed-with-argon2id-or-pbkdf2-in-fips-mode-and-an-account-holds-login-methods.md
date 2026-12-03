# Passwords are hashed with Argon2id, or PBKDF2-HMAC-SHA256 in FIPS mode, and an account holds a list of login methods

- **Status:** Proposed (2026-12-03), for spec #1015 (#1017). Needs a human merge. ADR 0050 (passkeys) and ADR 0051 (OpenID Connect) are reserved for the follow-on specs that reuse this identity model.

## Decision

1. **`std.password` hashes with Argon2id by default.** The default parameters follow RFC 9106 and OWASP guidance within the interpreter's memory and step budget ([ADR 0021](0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)); the ticket that builds it records the values.
2. **When FIPS mode is on (#569), it hashes with PBKDF2-HMAC-SHA256** (RFC 8018, [NIST SP 800-132](https://csrc.nist.gov/pubs/sp/800/132/final)). PBKDF2 is built on the existing `std.hmac` and `std.sha2`. Argon2id is not an approved algorithm, so the FIPS algorithm inventory marks it as not approved and the checker refuses a call to it in the mode with a stable error that names PBKDF2 as the alternative. The mode chooses the algorithm for new hashes; it never silently falls back.
3. **Every stored hash is a self-describing string** that carries its algorithm tag, its parameters, its salt and its digest, so `verify` reads everything it needs from the string. An old hash still verifies after a parameter change, and `needs_rehash` says whether a stored hash uses an older algorithm or weaker parameters, so a program upgrades it at the next successful login. Passwords and hashes are `Secret` values. A hash made under one algorithm verifies under it in either mode, except that FIPS mode refuses to verify an Argon2id hash (see Consequences).
4. **A hash string is untrusted input to `verify`.** A malformed string (unknown tag, missing field, bad encoding, a parameter outside the bounds below) is rejected with an error, never a panic and never a "valid" result. The bounds cap memory, passes, lanes and iteration count, so a hostile stored or imported hash cannot make one verification unbounded. Passwords have a minimum and a maximum length; a password over the maximum is rejected before any hashing.
5. **An account holds a list of login methods.** An account is a typed record (identifier, status, login methods) stored through `std.store`. A login method is one way to prove the identity: here a password hash; later a passkey (ADR 0050) or an OpenID Connect identity (ADR 0051). One account can hold several, and adding a kind of method changes no account that exists.
6. **Guessing is slowed by growing delays, with no hard lockout.** Failed logins add a delay that grows with each failure, tracked per account and per client address, and a success resets the account's count. The state is bounded in size. A wrong password and an unknown account give the same generic error, and checking a missing account does the same work as checking a real one.

## Why

Most real attacks on a web service land on password storage and login. Oska has `std.hmac`, `std.hkdf` and `std.sha2` but no password-hashing function, so an agent that writes a login would fall back to a bare hash or a home-made loop, and the checker would not notice. The users are AI agents that write services, human reviewers, and the people who log in.

Argon2id is memory-hard, so stolen hashes resist GPU and ASIC cracking far better than an iterated HMAC. It is the first choice of RFC 9106 and OWASP. PBKDF2 is the one password-based key derivation function that NIST approves (SP 800-132), so it is the only algorithm that can run when a program restricts itself to approved algorithms. Two algorithms are the smallest set that gives a safe default and a legal choice in FIPS mode. Writing the algorithm into the string keeps the choice reversible: parameters and algorithms can change later with no migration step and no flag day.

A list of login methods costs one field now. Without it, passkeys and OpenID Connect would either change the account's shape and every stored account, or add a second kind of account that code must tell apart. Delay slows guessing at any scale without giving an attacker a lever. A hard lockout lets anyone who knows an identifier lock the real user out, which is a denial of service by design. Both a per-account and a per-address delay are needed: per account alone does not slow credential stuffing from many accounts at one address, and per address alone does not slow a botnet at one account.

## FIPS mode and the algorithm choice

FIPS mode (#569) uses only NIST-approved algorithms, implemented in Oska. Oska is not FIPS 140-3 validated, and this ADR does not change that.

- In FIPS mode `std.password` defaults to PBKDF2-HMAC-SHA256 and the checker refuses Argon2id. Its parameters in the mode meet SP 800-132 (a salt of at least 128 bits from the CSPRNG; the iteration count follows OWASP for PBKDF2-HMAC-SHA256).
- BLAKE2b, on which Argon2id is built, is not approved either, so it is marked not approved in the inventory.
- Hashes carry their tag, so a program that moves into FIPS mode can still read the Argon2id hashes it stored earlier; whether the mode may verify them is the mode's rule (it refuses, as running Argon2id would run a non-approved algorithm). The program then needs a reset for those accounts, or a hash made before the move cannot be used in the mode. This is stated in the docs.
- `needs_rehash` reports an Argon2id hash as needing a rehash in FIPS mode, so an upgrade happens at the next login made outside it.

## Options considered

- **PBKDF2 only.** One algorithm, approved everywhere, and the least code. Rejected: it is cheap on a GPU, so stolen hashes crack much faster than Argon2id's, and the default would be the weaker choice for the sake of the mode that few programs use.
- **Argon2id only.** The strongest default and one code path. Rejected: a program in FIPS mode could not hash passwords at all, which shuts out the regulated users that mode is for.
- **A hard lockout after N failures.** Simple to explain. Rejected: an attacker locks any real user out on purpose, and the unlock path (email, support) is out of scope. Delay gives the same slowing with no such lever.
- **No default: the program must name the algorithm.** Rejected: it hands the choice to the author who is least placed to make it, and an agent will pick whatever it saw first. A secure default is the point of the library.
- **Account with one password field.** Rejected: passkeys and OpenID Connect would force a change to every stored account.

## Consequences

- **New primitives.** BLAKE2b (RFC 7693) and Argon2 (RFC 9106) are new, and PBKDF2 (RFC 8018) is built on `std.hmac` and `std.sha2`. All are written in Oska ([ADR 0012](0012-tls-git-and-crypto-are-written-in-oska.md)), use secret integers for key-dependent work, and are hand-written and unaudited, which the docs keep saying. Known-answer vectors from the RFCs run on every backend ([ADR 0014](0014-every-supported-platform-builds-and-runs-natively.md)).
- **The FIPS spec (#569) coordinates.** Its approved-algorithm check allows PBKDF2 and refuses Argon2id and BLAKE2b with a stable error.
- **Cost is bounded.** Argon2id's memory and PBKDF2's iteration count must fit the step limit; a parameter above the bounds is an error, not a long wait.
- **The delay state is bounded** in memory or in `std.store`, so a flood of distinct addresses cannot grow it without limit.
- **Reserved numbers.** ADR 0050 is passkeys (WebAuthn) and ADR 0051 is OpenID Connect login. Each spec reuses the account and login-method shape recorded here, and either may amend this record if it must change it.
- **Open points.** Password reset by email, multi-factor codes and account recovery are not decided here.
