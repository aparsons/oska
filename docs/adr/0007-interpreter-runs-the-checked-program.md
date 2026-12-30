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

The checker **specializes** the functions that need a length, so no backend has to know a type at run time.

- The checked program gains `ExprKind::Length(Type)`, the length of a type as an `Int`. Lowering emits it where `Array.from_bytes` or `CryptoKey.take` has a length that is not a literal.
- A function is *length dependent* when it holds a `Length`, calls a length-dependent function, or calls a trait method that a length-dependent impl defines. A pass over the checked program (`program/specialize.rs`) gives each length-dependent generic function one copy for each instantiation that a non-generic function or a test reaches. In the copy the type arguments are put in its types, each `Length` becomes a number (ADR 0071's arithmetic, with each associated length read from the impl that gives it), and a trait call becomes a call of the impl for the receiver's type, as the native backend already resolves it. A generic function that nothing calls any more is removed.
- Every other function runs as it did. A program with no `Length` is not changed, and neither backend changes: the interpreter still dispatches on runtime tags and ignores types, and the native backend still monomorphizes. A backend refuses a `Length` that is left, which only an uninstantiated generic function holds.

The two unchecked-length calls and the audit kind `unchecked_length` are removed. Nothing in the language takes a length on trust: `Array.from_bytes` and `CryptoKey.take` check the byte count against the type's length in every instance. `std.kem` keeps its `*_width` methods, as cut points only; a wrong one makes the hybrid return `Size`.

### Considered options

- **Pass every length as a hidden `Int` argument.** Rejected. A trait call is dispatched by the callee's impl, whose needs the caller cannot list: `Hybrid<A, B>.keygen` needs `A.KEYGEN`, which its caller does not have.
- **An interpreter type environment** (types bound per call, lengths read from it). Rejected. It adds work to every call of generic code and a second implementation of the length arithmetic in each backend, for the same result as specializing once at check time.
- **Tag each value with its full type.** Rejected. It costs memory on every value of every program.
- **Keep the audited unchecked calls.** Rejected by Adam on a card (2026-12-28).

### Consequences

- ADR 0007's rejection of monomorphization stands for the interpreter in general: generics are still checked and run once. Only the functions that depend on a length are copied, and only for the instantiations a program reaches.
- No run-time cost. The interpreter baseline (`scripts/bench-native.sh 3`, x86_64, 2026-12-28) is loop 544 ms, text 39, bulk-text 14, lists 414, recursion 426, array 129; none of those programs holds a `Length`, so none changes.
- The copies appear in the checked program (`<Type as Trait>.method<Args>`), so a tool that lists functions lists them for a program that has length-dependent generics.
- `ExprKind` gains `Length`; the core IR (ADR 0018) refuses it until it joins Oska Core in a new version.
- A fixture runs `std.kem`'s hybrids, including a hybrid of hybrids, on both backends.
