# An agent gets a scoped store handle and a toolset over std.mcp, and a read for an LLM is a projection that keeps the label

- **Status:** Proposed (2026-12-12). Part of spec #1074. A new ADR is a one-way door, so Adam merges it.

ADR 0040 makes the store a native typed log with labels on disk. ADR 0008 makes capabilities narrow and never widen. ADR 0029 gives text and bytes a classification and gives every sink a ceiling. This record decides how an AI agent holds a store and how a model reads it. It amends none of them.

## Decision

- **Scoped handles.** A program narrows a store handle before it gives the handle to an agent. A narrowed handle is one of: read-only, restricted to a key prefix, or append-only to an inbox (it writes, and it cannot read). A handle made by narrowing holds a subset of the parent's authority. Narrowing never widens: no operation on a narrowed handle returns a handle with more authority than it has, and the authority report shows a narrowed handle as less than its parent, never as more (ADR 0008).
- **A toolset holds only the handle it is given.** The toolset is a set of `std.mcp` tools (read, list, query, explain, write, append) built over one narrowed handle. It reaches no other store, no ambient authority and no wider handle. A tool that the handle cannot support (a write tool over a read-only handle) is not in the toolset, so the model is never offered it.
- **Tool inputs are untrusted text.** An input from a model is checked against the record type before any write (ADR 0006). A write tool follows the approval rules of `std.mcp` and ADR 0079: it needs an approval where the host requires one, and it never consumes an approval it was not given.
- **A read for an LLM is a projection that keeps the label.** A read that reaches a prompt or a tool result is a projection of the record: a named subset of its fields, with the other fields removed before anything is built for the model. A projection never changes the classification of what it keeps. A kept field has the label it had in the record (ADR 0040), and the projected value has the highest label of the fields kept. Removing a field does not lower the label of a field that stays. Lowering a label is declassification and needs a `Declassify` capability (ADR 0029).
- **Sink ceilings apply to every tool result.** A tool result is a value sent to a sink, the model's channel. Its classification is checked against that sink's ceiling (ADR 0029), `Public` by default. A result above the ceiling is refused with a typed error and is not truncated or masked into passing. The rule holds for read, list, query and explain results, and for the receipt of a write.
- **Where it lives.** The toolset is in `std.mcp` and the store, not in a new capability. The spec fixes the names, schemas and golden files.

## Why

A program that holds a full store handle and decides in prose what an agent may do has no check that the checker or the authority report can see. A narrowed handle makes the limit a type and a line in the report, so a reviewer reads it. Attenuation is already the rule for files and the network (ADR 0008), so the store follows it and no new idea is added.

A model sees whatever reaches its prompt, so the projection has to remove fields before the prompt is built; removing them afterwards is too late. Keeping the label on what stays means a projection cannot be used to launder a value past a sink ceiling. Applying the ceiling to every tool result, and not only to reads, closes the other side: a write receipt or an explain output can also carry data.

## Considered options

- **Hand the agent the full handle and rely on tool descriptions.** Rejected: the limit is text the model may ignore, and no tool can show it in the authority report.
- **A new capability type for agents.** Rejected: it duplicates attenuation (ADR 0008) and adds a second place where authority can widen.
- **A projection that relabels the result to the lowest label of what it keeps, or drops the label.** Rejected: a field of a lower label next to a higher one would let the higher data cross a sink ceiling after one projection.
- **Mask or truncate a result that is above the ceiling.** Rejected: a masked value still leaks length and shape, and a program cannot tell what it got. A typed refusal is checkable.
- **Check the ceiling on reads only.** Rejected: receipts and `explain` output carry record data too.
- **Per-classification subkeys now.** Deferred until ADR 0029's per-level keys are built.
- **A network tool server.** Out of scope: the toolset is in process.

## Consequences

- The store, the authority report and `std.mcp` each gain a narrowed-handle or toolset form, and the interpreter and every native backend must agree on each platform (ADR 0014).
- A program that needs a model to read a Restricted field must declassify it on purpose, and the audit site shows it.
- Attack tests prove each rule: a read-only handle does not write, a prefix handle stays in its prefix, an inbox does not read, a narrowed handle does not widen, a projection carries no removed field and keeps its label, and a result above the ceiling is refused.
