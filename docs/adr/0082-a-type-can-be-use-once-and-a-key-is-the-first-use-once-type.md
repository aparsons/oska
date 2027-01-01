# A type can be use-once, and a key is the first use-once type

## Status

Proposed. It carries out [ADR 0063](0063-a-cryptographic-key-is-a-unique-value-that-is-wiped-when-dropped.md) (spec #1358, ticket #1359). Adam chose the general rule on 2026-12-21, in place of a rule for `Key` alone (the first form of this record, chosen on 2026-12-15). On 2026-12-21 he also chose: any program may declare a use-once type; each type declares affine or linear; read-only borrows through `ref` parameters are added now.

## Decision

- **The marker.** A struct or enum declaration may begin with `affine` or `linear`. Such a type is a **use-once type**, and a value of it has one owner.
  - An **affine** value may be dropped. When it is dropped, its `drop` runs (see Drop).
  - A **linear** value must be consumed on every path. A path that ends without consuming it is a check error (`E0451`).
  - A struct or enum with a use-once field is use-once itself. It is linear if any field is linear, and affine otherwise. A declaration that names a weaker marker than its fields need is refused (`E0452`).
- **Move, never copy.** Using a use-once value as a value, in `let b = a`, as an argument, as a return value or in a struct literal, **moves** it. The old name cannot be used again (`E0448`). The language never copies it. A use-once value is refused where a copy would happen without a word: in a list, a map, a set or an array item; as a field of a struct that is itself copied or shared; in a closure that captures it; and in a generic with a type parameter that is not itself use-once (`E0447`, `E0449`).
- **Borrowing.** There are two ways to read a use-once value without moving it, and nothing else.
  - A method with a plain `self` reads it in place. A method with `var self` may change it. A method with `own self` consumes it.
  - A function or method parameter written `ref name: T` receives a **read-only borrow**. The callee may read it and pass it on as another `ref` argument or as a `self` receiver. It may not move it, store it in a value that outlives the call, return it, or capture it in a closure (`E0453`). The caller may not move or change the value while a borrow of it is alive (`E0454`). A borrow lasts for the call and no longer. There are no lifetime names. `var` borrows are not part of this rule.
  - `ref` on a parameter of a type that is not use-once is accepted and means a read in place, with no copy. A generic function may take `ref x: T` for any `T`.
- **Drop.** A type may declare `drop`. For an affine type, `drop` runs when the value goes out of scope, when a task that holds it ends or panics, and at no other time. A value moved into an `own self` method is dropped at the end of that method unless the body moved it on. A linear type has no implicit drop: its consuming methods name what happens. The `drop` of a type that holds a key wipes it.
- **Key.** The prelude has `Key<N>`: a **cryptographic key** of `N` bytes, where `N` is a length parameter ([ADR 0071](0071-an-array-is-written-array-t-n-and-its-length-is-a-sum-or-product-of-constants-and-length-parameters.md)). `Key<32>` and `Key<2400>` are different types. `Key` is an affine type. It is made only by `Key.take(secret)`, which consumes a `Secret<Bytes>` and gives a `Result<Key<N>, KeyLengthError>` (the length `N` comes from the type of the result, as for `Array.from_bytes`). A random key is `Key.take(random.secure_bytes(N))`: the bytes go from the random capability into the key as a secret and are never a public value. Both leave no other copy in the program.
- **Wipe.** The `drop` of a key writes zero bytes in a way the optimizer cannot remove. It is the same on the interpreter and on every native backend ([ADR 0014](0014-every-supported-platform-builds-and-runs-natively.md)) and takes no step ([ADR 0021](0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)).
- **Audit sites.** `key.expose()` returns a `Secret<Bytes>` and is an audit site. `key.duplicate()` is the named copy and is an audit site too. A user type may add its own audit sites. Nothing else reads the bytes of a key or makes a second key.
- **Never displayed.** A key has no `Display`, `dbg` prints `<redacted>`, it cannot be compared with `==` (it has `constant_time_eq`), and it is `Secret` for every rule that already applies to a secret.
- **Error codes.** `E0447` a use-once value where a copy would happen; `E0448` a use-once value used after it moved; `E0449` a use-once value captured by a closure; `E0450` a use-once value that is alive across a point the checker cannot follow, such as a loop that moves it on one path and not another; `E0451` a linear value not consumed on some path; `E0452` a marker weaker than the fields need; `E0453` a `ref` parameter moved, stored, returned or captured; `E0454` a value moved or changed while a borrow of it is alive. Each message names the line of the move and gives a fix hint. The codes are reserved here and added to `docs/checker.md` with the checker ticket.
- **Models.** The rule adds move and borrow rules to the language, so the model comes first. Oska Core has no generics ([ADR 0018](0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md)), and a `Key<N>` has a length parameter, so a program that holds a key is refused by the core IR export, as an array is ([ADR 0071](0071-an-array-is-written-array-t-n-and-its-length-is-a-sum-or-product-of-constants-and-length-parameters.md)). A use-once type with no length parameter is different: Oska Core would need the move rule, the borrow rule and `drop`. The model change is ticket #1386, built in two parts. Core IR version 8 carries a type's `marker` and a parameter's `ref`, and the Lean model reads them (`Program.markers`, `Param.isRef`); `Ownership.lean` counts the moves of a slot over the program text, proves the affine and linear rules keep holding when a call or a `let` puts a value for a slot, and the core IR export no longer refuses a use-once type or a `ref` parameter. What waits for a user-visible `drop` is a semantics that moves, with the theorem that a checked program never reads a moved slot: today's semantics copy values, so a run cannot show a wrong move. `docs/agents/formal.md` describes the module. The checker's rules are tested by one test for each forbidden use, the last-use move, each borrow rule, and the wipe point on every backend.

## Why

One owner and one drop point is the only way to say that a value does not outlive its use. A general marker serves keys, one-shot approvals and capabilities with one rule and one set of error codes, and no later change has to take a key's special case apart. A type that says affine or linear puts the cost of must-use where the program needs it: a key is dropped without ceremony, and an approval cannot be forgotten. A `ref` parameter that cannot be stored, returned or captured is the smallest borrow that lets a function and a generic helper read a use-once value, and it needs no lifetimes.

## Considered options

- **A rule for `Key` alone, with std-only markers and method borrows only.** The first form of this record. Rejected by Adam on 2026-12-21: it would be taken apart when the language gets a general rule, and programs could not model their own one-shot values.
- **Affine only, or linear only.** Affine only cannot catch a forgotten approval. Linear only makes a key need a `discard` call on every path.
- **Method borrows only.** Rejected on 2026-12-21: a function and a generic helper could not read a use-once value without moving it.
- **A borrow with lifetime names.** Rejected: a borrow that lasts for the call covers every use that this spec and the PQ chain need. A longer borrow is a later record.
- **A `Secret<Bytes>` wiped at the last reference.** Rejected by ADR 0063.

## Consequences

- `oska-check` gets a move checker for every use-once type and a borrow check for `ref` parameters. The interpreter and the native backends get `drop` at scope end, at the end of a consuming method and on a panic.
- Ticket #1360 builds the marker, the move and borrow rules and the interpreter drop. Ticket #1361 builds the drop on the native backends. A ticket for the Lean model change is added under spec #1358 and blocks nothing in the PQ chain.
- Every ML-KEM and ML-DSA private key is a `Key<N>`, and a crypto operation on it is a method of its algorithm's type or a function with a `ref` key parameter. A generic helper over any key is possible with `ref`.
- The glossary entry for **Cryptographic key** points here, and a new entry **Use-once type** is added with the checker ticket.
- A use-once value cannot be held by a task that outlives its owner, so `spawn` captures one only by moving it.
- Typed approvals ([ADR 0079](0079-trust-assertions-need-approval-and-std-has-validators-and-approvals-come-from-a-trusted-channel.md)) can be linear types when the store write tools exist. That choice is not made here.
