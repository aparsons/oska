# A prelude type name can be shadowed and the prelude is versioned by edition

Each new prelude type name made a program that declared the same name fail with `E0202` (`Map`, `Entry`, `Set`, `Deque`, `SortedMap`, `SortedSet`), so every addition to the prelude could break a program. We decided that a type that a program declares itself wins over a prelude type of the same name, that internal names and rarely used authority types leave the bare prelude, and that the manifest carries an `edition` key. Shadowing removes the whole class of breakage, and the edition key covers the changes that shadowing cannot, such as a new trait or function.

## Decision

- **Shadowing.** A type, enum, or trait that a program declares wins over a prelude name in that program. `E0202` no longer applies to a prelude type name. `use std.map` and its siblings still work. Inside the program, the prelude's own `Map` is not reachable by its bare name once the program declares one; the program names it as `std.map.Map`.
- **Internal names are not bare.** `map_entry_limit`, `map_probe_limit` and `deque_item_limit` can be named only by std modules. A user program that names one gets an unknown-name error. The panic codes do not change.
- **Authority types leave the bare prelude.** `Budget`, `Reservation`, `Allowance`, `Spending`, `OverBudget`, `Sched`, `Spawn`, `TestContext`, `Approver`, `Approval`, `ApprovalRequest` and `ApprovalError` move to `std.*` modules, and a program names them with `use`. The capabilities that `main` takes for common work (`Stdin`, `Stdout`, `Stderr`, `Fs` and its parts, `Net` and its parts, `Env`, `Clock`, `Random`) and `Secret` stay bare. The prelude holds no function that does I/O.
- **Edition.** `oska.toml` gets an `edition` key. A manifest without the key means the current edition. A later change that can alter what existing code means, such as a new prelude trait or function, ships in a new edition.
- **Map stays.** `Map<K, V>` stays in the prelude. Agents write `Map` first, and the shadowing rule removes its cost.
- **Flood defence is documented and tested.** The `Map` API text says that keys an attacker picks can end in `P0045`. The attack test over 100,000 keys that [ADR 0028](0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md) asks for runs over `std.json` object keys and over keys with equal 64-bit hashes.

## Options considered

- **Keep `E0202`.** Simple, but every new prelude type name is a breaking change for programs that already use the name.
- **Rename `Entry` to `MapEntry`.** Removes the worst name, but leaves the next collision for later.
- **A seeded hash for servers.** Rust and Python do this. It breaks the same-output rule for programs that ask for it; the attack test decides whether it is needed.

## Consequences

- The checker resolves a name in the program's own declarations before the prelude, and the shadowing is the same on the interpreter and native code. A differential test covers it.
- Programs, docs and tests that name the moved types bare need a `use` line. A migration spec covers them.
- The edition key needs a manifest parser change and an `oska.lock` rule: the lockfile records the edition of each package.
- [ADR 0028](0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md), [ADR 0032](0032-set-and-deque-are-values-written-in-oska-with-no-literals.md) and [ADR 0033](0033-sortedmap-and-sortedset-are-sorted-lists-with-binary-search-and-a-b-tree-waits.md) say that a declared `Map`, `Entry`, `Set`, `Deque`, `SortedMap` or `SortedSet` is `E0202`. This ADR replaces that sentence.

## Addendum: the std module of each moved type

Chosen in #1062. A program writes `use std.<module>`, then names the type. One module holds each type.

| Type | Module | Why |
|---|---|---|
| `Budget`, `Reservation`, `Allowance`, `Spending`, `OverBudget` | `std.budget` | They are one API: `reserve` returns `Reservation` or `OverBudget`, `remaining` returns `Allowance`, `spent` returns `Spending`. Not `std.llm`: a budget is not specific to models, and `std.llm` (not built yet) would import `std.budget`, so the name `std.llm` stays free for the client. |
| `Spawn` | `std.proc` | `std.proc` already takes `Spawn` in `run`, and nothing else uses the capability. |
| `Sched` | `std.sched` | It will hold channels and `select`; it has no relation to a process. |
| `TestContext` | `std.test` | It is the type of `t`. A program rarely names it, because `t` is built in, but a test helper that takes `t` writes `use std.test`. |
| `Approver`, `Approval`, `ApprovalRequest`, `ApprovalError` | `std.approval` | Approval is not specific to models or tests. A test reads `ApprovalRequest` through `t.approvals_asked()`. |

No cycle. The imports between these modules, and from the rest of std, are:

- `std.test` imports `std.budget` (`t.budget`) and `std.approval` (`t.approver`, `ApprovalRequest`).
- `std.approval` imports nothing from std: its parts, `Stdin` and `Stderr`, stay bare.
- `std.budget`, `std.sched` and `std.proc` import nothing from std.
- `std.rt` imports `std.approval`, for `ApprovalError`; no module in this list imports `std.rt`.
- `std.llm`, when built, imports `std.budget`, and nothing in this list imports `std.llm`.

`TestContext` has no `sched` field yet, so `std.test` does not import `std.sched`. When `t.sched` is added, `std.test` imports `std.sched`, which imports nothing, so the graph stays acyclic.

The glossary names (`Budget`, `Reservation`, `Approval`, `Approver`, `Seeded scheduler`) are the type names, which do not change. Tickets #1063 and #1064 add the modules and move the declarations from `prelude.osk` to the modules above.
