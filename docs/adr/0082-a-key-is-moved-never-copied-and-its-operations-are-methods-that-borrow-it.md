# A key is moved and never copied, and its operations are methods that borrow it

## Status

Proposed. It carries out [ADR 0063](0063-a-cryptographic-key-is-a-unique-value-that-is-wiped-when-dropped.md) (spec #1358, ticket #1359). Adam chose this form over a move-only key with no borrowing and over general borrowing on 2026-12-15.

## Decision

- **The type.** The prelude has `Key<N>`: a **cryptographic key** of `N` bytes, where `N` is a length parameter ([ADR 0071](0071-an-array-is-written-array-t-n-and-its-length-is-a-sum-or-product-of-constants-and-length-parameters.md)). `Key<32>` and `Key<2400>` are different types. A key is made only by `Key.take(secret)`, which consumes a `Secret<Array<U8, N>>`, and by `Key.generate()`, which needs the random capability. Both leave no other copy in the program.
- **Move, never copy.** A key has one owner. Using a key as a value, in `let b = a`, as an argument, as a return value, or in a struct literal, **moves** it: the old name cannot be used again (`E0448`). A copy is never made by the language. A key is also refused where a copy would happen without a word: in a list, a map, a set or an array item; as a field of a struct that is itself copied or shared; in a closure that captures it; and in a generic with a type parameter that is not itself a key (`E0447`, `E0449`).
- **Methods borrow.** Every operation on a key is a method of a type that owns it, such as `kem_secret.decaps(ct)` or `signing_key.sign(msg)`. A method with a plain `self` reads the key in place for the length of the call and never copies it. A method with `var self` may change it in place. A method that consumes the key is written `own self` and ends its life, and its body wipes it. No function takes a key as an ordinary argument, so no general borrow rule is added to the language.
- **Wipe.** A key is wiped when it goes out of scope, when it is moved into a method that consumes it, and when a task that holds it ends or panics. The wipe writes zero bytes in a way the optimizer cannot remove. It is the same on the interpreter and on every native backend ([ADR 0014](0014-every-supported-platform-builds-and-runs-natively.md)) and takes no step ([ADR 0021](0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)).
- **Audit sites.** `key.expose()` returns a `Secret<Array<U8, N>>` and is an audit site. `key.duplicate()` is the named copy and is an audit site too. Nothing else reads the bytes or makes a second key.
- **Never displayed.** A key has no `Display`, `dbg` prints `<redacted>`, it cannot be compared with `==` (it has `constant_time_eq`), and it is `Secret` for every rule that already applies to a secret, including secret integers' rules for the bytes it holds.
- **Error codes.** `E0447` a key where a copy would happen (list, map, set, array item, copied struct, non-key generic); `E0448` a key used after it moved; `E0449` a key captured by a closure; `E0450` a key that is still alive across a point the checker cannot follow, such as a loop that moves it on one path and not another. Each message names the line of the move and gives a fix hint. The codes are reserved here and added to `docs/checker.md` with the checker ticket.
- **Models.** A key adds a move rule to the language, so the model comes first. Oska Core has no generics ([ADR 0018](0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md)), and a `Key<N>` has a length parameter, so a program that holds a key is refused by the core IR export, as an array is ([ADR 0071](0071-an-array-is-written-array-t-n-and-its-length-is-a-sum-or-product-of-constants-and-length-parameters.md)). The Lean model does not change, and `docs/agents/formal.md` does not apply. The move rule is small and checked by tests of the checker: each forbidden use, the last-use move and the wipe point on every backend. If a later spec brings the key into Oska Core, it extends the model first.

## Why

One owner and one wipe point is the only way to say that a key does not outlive its use. Methods that borrow keep the rule to one type: the checker needs a move rule and a short list of places where a copy would happen, and no borrow syntax, no lifetimes and no change to how other values pass. That is the smallest rule that gives the guarantee ADR 0063 asks for.

## Considered options

- **A key that is moved everywhere, with no borrowing.** Every function takes the key and returns it. Rejected: callers carry the key through each call, and a missed return drops it, so the wipe happens early and the next use fails.
- **General borrowing with `ref` parameters.** Rejected for this spec: it is a new language feature with its own spec, and it changes the checker, the interpreter, both native back ends and the formal model. It can come later, and a key can then use it without a change to this rule.
- **A `Secret<Bytes>` wiped at the last reference.** Rejected by ADR 0063.

## Consequences

- `oska-check` gets a move checker for one type, and the interpreter and native backends get a wipe at scope end, at a move into a consuming method, and on a panic.
- Every ML-KEM and ML-DSA private key is a `Key<N>`, and every crypto operation on it is a method of its algorithm's type. A generic helper over any key is not possible, and a helper over one algorithm is a method of it.
- The glossary entry for **Cryptographic key** points here.
- A key cannot be held by a task that outlives its owner, so `spawn` captures a key only by moving it.
