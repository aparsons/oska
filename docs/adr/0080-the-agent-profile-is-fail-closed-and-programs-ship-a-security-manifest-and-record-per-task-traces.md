# The agent profile is fail closed, programs ship a security manifest, and traces are encrypted per task

- **Status:** Accepted (2026-12-10). The user settled each decision below in a grilling session on 2026-12-10 of an outside AI-first security roadmap. The replay decisions are settled here at the level of the model; the spec fixes the format.

## Decision

- **Agent profile.** `oskac run --profile=agent` bundles controls that already exist: a signed policy (ADR 0078) and the grant, default `--max-steps`, `--timeout`, `--max-output` and `--max-memory` values, no subprocesses, and the trusted approver rule of ADR 0079. It fails closed: if a required limit is not available on the platform, the run does not start. It never falls back to a weaker mode. OS-level isolation (Landlock and seccomp, Seatbelt, job objects) and WASM as an isolated backend are later specs.
- **Security manifest.** A build can emit a signed machine-readable manifest bound to the artifact. It holds the authority report, classification ceilings, contract counts by status (ADR 0045; the `proven` tier stays empty), the policy signature and version, the guard verdict, and what is enforced at run time or only assumed. It extends the existing attestation (#295, #540) and is never self-reported by the program. It claims nothing the checker did not establish.
- **Record and replay.** `--record` writes a trace of every capability result, and `oskac replay` feeds them back. Replay never repeats a write or an external action.
  - **Classified values.** Public values are stored in the clear. Anything above Public is encrypted (`std.aead`, ADR 0070) under a key held by the policy's key holder, as in ADR 0078. Replay needs the key; without it, replay stops at the first hidden value the program needs. The trace has the highest classification of its contents and may be written only to a sink with that ceiling. Retention and erasure of traces follow ADR 0056 and 0057.
  - **Parallel tasks.** Each task has its own log, keyed by its spawn order in its parent and a call number. Replay does not reproduce interleavings, so races between tasks are not reproduced. A global-order mode with a deterministic scheduler is an opt-in second mode that is specified now and built after the per-task mode.
  - **Backends.** The interpreter and the trace format come first. Native backends follow. The feature stays documented as experimental until every backend replays every other backend's traces, proved by a differential test. This is the exit rule (ADR 0014).

## Why

The controls of the agent profile exist separately today, and one fail-closed default is safer than a list an agent has to remember. The manifest assembles parts that are built, and the policy signature makes it unforgeable by the agent. A trace is a second copy of the data, so it must obey classification, as ADR 0029 requires of every sink.

## Considered options

- **Profile plus an OS sandbox or WASM now.** Deferred: three platform implementations, and WASM has a refused capability set (ADR 0047).
- **Placeholders instead of encryption in traces.** Rejected: replay diverges when a program branches on a redacted value.
- **Refuse to record classified values, or a plain trace under file permissions.** Rejected: one stops where debugging gets interesting, the other leaks if one copy escapes.
- **Global order only.** Rejected as the first mode: it serialises recording and needs a deterministic scheduler and model changes on every backend.
- **Interpreter only, or every backend at once.** Rejected: the first breaks parity, the second is one change too large to review.

## Consequences

- Replay touches every capability call site, every backend and the models in `formal/` (`docs/agents/formal.md`) once the global-order mode is built.
- A key for traces adds key management, reusing the custody of ADR 0078.
- Per-task logs show what each task saw, not their interleaving.
