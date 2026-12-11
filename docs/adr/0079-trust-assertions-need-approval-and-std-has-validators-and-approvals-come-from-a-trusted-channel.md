# A new trust assertion is a widening, `std` ships validators, and an approver is a channel the agent cannot write

- **Status:** Accepted (2026-12-10). The user settled each decision below in a grilling session on 2026-12-10 of an outside AI-first security roadmap. This builds on ADR 0006 and does not change it.

## Decision

- **Validators.** `std.validate` provides functions that check untrusted text for one context and return trusted text: a relative path, a host name, an e-mail address, a user name, and others the spec lists. They are the code that is expected to call `.assume_trusted()`. A valid e-mail address is not safe HTML or a safe command argument, so each validator names its context in its name and its documentation.
- **Widening.** A new `.assume_trusted()` in user code is a widening of the authority baseline. It needs the signed approval of ADR 0078, like a new capability.
- **Diagnostics.** The `E0300` message and its structured repairs offer a validator first. A tool, hook or `--fix` never applies `.assume_trusted()` as an automatic repair. A repair that weakens the trust boundary is marked as such in the JSON and is not applicable without approval.
- **Trusted approver.** An approval (see the glossary) comes from a channel the agent cannot write: the person's terminal device or a host user interface. Under the agent profile (ADR 0080) an approver that reads the agent's own standard input is refused. The test stand-in stays for tests.

## Why

ADR 0006 chose a flag over wrapper types because Oska has no subtyping or overloading, and that reasoning still holds. The risk is the one-word fix. Tying it to the signed approval of ADR 0078 closes it without a type-system change, and validators keep secure code about as short as insecure code, which removes the pressure to take shortcuts.

## Considered options

- **A `Vouch` capability, like `Declassify`.** Rejected for now: it must be threaded through every validator. It can follow if the widening rule proves weak.
- **`Validated<T, Context>` wrapper types.** Rejected: it reopens ADR 0006.
- **Typed `Approval<Action>` that a sensitive capability requires.** Deferred: it needs single-use generic values and a design per capability. Standing approvals with scope, expiry and revocation are also deferred. Both wait for real tools, such as the store write tools (#1074, #1136), to show which capabilities need them.

## Consequences

- A tool author can still forget to ask for an approval until the typed form exists.
- `std.validate` is new public surface, so its functions need test vectors and the usual stability rules.
