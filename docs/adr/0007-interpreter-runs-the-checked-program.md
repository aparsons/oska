# The interpreter runs the checker's checked program

`oska-check` produces a **checked program** as well as its report. A checked program is a lowered tree in which every name, method call, trait dispatch, and `?` conversion has already been resolved. The interpreter (`oska-run`) executes only checked programs. `oskac run` refuses to start if the checker reports any diagnostic.

## Why

The checker decides what every call means, and it is the security boundary for capabilities and trust. An interpreter that walked the syntax tree would have to re-implement name resolution, method lookup, trait dispatch, and `From` conversions. That second copy could drift away from the first, so the program that runs would not be the program that was checked. With one checked program, there is a single source of truth for what a call means.

## Considered options

- **Interpret the syntax tree directly.** Rejected because it duplicates the checker's resolution logic, and the two copies could disagree on what a call means.
- **Monomorphize generics in the checked program.** Rejected for now. The checked program keeps generic information. The interpreter dispatches generic trait calls by looking up the impl from the runtime type tag that every value carries. A compiled backend, such as WASM, can monomorphize from the same checked program later.

## Consequences

- Every backend consumes the checked program. The checked program's shape is internal to the toolchain, unlike the AST JSON export, so it may change freely.
- A body-less prelude function needs a runtime implementation in every backend. A test enforces that each one has one.

## Amendment: type arguments at run time (2026-12-28)

Amended 2026-12-28 for spec #1358 (post-quantum cryptography). It needs Adam's yes on the pull request, as the ADR 0071 amendment does.

### Why

ADR 0071 (amended) lets a trait declare lengths, so generic code can have a type whose length is `A.EK + B.EK`. Code that builds a value of that type from bytes, `Array.from_bytes` or `CryptoKey.take`, needs the number at run time. A length exists only in a type, and the interpreter ignores types, so until now such code could not be written without trusting a number the programmer supplies (`Array.from_bytes_unchecked_length`, an audit site). Adam chose to remove that trust: the compiler checks the number everywhere.

### Decision

The interpreter keeps a **type environment** for each call of generic code, and evaluates a length from it. Dispatch stays on runtime tags; only the types of the generics are added.

- A call of a generic function binds each of its generics to the call's type argument, with the caller's environment substituted into it. A function with no generics gets no environment, so a call of one costs what it did.
- A call through a trait (`Callee::Trait`) picks the impl by the receiver's tag, as before. The impl's own generics are then bound by matching the impl's target type against the receiver's static type, which every expression already records, with the caller's environment substituted into it. `self.first.keygen(r)`, with `self.first: A` and `A` bound to `MlKem768`, reaches the impl for `MlKem768` with nothing to bind; with `A` bound to `Hybrid<MlKem768, X25519>` it binds the impl's `A` and `B` to those two.
- The checked program gains `ExprKind::Length(Type)`, the length of a type as an `Int`. The checker emits it where `Array.from_bytes` or `CryptoKey.take` has a length that is not a literal. A backend substitutes its environment into the type, normalizes it (ADR 0071), and reads each associated length from the impl that gives it. The checked program carries a table of those impls and their values (`Program::lengths`).
- The native backend already monomorphizes. It substitutes at each instance, so `ExprKind::Length` is a constant there.

The two unchecked-length calls and the `*_width` methods of `std.kem` are removed. Nothing in the language takes a length on trust.

### Considered options

- **Pass every length as a hidden `Int` argument.** Rejected. A trait call is dispatched by the callee's impl, whose needs the caller cannot list: `Hybrid<A, B>.keygen` needs `A.KEYGEN`, which its caller does not have. Passing the types is what makes the callee able to ask.
- **Tag each value with its full type.** Rejected. It costs memory on every value of every program, for a need that only generic code has.
- **Keep the audited unchecked calls.** Rejected by Adam on a card (2026-12-28).

### Consequences

- ADR 0007's rejection of monomorphization stands: generics are still checked and run once. What changes is that the interpreter ignores types only outside generic code.
- A call of generic code costs more in the interpreter: an environment is built for it. The cost is measured on `scripts/bench-native.sh` before and after, and recorded in `docs/design.md`.
- `Program` gains `lengths`, and `ExprKind` gains `Length`; the core IR (ADR 0018) refuses `Length` until it joins Oska Core in a new version.
- Every backend must evaluate `ExprKind::Length`. A test runs `std.kem`'s fixtures on both.
