# Authority policy is signed by a key the agent cannot reach, and a guard reports weakening

- **Status:** Accepted (2026-12-10). The user settled each decision below in a grilling session on 2026-12-10 of an outside AI-first security roadmap. The related note is [docs/research/2026-11-ai-first-secure-by-default-language.md](../research/2026-11-ai-first-secure-by-default-language.md) (F-1, F-2).

## Decision

- **Signed policy.** An **authority policy** file holds the authority baseline, `oska.toml [approved]`, the grant, classification ceilings (ADR 0029) and a list of protected paths. A person signs it with an SSH Ed25519 key (`oskac policy sign`, human only). `check`, `run` and `build` verify it against a public key that is read from a place the agent's tools cannot write: a user-level path, or `--policy-key`. The verifier is in `oskac`, not in `oska-check`, which stays pure.
- **Project.** A signed policy names one `project`, the package name in the `oska.toml` it covers, so a policy of another project signed with the same key is refused.
- **One typed reading.** The policy module reads every field once. A field of the wrong shape refuses the whole policy, at `policy sign`, `policy verify` and every gated command, and the refusal names the field.
- **Unsigned widening.** A widening (see the glossary) that the signed policy does not cover exits 3 with the verdict `unauthorized`. The diagnostic names the exact diff that a person has to sign. Work inside the policy is not blocked.
- **Rollback.** The policy has a version that only goes up. A signed older version is refused. The Oska home remembers the last accepted version per verifying key and `project`, not per file path.
- **Guard base.** The policy names `guard_base`, the full id of a reviewed commit. The stop gate compares with it, since whoever can write the workspace can move a ref but cannot sign another id. Without it the stop gate blocks.
- **Optional, labelled.** A project with no policy key keeps today's behaviour, and the documentation and the report call that **advisory**. A run that uses `--baseline` without `--policy` prints a warning. The agent profile (ADR 0080) requires a signed policy.
- **A new `assume_trusted`** in user code counts as a widening (ADR 0079).
- **Weakening guard.** `oskac check --guard <base>` compares the tree with a base and reports a `weakening` section: tests removed or renamed, tests that lost assertions, `requires` or `ensures` clauses removed or textually weakened (a deleted clause, a `true` literal, an added disjunct), growth of `[approved]`, a lower contract count, and new audit sites. It exits 3 unless the signed policy permits the change. The stop gate of the Claude Code hook runs the guard. The check is syntactic. Mutation testing of contracts is not part of this decision.

## Why

Today a widening is approved by editing the committed baseline or `[approved]`, and an agent that can write files can write both in the same change. Only a sentence in the agent template asks it not to. A key held outside the workspace is the one control that works locally and in CI, and the verifier code (`std.sshsig`) and the signer already exist. The guard covers the shortcut an agent takes without widening anything: it deletes the check.

## Considered options

- **Harden `--grant` only.** Rejected: the committed baseline stays editable by the agent.
- **Git host controls** (CODEOWNERS, branch protection). Rejected as the only control: they are not local and do not stop an agent running unreviewed code on the machine.
- **Guard for authority items only.** Rejected: it misses deleted tests and contracts.
- **Guard with mutation testing now.** Rejected for now: it is slow and needs property tests first.

## Consequences

- Key compromise lets an attacker sign. The key is held outside the agent and should be short-lived; a keyless scheme is a later option.
- A syntactic guard misses an equivalent but weaker rewrite and can flag a legitimate refactor. The spec states how a person approves a flagged change, and measures the false positive rate on this repository's history.
- The compliance reports describe the policy as a self-assessment control (ADR 0017).
