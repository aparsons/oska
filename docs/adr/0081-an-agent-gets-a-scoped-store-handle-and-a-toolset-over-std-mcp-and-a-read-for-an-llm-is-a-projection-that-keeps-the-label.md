# An agent gets a scoped store handle and a toolset over std.mcp, and a read for an LLM is a projection that keeps the label

- **Status:** Proposed (2026-12-12). Part of spec #1074. A new ADR is a one-way door, so Adam merges it.

ADR 0040 makes the store a native typed log with labels on disk. ADR 0008 makes capabilities narrow and never widen. ADR 0029 gives text and bytes a classification and gives every sink a ceiling. This record decides how an AI agent holds a store and how a model reads it. It amends none of them.

## Decision

- **Scoped handles.** A program attenuates a store handle before it gives the handle to an agent. The attenuated handle is one of: read-only, restricted to a key prefix, or append-only to an inbox (it writes, and it cannot read). A handle made by attenuation holds a subset of the parent's authority. Attenuation never widens: no operation on such a handle returns a handle with more authority than it has, and the authority report shows it as less than its parent, never as more (ADR 0008).
- **A toolset holds only the handle it is given.** The toolset is a set of `std.mcp` tools (read, list, query, explain, write, append) built over one attenuated handle. It reaches no other store, no ambient authority and no wider handle. A tool that the handle cannot support (a write tool over a read-only handle) is not in the toolset, so the model is never offered it.
- **Tool inputs are untrusted text.** An input from a model is checked against the record type before any write (ADR 0006). A write tool follows the approval rules of `std.mcp` and ADR 0079: it needs an approval where the host requires one, and it never consumes an approval it was not given.
- **A read for an LLM is a projection that keeps the label.** A read that reaches a prompt or a tool result is a projection of the record: a named subset of its fields, with the other fields removed before anything is built for the model. A projection never changes the classification of what it keeps. The projected value has the label of the whole record it was read from (ADR 0040), as a read gives it, and the trust flag with it; a label is a property of the record, not of a field, so removing a field does not lower the label of a field that stays. Lowering a label is declassification and needs a `Declassify` capability (ADR 0029).
- **Sink ceilings apply to every tool result.** A tool result is a value sent to a sink, the model's channel. Its classification is checked against that sink's ceiling (ADR 0029), `Public` by default. A result above the ceiling is refused with a typed error and is not truncated or masked into passing. The rule is meant to hold for read, list, query and explain results, and for the receipt of a write. See Consequences for what this version checks.
- **Where it lives.** The toolset is in `std.mcp` and the store, not in a new capability. The spec fixes the names, schemas and golden files.

## Why

A program that holds a full store handle and decides in prose what an agent may do has no check that the checker or the authority report can see. An attenuated handle makes the limit a type and a line in the report, so a reviewer reads it. Attenuation is already the rule for files and the network (ADR 0008), so the store follows it and no new idea is added.

A model sees whatever reaches its prompt, so the projection has to remove fields before the prompt is built; removing them afterwards is too late. Keeping the label on what stays means a projection cannot be used to launder a value past a sink ceiling. Applying the ceiling to every tool result, and not only to reads, closes the other side: a write receipt or an explain output can also carry data.

## Considered options

- **Hand the agent the full handle and rely on tool descriptions.** Rejected: the limit is text the model may ignore, and no tool can show it in the authority report.
- **A new capability type for agents.** Rejected: it duplicates attenuation (ADR 0008) and adds a second place where authority can widen.
- **A projection that relabels the result to the lowest label of what it keeps, or drops the label.** Rejected: a field of a lower label next to a higher one would let the higher data cross a sink ceiling after one projection.
- **Mask or truncate a result that is above the ceiling.** Rejected: a masked value still leaks length and shape, and a program cannot tell what it got. A typed refusal is checkable.
- **Check the ceiling on reads only.** Rejected as the rule: receipts and `explain` output can carry data too, so the rule covers every result. Today's code checks less than the rule (see Consequences).
- **Per-classification subkeys now.** Deferred until ADR 0029's per-level keys are built.
- **A network tool server.** Out of scope: the toolset is in process.

## Consequences

- The store, the authority report and `std.mcp` each gain an attenuated-handle or toolset form, and the interpreter and every native backend must agree on each platform (ADR 0014).
- A program that needs a model to read a Restricted field must declassify it on purpose, and the audit site shows it.
- Attack tests prove each rule: a read-only handle does not write, a prefix handle stays in its prefix, an inbox does not read, an attenuated handle does not widen, a projection carries no removed field and keeps its label, and a result above the ceiling is refused.
- **The sink ceiling checks fewer results than the rule says.** Today the check is on the rows of `store_get` and `store_list` only, against a ceiling of `Public`. The receipt of a write and the `explain` result carry no label and are not checked, and an export has no check. `std.store` has one classification (`Public`), so the refusal cannot fire yet and no test can show it; the rule is in the code for the first level above `Public`. Until the rest is checked, a program must not rely on the ceiling for a Restricted record: remove the field in the projection, and keep Restricted records out of a store an agent can read. This is a gap between this record and the code, and a follow-up closes it.
