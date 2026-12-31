# Oska checker report

`oskac check [path | -] [--format=json] [--release]` type-checks a file, a package directory (the current one with no path) or one module on standard input (`-`) against the embedded prelude. The rules it enforces are in the "Type checking" section of [`design.md`](design.md). This page describes what it prints. The codes `oskac run` reports, its refusals and panics (`P`-codes), are in [`runtime.md`](runtime.md).

The exit code is non-zero when there are diagnostics. Without `--format=json`, diagnostics go to stderr and the authority report to stdout, one function per line, such as `fn main: Stdout (io), FsRead (fs)` or `fn add: pure`. Each function's attenuations follow it, indented, such as `  prog.osk:5:5: FsRead -> DirRead: restrict_to "docs" (bytes 88..112)`. One line per audit site comes last, such as `prog.osk:3:5: audit: assume_trusted (bytes 52..73)`.

Every diagnostic, attenuation and audit line starts with its **location**, `path:line:col`, which editors and terminals jump to: the path of the file it is in, then the 1-based line and column (in characters) where its span starts, such as `prog.osk:2:9: error[E0200]: ...`. For a single file the path is as given on the command line; in a package it starts from the current directory, the package directory as given followed by the file's path in the package, such as `shop/src/util/text.osk` for `oskac check shop` (JSON keeps the package-relative `src/util/text.osk`). The byte span follows, within that file.

An **attenuation** is a call of one of the prelude's attenuation methods (`restrict_to`, `restrict_to_file`, `restrict_to_loopback`, `read_only`, `write_only`, `connect_only`, `listen_only`, `limit`, `with_lock`) on a built-in capability, or a narrowing of a `std.store` handle (`read_only`, `scope`, `inbox`). The report lists each one under the function it is in (a closure's belong to the function around it; a test's under `test "<name>":`, with the name written as an Oska string, which is also its JSON `function`; a test with an empty name is `test at line <n>`), with the capability kind it narrows from and to, and its root:

- `restrict_to "docs"` has a **literal root**: a string literal, a module constant holding one, or `Path.new` of either. Narrowing a directory capability gives the path relative to its own root, as written.
- `restrict_to computed at runtime` has any other root: a variable, an interpolated string, `Path.from(untrusted)`. In JSON its `root` is `null`.
- `read_only` and `write_only` take no root, so they show none.

A method called qualified by its type is listed the same way: `FsRead.restrict_to(read, "/etc")` is `FsRead -> DirRead: restrict_to "/etc"`. A method taken as a function value, as in `let narrow = FsRead.restrict_to`, is listed where it is named, with its root computed at runtime. Audit sites follow the same rule: `String.assume_trusted(text)` and `let vouch = String.assume_trusted` are each a trust assertion.

A reviewer reads a program's filesystem reach straight from these lines: `FsRead -> DirRead: restrict_to "docs"` and `FsWrite -> DirWrite: restrict_to "_site"` mean the program reads `docs` and writes `_site`. Whole-filesystem access shows as `restrict_to "/"`.

Type and trait names in signatures and declarations are resolved, declarations are checked (`cap`, `main`, capitalization, recursive types, and where a `Scope` may appear), functions, methods, and impls are checked for duplicates, and under `--release` every body is scanned for `dbg(...)` and `todo()`, no contract may be vacuous (`E0361`–`E0364`), every capability-bearing parameter must be used, and every capability-bearing field of a `cap struct` must be read somewhere in the program (unused authority, `E0296` and `E0297`). A `use` must name a `std.*` module that exists (`E0294`, `E0295`); see [`std` modules](#std-modules) for which do. In a package, `use pkg.a.b` imports the module `src/a/b.osk` and binds `b`, and `use pkg.a.b.{X, y}` imports its items by name; only items marked `pub(pkg)` or `pub` can be used from another module (`E0203`–`E0208`). The modules are checked as one program, so every other rule holds across the whole package; a message names an item as code in the message's module writes it: plainly in its own module, and by its module path elsewhere, as `util.text.shout`. The authority report names every function absolutely, starting with `pkg.`, as `pkg.util.text.shout`. Function, method, constant, and test bodies are type-checked with local, bidirectional inference: `let` types come from initializers, the expected type flows into literals, generic constructors, and closures, and an expression that fails gets an error type so it causes only one diagnostic.

Text carries a trust flag (ADR 0006). `Untrusted<String>` is untrusted text; plain `String` is trusted. Text from outside the program is untrusted: `DirRead.read_to_string`, `FileRead.read_to_string`, `Stdin.read_line`, `Env.get`, and `Args.get` return it. Trusted text may be used wherever untrusted text is accepted, so a data position such as `Stdout.println` or `Path.from` takes both; untrusted text is never accepted where trusted `String` is required (`E0300`). A validator vouches for text it has checked with `.assume_trusted()`, which returns trusted `String`; each call is a trust assertion, listed in the report's `audit` array. `Bytes` carries the same flag: `DirRead.read_bytes`, `FileRead.read_bytes` and `Connection.receive_bytes` return `Untrusted<Bytes>`, the byte writes (`write_bytes`, `send_bytes`) take it, untrusted bytes are never accepted where trusted `Bytes` is required (`E0300`), and `.assume_trusted()` on them returns trusted `Bytes` and is listed in `audit` too. Every `Bytes` operation follows trust: bytes or text it gives are untrusted when its receiver or a `Bytes` or `String` argument is, so `to_text()` of untrusted bytes is `Option<Untrusted<String>>` and `to_bytes()` of untrusted text is `Untrusted<Bytes>`; a mutating method that adds untrusted bytes makes its receiver untrusted; the integers and `Bool`s it gives are trusted. `Untrusted<...>` marks text and bytes only (`E0320`).

Text and bytes carry a second flag, a classification (ADR 0029): `Public < Internal < Confidential < Restricted`, written `Classified<String, Confidential>` or `Classified<Bytes, Internal>`. Plain `String` is `Public`. The flag is independent of trust, so `Untrusted<Classified<String, Confidential>>` is both. A value flows into a slot of the same or a higher classification, never a lower one (`E0321`). Every prelude text or byte operation gives its result the highest classification of its inputs, a list, map, struct, option or generic keeps the flag of what it holds, and interpolation joins the holes. The `Int` and `Bool` results of inspecting classified text (`len`, `contains`, `parse_int`) are unclassified, so an implicit flow such as `if name.contains("x") { ... }` is not tracked, and neither are timing or termination channels. Classification is erased after checking, so both backends behave the same. A sink has a ceiling, `Public` by default: `Stdout.println`, `Stderr.println`, `dbg` and the prompt of a `std.llm` `Model` (`Model.ask`, instructions and data) refuse text or bytes above it (`E0323`); `Model.restrict_classification(Public)` attenuates a ceiling and a higher level would raise it (`E0330`). `std.llm` checks but has no runtime yet (`E0371`). A `HostConnect` and its connections have a ceiling too: `Connection.send` and `send_bytes`, and `HostConnect.exchange_datagram` for its message, refuse text or bytes above it (`E0328`). It is part of the capability's type, `HostConnect<Internal>`, `Public` when not written; a capability flows into a slot of the same or a lower ceiling, never a higher one, and `host.restrict_classification(Internal)` lowers it, never raises it (`E0329`). Only code that holds a `Declassify` capability lowers a classification: `main` takes `declass: Declassify` like any capability and passes it down, and `declass.lower(value, Public)` returns the value at the level written (`Public`, `Internal`, `Confidential`, `Restricted`, or `ClassLevel.Public`), lowering every text and byte value in it, with its trust unchanged. A function that was not handed one has no `declass` to call (`E0221`), and a capability cannot be made in code. Every `lower` call is an audit site of kind `lower` in the report's `audit` array, and `oskac audit` lists each one. A `Declassify` that nothing uses is `E0296` under `--release` (ADR 0016). `lower` is the identity at run time, so both backends print the same. The authority report names a ceiling above `Public` in the capability's entry (`HostConnect<Internal>`, plain `HostConnect` for `Public`) and lists each function that holds `Declassify`; the authority baseline records both. Raising a ceiling, or a function newly holding `Declassify`, is a widening that `oskac check --baseline` refuses (exit 3) until a reviewer approves it with `--update-baseline`; lowering a ceiling is a narrowing. A manifest `[approved]` list may name `HostConnect<Internal>` too. The report is evidence for a self-assessment (ADR 0017), not a certification. `Classified<...>` marks text and bytes only (`E0322`).

`Env.secret` returns a `Secret<String>`, which code cannot construct itself, nor make with `Secret.new` (`E0271`). A secret cannot be interpolated, nor can a value that holds one (`E0350`). It is not `Eq`, so `==` and `!=` on one are errors (`E0351`); compare it with `.constant_time_eq(text)`, which takes trusted or untrusted text, or with another secret through `.constant_time_eq_secret(other)`, which exposes neither. It is not `Display`, so it cannot be printed (`E0352`). `.to_bytes()` gives its UTF-8 encoding as a `Secret<Bytes>`, such as an HMAC key, and is not an exposure. The only way to read its value is `.expose()`, which returns trusted text; each call is a secret exposure, listed in the report's `audit` array.

Secret integers (`Secret<U8>`, `Secret<U32>`, `Secret<U64>`), `Secret<Bool>` and `Secret<Bytes>` are made with `Secret.new(value)`, which is not an audit site: adding secrecy never weakens a guarantee. `Secret.new` makes these five types only (`E0223` for any other, `E0357` for a `Float`: `Secret<Float>` is refused everywhere, because float arithmetic is not constant-time on common hardware). `expose()` is the only way out of any secret, and every call is listed in `audit`. On secret integers `+`, `-` and `*` wrap, and `& | ^ ~ << >>`, `rotl` and `rotr` work as on the public type; a public operand of the same type, a literal included, joins to a secret result. A shift or rotation amount must be public (`E0355`). Secret integers widen with `to_u32` and `to_u64` and narrow with `wrapping_to_u8` and `wrapping_to_u32`; there is no checked narrowing, which would panic on a secret. `ct_eq` compares two secret integers into a `Secret<Bool>`, which combines with `and`, `or`, `xor` and `not`, and `c.ct_select(a, b)` picks `a` when `c` holds and `b` otherwise, between two secret integers, `Secret<Bool>`s or `Secret<Bytes>`; it evaluates both (`E0223` for any other type). `Secret<Bytes>` has a public `len`, and `at`, `slice` and the 32- and 64-bit endian reads at public offsets, with secret results; `push`, `append` and the endian pushes take secrets; it compares with `constant_time_eq(bytes)`, which takes trusted or untrusted bytes, and `constant_time_eq_secret(other)`. Like `Bytes`'s, its operations follow trust: a secret of untrusted bytes gives untrusted results. No value of a secret can decide a branch (`E0353`), a memory address (`E0354`), a variable-time instruction or a panic (`E0355`), or an ordering (`E0356`), so no operation on a secret takes a path, reads memory, or panics depending on its value. The rules follow the types, so they hold through a generic function's result, a closure, a struct field, and a `List` element.

Untrusted-ness carries through every route. Prelude text operations are trust-polymorphic: the prelude marks each with `#[follows_trust]`, an attribute only the prelude may write. Each call gets a fresh trust variable that its receiver and text arguments join into, and every text type in its result has that trust, so `untrusted.trim()` and `untrusted.lines()` are untrusted while `untrusted.len()` and `untrusted.contains("x")` are trusted `Int` and `Bool`. Any other function's receiver is checked like an argument. An interpolated string is untrusted when text in any hole is, and every hole must be `Display` (`E0265`). Inside a generic body, text that comes from a type parameter is untrusted: interpolating a `T`, and the text result of a call on a `T` receiver or with a `T` argument. A generic function or trait method also follows the trust of its type arguments at each call: when the result holds a fixed `String` and what any generic (or `Self`, in a qualified trait call) is instantiated with holds untrusted text, that text in the result is untrusted, so `fn show<T: Display>(x: T) -> String` cannot launder an untrusted `x`. An impl method may return trusted text where its trait declares `Untrusted<String>`. The `message` of `IoError`, `SqlError`, and `ProcError` is untrusted, and so is their text: a struct or enum **holds untrusted text** when a field is untrusted text or a type that holds it, at any depth, and such a value turns into untrusted text wherever it becomes text. That covers interpolating it, a generic's type argument, `Self` in a qualified trait call such as `Display.to_string(e)`, and a method of a prelude or `std` type, such as `e.to_string()` or `IoError.to_string(e)`, whose body the checker cannot see. A method the module declares is checked against its own signature, so its `to_string(self) -> String` cannot return `self.cause.to_string()` for an `IoError` field without `.assume_trusted()`. `==` and `!=` compare text of either trust, and a trait impl for `String` covers both. Where values meet, trusted and untrusted text join to untrusted rather than conflicting: `if` and `match` branches, the arguments of a generic function for one type parameter, and the elements of a list. Inference variables are solved to trust variables, and the checker keeps every flow between them, so text that has already been used where trusted `String` is required rejects untrusted text that arrives later, as with `names.push(arg)` after `greet(names.get(0)?)`. A mutating (`var self`) method's receiver takes back what the method writes into it, so `names.push(arg)` on a `var names: List<String>` rejects untrusted `arg` too.

Contract clauses are type-checked here, and evaluated by the runtime on every call (`P0006`, `P0007`: see [the runtime reference](runtime.md)). `requires` and `ensures` conditions must be `Bool` (`E0281`), they see the parameters (and `self`), `ensures |r|` binds `r` to the return type, and a contract may call only pure functions (`E0280`). That covers what an operator dispatches to as well: `==` and `!=` call an `Eq` impl, an interpolation hole calls a `Display` impl, and a `?` inside a closure may call a `From` impl, so each is judged as a call with the operands' types. A `?` or `return` directly in a clause is an error (`E0282`), because a condition has no function to leave. A trait method's contract is checked even without a body, and it binds every impl of the method: a method of `impl Trait for Type` declares no contract of its own (`E0218`), and neither does `main` (`E0219`), which nothing calls.

Inside a generic body a type parameter is never capability-bearing and never holds a `Scope`, because nothing is known about it. (The authority report is the exception: it lists a parameter of a bounded type parameter as authority-carrying, `generic T (param)`, because the function can perform effects through it; see [Report](#report).) Three things rely on that, so each records what it **assumes of the type parameter**, and every instantiation of the parameter must keep it (`E0274`):

- A contract that uses a value of type `T`, by calling a method on it, passing it on, comparing it, or interpolating it, assumes `T` is not capability-bearing: otherwise the contract could perform an effect.
- A closure that captures a value of type `T` (or one holding a `T`, such as an `Option<T>` or a closure that captured one) and is used as a plain `fn`, by flowing into a plain `fn` slot or being called in a contract, assumes the same: otherwise a plain `fn` would carry authority. A closure used only where a `cap fn` is accepted, such as `spawn`'s task, assumes nothing.
- A closure that captures a value of type `T` and is not scoped assumes `T` holds no `Scope` handle: otherwise the closure could outlive the handle's `scope` block. This is conservative: it holds even for a closure that never leaves its body.

A trait's `Self` is a type parameter too, so a trait whose contract uses `self`, or whose default method keeps `self` in a plain `fn`, cannot be implemented for a capability-bearing type. The assumption is checked at a call of a generic function or method (for its own generics and its impl's), where a bound is satisfied through a generic impl, and at an impl of the trait. A generic that instantiates another with its own parameter passes the assumption on, so `fn outer<U: Speak>(x: U) -> Int { check(x) }` cannot be called with a `Stdout` either when `check`'s contract calls `x.ok()`.

A `test` body sees one built-in value, `t`, of the type `TestContext`, which is declared in `std.test` (ADR 0052). A test needs no `use` to write `t`; a helper that takes `t` writes `use std.test.{TestContext}`. Its fields are stand-in capabilities: `t.fs` (an in-memory `Fs`), `t.clock` (a fixed `Clock`), `t.random` (a seeded `Random`), `t.stdout` (a recording `Stdout`), `t.budget` (a `Budget` of 100000 tokens and 100 calls), and `t.approver` (an `Approver` that answers from the test's script). Its methods are the assertions `t.assert(cond)`, `t.assert_eq(actual, expected)`, `t.assert_ne(actual, other)`, `t.fail(message)`, and `t.assert_snapshot(value)`, which compares the value with a stored snapshot (`docs/runtime.md`, Snapshots), and `t.printed()` returns the lines printed to `t.stdout`; `t.answer_approval(yes)` scripts `t.approver`'s next answer and `t.approvals_asked()` returns the questions it was asked. An `#[integration]` test gets the same `t`; the runtime decides which capabilities are real. A test produces no value, so its last expression is a statement like the others.

## Report

```json
{
  "diagnostics": [
    {"code":"E0200","message":"unknown type `Strng`; did you mean `String`?","path":"prog.osk","span":{"start":8,"end":13},"line":1,"column":9,"end_line":1,"end_column":14,"severity":"error","url":"https://oskalang.dev/codes/E0200","fix":{"message":"replace with `String`","edits":[{"span":{"start":8,"end":13},"replacement":"String"}],"applicability":"maybe"},"related":[],"suggestions":[]}
  ],
  "functions": [
    {"name":"count_lines","authority":["FsRead"],"via":[{"param":"fs","capabilities":["FsRead"]}],"pure":false},
    {"name":"Logger.log","authority":["Stdout"],"via":[{"param":"self","capabilities":["Stdout"]}],"pure":false},
    {"name":"add","authority":[],"via":[],"pure":true}
  ],
  "audit": [
    {"function":"count_lines","kind":"assume_trusted","path":"prog.osk","span":{"start":412,"end":430}}
  ],
  "attenuations": [
    {"function":"count_lines","method":"restrict_to","path":"prog.osk","span":{"start":150,"end":176},"source":"FsRead","result":"DirRead","root":"docs"}
  ],
  "contracts": [
    {"function":"count_lines","kind":"requires","path":"prog.osk","span":{"start":96,"end":112},"status":"runtime-checked"}
  ],
  "contract_counts": {"runtime-checked":1,"proved":0,"counterexample":0},
  "verdict": "ok"
}
```

- **`path`**, on every diagnostic, audit site and attenuation: the file the entry is in. For a single file it is the path as given on the command line, such as `prog.osk`; in a package it is relative to the package, such as `src/util/text.osk`. The entry's `span`, and a fix's edits, are byte offsets within that file. Entries are listed file by file, and in source order within a file.
- **`diagnostics`**, in source order. Each uses the same object as parser diagnostics (see [`ast.md`](ast.md)): `code`, `message`, `path`, `span` (byte offsets), and `fix` when the repair is unambiguous. A parse error is reported alone for its file, with that file's `functions`, `audit` and `attenuations` empty.
- **`contracts`**: one entry per `requires` and `ensures` clause of a function, `impl` method or trait method, in source order, with its `function` (named as in `functions`), `kind` (`requires` or `ensures`), `path` (when the file is named) and `span` (the clause, keyword and condition), and its `status`. A trait's contracts are listed once, on the trait method, because every impl is bound to them. [ADR 0045](adr/0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md) fixes the three statuses: `runtime-checked` (evaluated each time the function runs, and kept in `--release`), `proved` and `counterexample`. **Only `runtime-checked` is produced today**: there is no prover, and `proved` and `counterexample` are reserved so that adding one later does not break a tool that reads the report. A tool must accept all three.
- **`contract_counts`**: an object with the three status names as keys and the number of contracts with each status as values, all three always present, so a CI job can diff the counts.
- **`functions`**: one entry per function, `impl` method and trait default method, in source order. The report is produced even when there are diagnostics.
  - `name`: the function's name, `Type.method` for a method of an inherent `impl`, or `<Type as Trait>.method` for a method of `impl Trait for Type`, so that an inherent method and a trait method of one name are told apart. A generic trait carries the impl's arguments, as in `<AppError as From<IoError>>.from`, so two impls of one trait are told apart too. A generic type carries its arguments, as in `<Pair<Int> as Show>.show` and `<Pair<String> as Show>.show`, so two impls of one trait for two instances of one type are told apart as well. In a package, `pkg.` and the module path come first, so functions of one name in two modules are told apart, and no name reads as a `std` one, even in a module named like a `std` module: `pkg.util.text.shout`, `pkg.main.main`, `pkg.html.text`. A method is named by its type's module, wherever its `impl` is: `pkg.shapes.Square.area` for an `impl shapes.Square` in `src/main.osk`. A trait method names the type and the trait by their keys, and a prelude one plainly: `<pkg.shapes.Square as Display>.to_string`, `<Int as pkg.geo.Area>.area`. So no two functions share a name; the module paths `pkg.…`, `std.…` and `main.…` are reserved (`E0410`), so no module can take another's names.
  - `package`: for a function of a dependency, the package and version it comes from, such as `github.com/acme/text@1.2.0`; absent for a function of the package being checked. The human report ends the line with it in brackets, as in `pub fn pkg.text.strings.twice: pure [github.com/acme/text@1.2.0]`. A dependency's file in a `path` is named by package, version and path, such as `github.com/acme/text@1.2.0/src/strings.osk`.
  - `pub`: `true` for a function or method declared `pub`, part of its package's API; absent otherwise. The human report starts its line with `pub `, as in `pub fn shapes.unit: pure`.
  - `authority`: the built-in capabilities the function can reach, in order of first appearance, without repeats. `cap` types are expanded through their fields, and type arguments are expanded, so `List<Stdout>` reaches `Stdout`. Each capability is reported by its own name: an attenuation to a directory shows as the directory capability it gives, such as `DirRead`.
  - `via`: each capability-bearing parameter and the capabilities it supplies, in parameter order. A method's receiver appears as `self`. A `cap fn` parameter is listed with no capabilities, because a closure's capabilities are not written in its type; it still makes the function impure.
    - A parameter whose type is or holds a bounded type parameter, such as `tools: T` or `all: List<T>` in `fn run<T: Toolset>`, is listed too, with the type parameters in `generics`: `{"param":"tools","capabilities":[],"generics":["T"]}`. Its type argument may be capability-bearing, and the bound gives the body methods to call on it, so the function can perform effects through it. The human report shows it as `generic T (tools)`. An impl's type parameters count for its methods, and a trait's `Self` counts for its default methods (`generic Self (self)`), since `Self` is bounded by the trait. An unbounded type parameter has no methods to call, so it is not listed. `generics` is absent when there are none.
  - `pure`: `true` when no parameter, the receiver included, is capability-bearing or holds a bounded type parameter.
  - `toolset`: on the `call` method of an implementation of `std.mcp`'s `Toolset` only, absent on every other entry. It lists each tool's own authority, so a reviewer sees each tool's blast radius, not the union of all of them, as in `{"split":true,"tools":[{"name":"read_note","arm":true,"authority":["DirRead"],"via":[{"param":"self.notes","capabilities":["DirRead"]}],"pure":false,"protocol_stream":false}],"default":{"name":null,"arm":false,"authority":[],"via":[],"pure":true,"protocol_stream":false},"arms_without_spec":[],"specs_checked":true}`. The human report lists the tools on indented lines under `call`'s, as `  tool "read_note": DirRead (self.notes)`.
    - `split`: `true` when `call`'s body is a `match` on its name parameter whose arms are string literals, unguarded, and a final `_` or binding arm. Each literal arm is one tool. A tool reaches the capability-bearing fields of `self` its arm uses (`via` names each as `self.notes`), those that the methods of the same type it calls on `self` use, transitively, and those that statements before the `match` use. A field given to a function is a use of that field; any other use of `self`, such as passing it whole, reaches all of it (`self`). A `let` before the `match` that rebinds the name parameter makes the toolset not split.
    - `default`: the default arm of a split `call`, which runs every name with no literal arm, as an entry with a `null` name; `null` when not split. The human report shows it as `  default arm: pure`.
    - When `split` is `false`, `tools` holds one entry with a `null` name for the whole toolset, with all of `self`'s authority; the human report shows it as `  tools (not split per tool): DirRead, Stdout (self)`. The report is never more precise than the code.
    - When `specs` returns a list literal of `mcp.ToolSpec.new` calls, perhaps followed by `.with_title(...)`, whose names are string literals, a spec with no arm is listed as a tool with `"arm":false`, with the default arm's authority, which runs it (the human report adds `; no arm: runs the default arm`), and `arms_without_spec` names each arm no spec names (the human report adds `  note: arm "shout" has no spec`). `specs_checked` says whether that check ran; when a split toolset's `specs` has another shape, it is `false` and the human report says so in a note. These are report notes, not diagnostics.
    - `protocol_stream`: `true` when the tool reaches `Stdout`, which an MCP server's protocol owns: whatever the tool prints can corrupt its framing. The human report adds `; writes to the protocol stream (Stdout)`.
    - The checked program carries each tool's capabilities (`Program::toolsets`), and a tool the report does not split out gets the whole toolset's, so a server can derive a tool's annotations from them.
- **`audit`**: every **audit site**, in source order. It is always present, and is `[]` when there are none.
  - `function`: the function the call is in, named as in `functions`, or the test it is in, labelled as for an attenuation (`test "<name>"`, or `test at line <n>`). A closure's audit sites belong to the function around it. The authority diff (`oskac check --baseline`) counts audit sites per function and kind.
  - `kind`: what the call does. `assume_trusted` is a **trust assertion**: `.assume_trusted()` turns untrusted text into trusted text, as a validator does. `expose` is a **secret exposure**: `.expose()` reads a `Secret`'s value. `lower` is a **declassification** (`Declassify.lower`). `scope_sched` is a `scope(sched)`, and `scope_in_order` is a note for a `scope` with no `Sched` that spawns a task that captures a capability. `store_mode_sealed`, `store_mode_authenticated`, `store_mode_plain` and `store_mode_computed` are a store opened with a mode (the last when the mode is not a literal).
  - `span`: the whole call expression, such as `s.assume_trusted()`.
- **`attenuations`**: every call that narrows a capability, in source order. It is always present, and is `[]` when there are none. The entries come from the prelude's attenuation methods, so a new capability kind with such a method appears with no change to the checker.
  - `function`: the function the call is in, named as in `functions`.
  - `method`: `restrict_to`, `restrict_to_file`, `restrict_to_loopback`, `read_only`, `write_only`, `connect_only`, `listen_only`, `limit`, `with_lock`, `scope` or `inbox`.
  - `source` and `result`: the capability kinds before and after, such as `FsRead` and `DirRead`.
  - `root`: the root as a string when it is a literal or a module constant, and `null` when it is computed at runtime or the method takes none (such as `read_only` or `listen_only`). The human report tells the two apart.
  - `span`: the whole call expression, such as `read.restrict_to("docs")`.
- **`notes`**: informational notes, in source order, each the same object as a diagnostic with `"severity":"note"`. The key is present only when there is a note, so a report without one is unchanged. A note refuses nothing: it is no diagnostic, so it never changes the exit code or the `verdict`. Today the only note is `E0298`, the hole note of a `todo()` in a normal check; a check with `--release` makes none. The human report prints each after the diagnostics, on standard error, as `path:line:col: note[E0298]: ...`.
- **`verdict`**: always the last key, and the same answer as the exit code: `ok` (0), `diagnostics` (1), `widened` (3), when the program checks but its authority goes past the baseline given with `--baseline` or the grant given with `--grant` (a function widened or became impure, a new audit site, or a new kind), `weakened` (3), when the [weakening guard](guide/cli-reference.md#weakening-guard) (`--guard`) reports something, or `unauthorized` (3), when a policy key is configured and the signed [authority policy](guide/cli-reference.md#policy-enforcement) does not cover the program or does not verify. With `--baseline` or `--grant` the `authority_diff` comes just before it, and a `policy` object between them says `verified`, `unauthorized` or, for `--baseline`, `--update-baseline` or `--grant` with no key, `advisory`. See the [CLI reference](guide/cli-reference.md#authority-baseline).

## Agent queries

`oskac context`, and the four commands that follow it (`obligations`, `effects`, `explain-type`, `verify`), answer what an author or an agent needs to know without writing code and reading the errors (spec #1389). They share these conventions, which a parser can rely on:

- **Read-only.** A query changes no file (not `oska.lock` either), runs no program and uses no network. It checks the program as `oskac check` does and reads the result.
- **`--json`** prints the shape documented here; it means the same as `--format=json`. Without it the same facts print as text. A query works on a program that has errors, and reports what the checker could solve; its `errors` key says how many diagnostics the program has.
- **Fixed key order.** Keys come in the order the shape below lists them, and every key is always present, `null` or `[]` when it has nothing. Lists are in source order, or in the reference's order for `std` names, never in the order of a hash table.
- **No timestamps**, no absolute paths that the command line did not give, and nothing from the clock, the host or the run: two runs on the same files print the same bytes.
- **Layout.** One top-level object, one key per line; an array has one element per line, each element on a single line; a trailing newline. A span is `{"start":n,"end":m}`, byte offsets into the file `path` names.
- **Names** are the authority report's: `main`, `Type.method`, `pkg.util.text.shout`, so the outputs join on `name`.
- **A failed query** prints `{"ok":false,"error":"<kind>","message":"..."}` with exit code 2, plus the names the author may have meant.

### `oskac context --function <name> [path] [--json]`

`name` is a function's name as the authority report gives it, or the end of it when that is unambiguous (`main` for `pkg.main.main`). An unknown name is `unknown_function`, with the closest name as `suggestion` and every function as `functions`; an ambiguous one is `ambiguous_function`. The shape:

```json
{
  "command": "context",
  "function": "report",
  "path": "prog.osk",
  "at": null,
  "span": {"start":413,"end":650},
  "signature": "fn report(out: Stdout, name: String, count: Int) -> Int",
  "errors": 0,
  "parameters": [{"name":"count","type":"Int","span":{"start":464,"end":469}}],
  "locals": [{"name":"total","type":"Int","span":{"start":556,"end":561}}],
  "items": [{"name":"double","kind":"fn","type":"fn double(n: Int) -> Int"}],
  "imports": [{"path":"std.json","names":[]}],
  "prelude": [{"name":"Stdout","kind":"capability"}],
  "std": [{"module":"std.json","names":[{"name":"Value","kind":"enum"}]}],
  "capabilities": [{"name":"out","kind":"param","type":"Stdout","ceiling":null,"from":null}],
  "contracts": [{"function":"double","applies":"callee","kind":"requires","text":"requires n >= 0","status":"runtime-checked"}],
  "holes": [{"span":{"start":642,"end":648},"expected":"Int","names":["count","total"],"capabilities":["out: Stdout"]}]
}
```

- `function`, `path`, `at`, `span`, `signature`: the function, the file it is written in, the position asked for (`null` for `--function`; see below) and the function's whole declaration.
- `errors`: the number of diagnostics of the program.
- `parameters`: the receiver and the parameters, in order, with their types as written. `locals`: every `let`, `for`, closure and pattern name in the body, in source order, with its solved type, or `null`; a name may be in scope in part of the body only.
- `items`: the declarations of the function's module, in source order: `kind` is `fn`, `method`, `const`, `struct`, `enum` or `trait`, and `type` is a function's signature or a constant's type, `null` for a type. A function is named as the authority report names it.
- `imports`: each `use` of the module, with the names of its brace group.
- `prelude`: the functions, types, traits and capabilities every program can use. `std`: the same for each `std` module the module imports, as the API reference (`oskac doc`) names them.
- `capabilities`: each parameter or local that holds authority. `ceiling` is the classification ceiling the type carries: `Public` for a `HostConnect`, the level for `HostConnect<Internal>`, `null` for a type with none. `from` is the expression a local was made from, as written, such as `read.restrict_to("docs")`.
- `contracts`: the function's own `requires` and `ensures` (`applies` is `self`), then those of each function it calls, in the order of the first call (`callee`), with the clause as written and its status (ADR 0045).
- `holes`: each `todo()` in the function with the type it must give, the names of that type in scope and the capabilities in scope.

Without `--json` the text has the heading `function <name> (<path>, bytes <a>..<b>)`, the `signature:` line, and the sections `parameters`, `locals`, `items`, `imports`, `prelude`, `std`, `capabilities`, `contracts` and `holes`, each with one indented line per entry, or `none`.

### `oskac context [path] --at [file:]<line>:<column> [--json]`

The same object as `--function`, for the function that holds the position, with the names narrowed to those in scope there. `line` and `column` count from 1, the column in characters, as `oskac check` prints a location. `file` names the file of a package (`src/main.osk`, as the diagnostics give it) and is needed only when the package has more than one; for a single file it may be left out. `--function` and `--at` together are a usage error (exit 2).

- `at` is `{"offset":n,"line":l,"column":c}`: the position, with `offset` the byte offset into `path`. The text form adds an `at:` line after the heading.
- `locals` and the local entries of `capabilities` list only the names usable at the position: a `let` is in scope from the end of its statement to the end of the block that holds it, a `for` or closure name inside its body, a `match` binding inside its arm. A name bound later in the block, or in a block that has closed, is left out, and a name that an inner `let` shadows is listed once for each binding that is in scope. `parameters`, `items`, `imports`, `prelude`, `std` and `contracts` are those of the function, whatever the position, and `holes` lists every `todo()` of the function (each hole's `names` are the names in scope at that hole).
- Names are the authority report's, as for `--function`: `items`, `contracts[].function` and `function` join with `oskac check --format=json`.
- A position that is in no function (an item's header, a comment between items) is `not_in_function`, with every function as `functions`. A file the package lacks is `unknown_file` with `files`; a line or column past the end of the file, or several files with no `file`, is `bad_position`. All exit with 2.

### `oskac obligations [path] [--json]`

What is still open before `oskac check --release` passes. It checks the program as `--release` does and turns each of its diagnostics into one entry, so the list is empty exactly when `oskac check --release` exits 0, and the two cannot disagree. It exits 0 either way. The shape:

```json
{
"command":"obligations",
"count":1,
"obligations":[
    {"kind":"todo","code":"E0293","path":"prog.osk","span":{"start":507,"end":513},"message":"`todo()` is not allowed in a release build; finish this code first","detail":"Int","next_step":"replace `todo()` with code that gives a value of type `Int`; ...","needs_human":false}
  ],
"requires":[
    {"kind":"requires","callee":"step","requires":"requires n > 0","path":"prog.osk","span":{"start":688,"end":692},"next_step":"make `n > 0` hold at this call: establish it before the call, or check it where the call is"}
  ]
}
```

- `kind`: `todo` (`E0293`), `unused_capability` (`E0296`, `E0297`), `missing_match_arm` (`E0253`), `debug_call` (`E0216`), `untrusted_value` (`E0300`), `needs_declassify` (`E0321`, `E0323`, `E0328`), or `error` for any other diagnostic of the release check, so a program refused for another reason is never listed as done.
- `code`, `path`, `span`, `message`: the diagnostic the release check reports.
- `detail`: the type a `todo()` must give, the patterns a `match` leaves out, otherwise `null`.
- `next_step`: what to do, one line. It never names `assume_trusted` or `Declassify` (ADR 0079).
- `needs_human`: `true` when only a person may settle the entry and an agent must not apply a repair. `true` for `needs_declassify` (a place that needs a lowered classification, ADR 0029) and `false` for every other kind. A `needs_declassify` entry is a request for a person and is never offered as a repair; its `message` and `next_step` never name `Declassify` and never offer a repair: the `message` is the diagnostic's statement of what is wrong, cut before its advice (a test fails if a diagnostic is reworded so that advice slips through, and the `message` then falls back to the code alone).
- `untrusted_value`: untrusted text or bytes reaches a position that needs trusted ones. ADR 0079 has the fitting `std.validate` validator named first, but `std.validate` (spec #1308) is not built, so the entry has no suggested validator and its `next_step` says so. Once it exists the validator goes in `detail`. The `message` is the diagnostic's without its offer of a trust assertion: a new trust assertion is a widening that a person approves (ADR 0079).
- `requires`: one entry for each `requires` clause of each function a call in the program meets: `kind` (always `requires`), the `callee` (named as in the authority report: `pkg.util.step` for a function of another module, `Type.method` for a method, resolved from the call's definition, so a same-named function in another module is not mistaken for it), the clause as written, the call's `path` and `span` (the callee's name), and a `next_step` (establish the clause before the call). It is kept apart from `obligations` because it is no open obligation. A `requires` is checked when the function runs, so it is not an open obligation: `oskac check --release` passes with it, and `count` and `obligations` stay empty exactly when it passes. `requires` is `[]` when no call has one.

Entries are in source order. Without `--json` the text has one line per entry and a `next:` line under it, or `no open obligations`; a `call NAME (bytes A..B) must meet: CLAUSE` line follows for each `requires` entry.

### `oskac explain-type <Type> [path] [--json]`

`Type` is a type's name: a type of the program, a prelude type, a primitive, or a `std` type. A bare name finds the program's type first, then the prelude's, then a primitive, then `std`'s; a name written with its module (`std.sql.Db`, `pkg.main.Note`) picks that module's. Two types of one module level with the same bare name are `ambiguous_type`, with every candidate, qualified, as `types`. A name that is no type is `unknown_type`, with up to five close names, nearest first, as `suggestions` (`[]` when none is close). With no `path` and no package in the current directory, the toolchain's types are still explained. The shape:

```json
{
  "command": "explain-type",
  "type": "Note",
  "origin": "user",
  "module": "pkg.main",
  "path": "src/main.osk",
  "span": {"start":327,"end":414},
  "kind": "struct",
  "errors": 0,
  "definition": "struct Note { pub title: String, pub body: Untrusted<String>, count: Int }",
  "description": "",
  "generics": [],
  "fields": [{"name":"title","type":"String","public":true}],
  "variants": [{"name":"Some","fields":"(T)"}],
  "methods": [{"name":"new","on":"Note","signature":"pub fn new(title: String) -> Note","public":true}],
  "traits": [{"name":"Describe","impl":"impl Describe for Note"}],
  "implemented_by": [],
  "capability": {"is_capability":false,"toolchain":false,"holds":[]},
  "trust": {"carries_flag":false,"fields":[{"name":"body","type":"Untrusted<String>","flow":"untrusted"}],"depends_on":[],"note":"..."},
  "classification": {"carries_flag":false,"ceiling":false,"fields":[{"name":"body","type":"Untrusted<String>","flow":"Public"}],"depends_on":[],"note":"..."}
}
```

- `origin` is `user`, `prelude`, `primitive` (a primitive type, or the `Untrusted` and `Classified` syntax) or `std`. `module` is `pkg.<module>` for the program's, `prelude`, `primitive`, or the `std` module's path. `path` and `span` are set for a type of the program, `null` otherwise. `kind` is `struct`, `enum`, `trait`, `capability` (a prelude struct marked `#[capability]`), `primitive` or `marker`.
- `definition`: the declaration as written, on one line. For a toolchain type it is the reference's signature, with its public fields only. `description`: the comment block above it, as `oskac doc` gives it.
- `fields`: a struct's fields (a toolchain type's public ones only; `name` is `null` for a positional field). `variants`: an enum's, with `fields` as written, `null` for a unit variant. Each is `[]` for the other kind.
- `methods`: the methods of the type's inherent `impl` blocks, in source order, with `on` the type the `impl` is written on (`Secret<U8>`); for a trait, its own methods. A toolchain type lists its `pub` methods. `traits`: each `impl Trait for Type`. `implemented_by`: for a trait, the types that implement it, as written; `[]` for any other type.
- `capability`: `is_capability` is true for a toolchain capability, a `cap` type, and a type that holds a capability; `toolchain` for a toolchain one (the kind only `main` is given); `holds` lists the built-in capabilities a value holds, as the authority report counts them.
- `trust` and `classification`: `carries_flag` is true for `String` and `Bytes`, the types that carry the flags. `fields` has one entry per field or enum variant payload the type shows (a toolchain type's public ones), `{name, type, flow}`, with `name` the field's name, its position for a positional field, or the variant's name. For `trust`, `flow` is `trusted`, `untrusted` (needs a validator to reach a trusted slot), `trusted and untrusted`, `no text`, or `depends on T` for a type parameter; a type is never called trusted while a field holds `Untrusted<..>`. For `classification`, `flow` is `Public` for text with no level written, `classified <Level>` for `Classified<String, Level>`, `ceiling <Level>` for a capability that carries a ceiling, `no text`, or `depends on T`. `depends_on` lists the type parameters a field mentions. `note` says in words how the flag flows (ADR 0006, ADR 0029, ADR 0079). `classification.ceiling` is true for a capability that carries a ceiling, such as `HostConnect<Confidential>`.

Without `--json` the text has the heading `<kind> <name> (<origin>, <module>)`, a `file:` line for a program's type, `definition:`, an optional `description:`, the sections `fields`, `variants`, `methods` and `traits` (and `implemented by` for a trait), and the `capability:`, `trust:` and `classification:` lines.

### `oskac effects [path] [--function <name>]`

Prints the authority section of `oskac check --format=json` as an object of its own: the keys `functions`, `audit` and `attenuations`, in that order, laid out as the check report lays them out. One function builds both (`CheckReport::effects_json` and `to_json`), so for the whole program the three keys' lines are the check report's bytes. With `--function <name>` (a name of the report or its end, as for `context`) the arrays hold that function's entry, the audit sites in it and its attenuations. A failed lookup is `unknown_function` or `ambiguous_function` as for `context`, exit code 2. `effects` always prints JSON, and works on a program with errors (the report then holds what the checker could solve).

```json
{
  "functions": [
    {"name":"report","authority":["Stdout","FsRead"],"via":[{"param":"out","capabilities":["Stdout"]}],"pure":false}
  ],
  "audit": [],
  "attenuations": []
}
```

### `oskac verify [path] [--baseline=<file>] [--json]`

One verdict on whether a program is ready. It runs what exists and adds no rule: the release check (`check --release`), the authority baseline when `--baseline` is given, the contract counts, and `oskac test` (as a child of the same binary, output discarded). The shape, one key per line:

```json
{
  "command": "verify",
  "path": "prog.osk",
  "verdict": "incomplete",
  "exit_code": 0,
  "reason": "not established: guard, baseline",
  "release": {"status":"pass","errors":0,"next":"none"},
  "guard": {"status":"not-run","reason":"...","next":"..."},
  "baseline": {"status":"not-run","file":null,"reason":"...","next":"..."},
  "contracts": {"status":"reported","counts":{"runtime-checked":0,"proved":0,"counterexample":0},"next":"..."},
  "tests": {"status":"pass","exit_code":0,"next":"none"}
}
```

- `verdict` is `ok` (exit code 0: every part ran and passed), `incomplete` (exit code 0: nothing failed, but a part is `not-run` or `none-found`; the top-level `reason` names them), `failed` (1: a release diagnostic, a failed test, an unreadable baseline or a `counterexample` contract) or `widened` (3: the authority goes past the baseline, as `check --baseline`; 3 wins over 1, as in `check`). `ok` is never printed while a part did not run.
- Every part has `status` and `next`, the command to run or `none`. `release` is `pass` or `fail` (`errors` counts diagnostics). `baseline` is `pass`, `widened`, `error` (`message` says why), `skipped` or `not-run`. `contracts` counts by status (ADR 0045): `reported`, or `counterexample` when the count of that status is not zero, which fails the verdict (`check --release` does not fail on it: nothing produces one yet and no diagnostic code exists, so `verify` is the gate). `tests` is `pass`, `none-found` (the program has no tests), `fail` (`exit_code` is the child's) or `skipped` when the release check failed. A `not-run` part has a `reason`.
- `guard`: `verify` takes no base to compare with, so this part is always `not-run`, and the verdict of a program that passes everything else is `incomplete`, never `ok`. Run `oskac check --guard <base>` ([weakening guard](guide/cli-reference.md#weakening-guard), ADR 0078) beside it.

## The prelude

The prelude is Oska source, `crates/oska-check/src/prelude.osk`, parsed with `parse_prelude`. It declares the built-in capabilities as `#[capability]` structs with private fields, the core types (`Option`, `Result`, `List`, `Range`, `Path`, `Args`, `IoError`) with the few methods the examples and tests use, structured concurrency (`Scope`, whose `spawn(task: cap fn() -> T)` returns a `Task<T>`, whose `join()` returns `T`; `scope |s| { ... }` binds `s: Scope`), the `dbg` and `todo` functions, and the core traits (`Eq`, `Ord`, `Hash`, `Display`, `From`) and the enum `Ordering` that `Ord.cmp` returns. The primitive types (`Int`, `I8` to `I64`, `U8` to `U64`, `Float`, `Bool`, `String`) and `()` are built into the checker. The prelude implements `Display` for `String`, `Int`, `Float`, and `IoError`, and `Ord` for the integer types, `Bool`, `String`, and `Option<T>` and `List<T>` when `T` is `Ord` (`None` before `Some`; lists lexicographic, a prefix first; `<`, `<=`, `>` and `>=` on them are `cmp` and a test of the `Ordering`) (ADR 0034; `Float` and `Secret<T>` are refused with a message that names `total_cmp` or `constant_time_eq`). `<`, `<=`, `>` and `>=` take integers, `Float`, `Bool`, `String`, and an `Option` or `List` of an `Ord` type; any other operand, a type of your own with `impl Ord` included, is `E0223`. It implements `Hash` for the integer types, `Bool`, `String`, `Path`, `Bytes`, and `Option<T>` and `List<T>` when `T` is `Hash`, and a struct or enum the program declares is `Hash` without an `impl` when all its fields are (a derived hash); an `impl Hash` the program writes is used instead. The hash is a fixed, unseeded 64-bit FNV-1a, the same on every platform and both backends (ADR 0028). A part that is not `Hash`, such as a `Result` or a capability, leaves the type without it (`E0265`). A type, enum or trait that a program declares wins over a prelude type of the same name in that program (ADR 0052); two declarations of one name in a program are `E0202`. `Budget`, `Reservation`, `Allowance`, `Spending`, `OverBudget`, `Sched`, `Spawn`, `TestContext`, `Approver`, `Approval`, `ApprovalRequest` and `ApprovalError` are not in the prelude: they are in `std.budget`, `std.sched`, `std.proc`, `std.test` and `std.approval`. The manifest's `edition` key versions the prelude. See the [prelude guide](guide/prelude.md).

### `std` modules

A `std.*` module is a file `crates/oska-check/src/std/<name>.osk`, registered in `STD_MODULES` in `src/prelude.rs`, of one of two kinds. Most are **declarations**: prelude-mode Oska source, signatures whose runtime, if any, is the toolchain's own. A module **written in Oska** (`written_in_oska`), such as `std.json` or `std.sha2`, is Oska source with bodies: a program that imports it, from any module, has it linked in as a module of its own (`link.rs`), as a package's modules are, so it is checked under the rules for user code and both backends run it as Oska, with no runtime of the toolchain's (no `E0371`). Such a module may import another `std` module written in Oska, as `std.mcp` imports `std.json`, and a cycle is refused (`E0207`). Either kind is in scope only in a module that imports it. `use std.sql` imports the module: code reaches its exports qualified, as types and as values (`sql.Db`, `sql.connect(...)`, `sql.Db.query`), and writing one unqualified is `E0340`. `use std.sql.{Db, connect}` imports those names unqualified and does not bind `sql`. There are no glob imports. A brace group or a qualified path may only name what the module exports (`E0312`). Without the `use`, its names are unknown (`E0200`). A local variable shadows a module name. A name the module declares but does not export is private to it (`E0360`); in a module written in Oska, an item, field or method is private unless `pub`, as a package module's is, and that holds between `std` modules too: one uses only another's `pub` items, and a `pub(pkg)` item is not visible to another module. The user module may declare a name that an imported module also declares, as long as it is not imported unqualified: after `use std.sql`, a user `struct Row` is `Row`, and the module's is `sql.Row`. The authority report and the audit sites list only the program's own functions, never a function of such a module, so that tests check a module's purity and absence of audit sites on its source. The modules that exist are:

| Module | Exports | Sink literal |
| --- | --- | --- |
| `std.sql` | `SqlLiteral`, `Db` (`query`), `connect`, `Row` (`get`), `SqlError` | `sql"..."` has type `SqlLiteral` |
| `std.proc` | `Spawn`, `run`, `Output` (`status`, `stdout`), `ProcError` | None |
| `std.budget` | `Budget` (`limit`, `remaining`, `spent`, `reserve`), `Reservation` (`debit`, `release`), `Allowance`, `Spending`, `OverBudget` | None |
| `std.sched` | `Sched` | None |
| `std.llm` | `Model` (`ask`, `restrict_classification`), `connect`, `LlmError` | None |
| `std.html` | `Html` (`raw`, `concat`, `render`), `text`, `TrustedHtml` (`new`) | None |
| `std.sha2` | `sha256`, `sha384`, `sha512`, `sha256_secret`, `Sha256`, `Sha512`, `Sha256Secret` (each `new`, `update`, `finish`) | None |
| `std.sha3` | `sha3_256`, `sha3_512`, `shake128`, `shake256`, `Shake` (`shake128`, `shake256`, `absorb`, `squeeze`) | None |
| `std.mlkem` | ML-KEM (FIPS 203) in three parameter sets, each as `keygen_N`, `encapsulate_N`, `decapsulate_N` with `EncapsulationKeyN`, `DecapsulationKeyN`, `CiphertextN`, `KeyPairN` and `EncapsulatedN`, for `N` of 512, 768 and 1024; and `MlKemError` | None |
| `std.composite` | Verifying a composite ML-DSA signature (RFC 10073): `verify(algorithm, public_key, message, signature, context)` for `Algorithm`s `MlDsa44Ed25519`, `MlDsa44EcdsaP256`, `MlDsa65Ed25519`, `MlDsa65EcdsaP256`, `MlDsa65EcdsaP384` and `MlDsa87EcdsaP384`; there is no signing function | None |
| `std.mldsa` | ML-DSA (FIPS 204) in three parameter sets, each as `keygen_N`, `sign_N` (hedged, takes `Random`), `sign_N_deterministic`, `sign_N_with_randomness` (for known-answer vectors), `verify_N` with `PublicKeyN`, `PrivateKeyN`, `SignatureN` and `KeyPairN`, for `N` of 44, 65 and 87; and `MlDsaError` | None |
| `std.kem` | A key encapsulation mechanism as a trait with associated lengths (`Kem`, ADR 0071) and the hybrid of any two (`Hybrid<A, B>`): `Kem`, `Hybrid`, `KemKeys`, `KemOutput`, `KemError`; implemented by `mlkem.MlKem512`, `mlkem.MlKem768`, `mlkem.MlKem1024` and `kem.X25519` | None |
| `std.hybrid` | X25519MLKEM768 (RFC 10024): `client_keygen`, `server_respond`, `client_finish`, `ClientShare`, `ServerShare`, `ClientKeys`, `ServerReply`, `HybridError` | None |
| `std.dns` | `resolve`, `Exchange` (`query_id`, `datagram`, `stream`), `NetExchange` (`new`, `on_port`), `Config` (`new`), `load_config`, `build_query`, `parse_response`, `Answer`, `DnsError`, `parse_ip`, `Ip`, `parse_hosts`, `lookup_hosts`, `HostsEntry`, `parse_resolv_conf`, `ResolvConf`, `candidates`, `valid_name`, and the constants `TYPE_A`, `TYPE_AAAA` and `MAX_CONFIG_BYTES` | None |
| `std.jws` | `sign_jwk`, `sign_kid`, `sign_hs256`, `jwk`, `thumbprint`, `thumbprint_of_jwk`, `public_key`, `JwsError` | None |
| `std.acme` | `parse_url`, `parse_directory`, `parse_account`, `parse_order`, `parse_authorization`, `parse_challenge`, `parse_problem`, `error_from_response`, `new_account_body`, `new_account_body_with_eab`, `new_order_body`, `new_order_body_replacing`, `parse_renewal_info`, `parse_rfc3339`, `ari_url`, `choose_renewal_time`, `backstop_time`, `plan_renewal`, `next_check`, `failure_wait`, `may_attempt`, `key_authorization`, `dns01_value`, `poll_order`, `poll_authorization`, `fetch_directory`, `Eab` (`new`), `Client` (`new`, `with_account`, `account_url`, `thumbprint`, `new_account`, `new_account_with_eab`, `new_order`, `fetch_order`, `fetch_authorization`, `respond_to_challenge`, `finalize`, `download_certificate`, `issue`, `renewal_info`, `plan`, `new_order_replacing`, `renew`), `http01_path`, `dns01_name`, `proof_for`, `finalize_body`, `check_csr`, `parse_certificate_chain`, `Proof`, `CertChain`, `Issued`, `RenewalWindow`, `RenewalInfo`, `RenewalPlan`, `PlanSource`, `Planned`, `Responder`, `Waiter`, `Transport`, `HttpsTransport`, `Directory`, `Account`, `Order`, `Authorization`, `Challenge`, `Identifier`, `Url`, `Problem`, `ProblemKind`, `AcmeError`, `Poll`, `Polled`, `Store` (`new`, `load_account_key`, `save_account_key`, `load_account_url`, `save_account_url`, `open_client`, `save_certificate`, `load_certificate`), `StoreError`, and the constants `MAX_RESPONSE`, `MAX_URL`, `MAX_IDENTIFIER` and `MAX_ITEMS`, `DAY`, `SHORT_LIFETIME`, `DEFAULT_CHECK` and `MIN_CHECK`; the account key and an issued certificate's private key are `Secret` values (a `Store` writes them through `FileWrite.write_private_bytes`, its one `expose`), and the one trust assertion is in a validator | None |
| `std.base64url` | `encode`, `decode`, `es256_raw`, `es256_raw_from_der`, `Base64UrlError` | None |
| `std.hmac` | `sha256`, `verify_sha256` | None |
| `std.block` | `compress`, `decompress` (with a bound on the output), `Error` (`Truncated`, `BadOffset`, `TooLarge`; `code`) | None |
| `std.ed25519` | `PublicKey` (`from_bytes`, `to_bytes`), `verify` | None |
| `std.ecdsa` | `Curve` (`P256`, `P384`), `PublicKey` (`from_bytes`, `to_bytes`), `verify`, `verify_der`, and `sign` (P-256, RFC 6979 nonce, over a `Secret` key; its arithmetic is in the internal module `std.p256_ops`); its arithmetic is in the internal module `std.montgomery`, which `std.rsa` shares and which a program is not meant to import (it is importable, like `std.x509_roots`, but its names are not a stable interface) | None |
| `std.rsa` | `HashAlgorithm` (`Sha256`, `Sha384`, `Sha512`), `PublicKey` (`from_components`, `bits`), `verify_pkcs1`, `verify_pss` | None |
| `std.p256` | `public_key`, `shared_secret` | None |
| `std.x509` | `Certificate` (`parse`, `to_der`, `subject`, `issuer`, `serial`, `authority_key_id`, `ari_id`, `not_before`, `not_after`, `signed_by`, `is_ca`, `dns_names`, `public_key`, `matches_host`), `TrustConfig` (`default`, `with_roots`, `only_roots`, `with_root_der`, `with_root_pem`, `with_root_distrusting_after`, `contains`, `len`), `parse_der`, `parse_pem`, `PublicKey`, `X509Error`, `verify_chain`, `verify_server`; the pinned roots are in the internal module `std.x509_roots`, which a program is not meant to import (it is importable, but is not a stable interface) | None |
| `std.x509_csr` | `create`, `create_with_common_name`, `parse`, `Csr` (`to_der`, `common_name`, `dns_names`, `ip_addresses`, `public_key`), `CsrError`; a certificate signing request signed with ECDSA P-256 over a `Secret` key; two audit sites, both of public values (the key's public point and the signature) | None |
| `std.tls` | `TlsConfig` (`default`, `with_trust`, `with_alpn`), `TlsError`, `Engine` (`new`, `start`, `receive`, `send`, `close`, `end_of_input`, `is_connected`, `selected_protocol`), `Event`, `Step`, `TlsStream` (`send`, `receive`, `close`, `protocol`, `host`), `connect` | `connect` takes a `HostConnect`, a `Random` and a `Clock`; the engine takes none |
| `std.http` | `get`, `post`, `send`, `Request` (`get`, `post`, `with_header`, `with_max_body`), `Response` (`header`), `Header`, `HttpError`, `Reader` (`new`, `feed`, `end`, `is_done`, `response`), `MAX_BODY`, `MAX_HEAD`, `MAX_FIELDS` | `get`, `post` and `send` take a `HostConnect`, a `Random` and a `Clock`; the reader takes none |
| `std.sshsig` | `PublicKey` (`parse`, `comment`, `fingerprint`, `ed25519`), `Signature` (`parse`, `public_key`, `namespace`, `hash_algorithm`), `verify`, `SshsigError` | None |
| `std.mcp` | `Toolset` (`specs`, `call`, and `reached`, which the toolchain fills in), `ToolSpec` (`new`, `with_title`, `name`, `title`, `description`, `input`), `ToolResult` (`text`, `json`, `error`, `content`, `structured`, `is_error`), `ServerInfo` (`new`, `with_instructions`), `McpError`, `Session` (`new`, `is_legacy`), `Step`, `validate`, `serve`, `handle`, and the constants `MAX_LINE`, `MODERN_VERSION` and `LEGACY_VERSION` | None |
| `std.json` | `Value`, `Member`, `Number` (`from_int`, `parse`, `to_int`, `text`), `Error`, `Violation`, `DecodeError`, `parse`, `encode`, `decode`, `Schema` (`string`, `integer`, `number`, `boolean`, `one_of`, `list`, `object`, `describe`, `to_value`, `validate`), `Field` (`required`, `optional`), and the constants `MAX_LENGTH` and `MAX_DEPTH` | None |
| `std.map` | `Map<K, V>` (`new`, `with_max_entries`, `of`, `put`, `get`, `remove`, `contains_key`, `len`, `is_empty`, `entries`, `keys`, `values`), `Entry` | None |
| `std.set` | `Set<T>` (`new`, `with_max_entries`, `of`, `add`, `remove`, `contains`, `len`, `is_empty`, `to_list`, `union`, `intersection`, `difference`) | None |
| `std.deque` | `Deque<T>` (`new`, `with_max_entries`, `of`, `push_back`, `push_front`, `pop_back`, `pop_front`, `get`, `len`, `is_empty`, `to_list`) | None |
| `std.sorted` | `SortedMap<K, V>` (`new`, `of`, `put`, `get`, `remove`, `contains`, `len`, `is_empty`, `first`, `last`, `to_list`), `SortedEntry`, `SortedSet<T>` (`new`, `of`, `add`, `remove`, `contains`, `len`, `is_empty`, `first`, `last`, `to_list`) | None |
| `std.regex` | `compile`, `Regex` (`is_match`, `find`, `find_all`, `captures`, `replace`, `replace_all`, `replace_literal`, `replace_all_literal`, `split`, `size`, `group_count`, `group_names`, `pattern`), `Match`, `Captures`, `RegexError`, `escape`, `escape_template` | None |
| `std.approval` | `Approver` (`terminal`, `confirm`), `Approval` (`summary`, `details`, `matches`, `consume`), `ApprovalRequest`, `ApprovalError` | None |
| `std.test` | `TestContext` (`assert`, `assert_eq`, `assert_ne`, `fail`, `assert_snapshot`, `printed`, `answer_approval`, `approvals_asked`, `net_attempts`) | None |
| `std.embedded` | `EmbeddedAssetHandle`, `asset`, `read`, `EmbeddedError` | None |
| `std.math` | `fma`, `gcd`, `isqrt`, `pow`, `floor_div`, `rem_euclid`, `abs`, `floor`, `ceil`, `round_half_even`, `exp`, `ln`, `sin`, `cos`, `atan2`, `hypot`, `powf`, `exp_exact`, `ln_exact`, `sin_exact`, `cos_exact`, `atan2_exact`, `hypot_exact`, `powf_exact` | None |
| `std.hkdf` | `extract`, `expand` | None |
| `std.x25519` | `public_key`, `scalarmult` | None |
| `std.chacha20poly1305` | `seal`, `open` | None |
| `std.aes128gcm` | `seal`, `open` | None |
| `std.store` | `StoreError` (`code`, `title`, `line`, `reason`, `message`, `to_json`), `Trust`, `RedactReason` (`code`), `Keep`, `ClassRule` (`new`), `Retention` (`current`, `last_versions`, `last_sequences`, `per_class`, `describe`), `Classification` (`name`), `StoreMode` (`name`), `Label` (`new`, `classification_name`, `is_trusted`), `higher`, `Codec` (`new`, `validated`, `versioned`), `Upcaster` (`new`, `direct`), `Write` (`put`, `delete`), `Receipt`, `HandleReceipt`, `KeyEvent`, `Migration`, `Redaction`, `Plan` (`line`, `to_json`), `Projection` (`removing`, `removed`), `Projected`, `Row`, `Query` (`all`, `int_eq`, `int_ge`, `int_le`, `text_eq`, `text_starts_with`, `int_lt`, `int_gt`, `int_ne`, `text_contains`, `or`, `not`, `order_by_int`, `order_by_text`), `Cursor`, `Page`, `Change`, `Changes`, `Version`, `Versions`, `Diff`, `History` (`new`, `narrow`), `subjects_allowed`, `Erasure` (`new`), `CheckpointCapability` (`new`), `Store` (`get`, `try_get`, `len`, `describe`, `get_rev`, `label`, `export`, `export_scope`, `changes_since`, `redactions`, `keyring_events`, `migrations`, `history`, `get_at`, `diff`, `restore`, `restore_if`, `keep_versions`, `set_actor`, `scan`, `project`, `project_scan`, `explain`, `explain_text`, `explain_int`, `scan_page`, `index_text`, `index_int`, `index_ordered_int`, `index_ordered_text`, `scan_text`, `scan_int`, `scan_range_int`, `scan_range_text`, `scan_ordered`, `read_only`, `scope`, `inbox`, `put_subject`, `get_subject`, `erase`, `hold`, `release`, `put`, `delete`, `snapshot_after`, `segment_after`, `put_if`, `delete_if`, `redact`, `batch`, `batch_compressed`, `snapshot`, `snapshot_compressed`, `merge`), `Scoped` (`prefix`, `scope`, `get`, `try_get`, `get_rev`, `label`, `put`, `delete`, `put_if`, `delete_if`, `scan`, `scan_page`, `changes_since`), `Reader` (`get_subject`, `get`, `try_get`, `len`, `describe`, `opened`, `get_rev`, `label`, `changes_since`, `export`, `export_scope`, `redactions`, `keyring_events`, `migrations`, `history`, `get_at`, `diff`, `scan`, `project`, `project_scan`, `explain`, `explain_text`, `explain_int`, `scan_page`, `scan_text`, `scan_int`, `scan_range_int`, `scan_range_text`, `scan_ordered`), `Inbox` (`append`), `agent_key`, `read`, `read_large`, `read_with`, `read_protected`, `read_large_protected`, `open`, `open_large`, `open_retaining`, `open_retaining_with_mode`, `open_with_mode`, `open_with`, `open_migrating`, `open_unprotected_migrating`, `open_unprotected`, `open_large_unprotected`, `upgrade`, `KeyRecovery` (`new`), `replace_key`, `recover_key`, `Description` (`to_json`), `describe`, `Report` (`to_json`), `verify`, `Export`, `MergeBlock`, `Merged`, `ReadTools` (`new`, `with_limits`), `ScopedTools` (`new`, `with_limits`, `requiring_approval`, `ask`, `call_approved`), `InboxTools` (`new`, `requiring_approval`, `ask`, `call_approved`), and the constants `TOOL_ROWS`, `TOOL_BYTES` | None |
| `std.time` | `TimeError`, `Duration` (`zero`, `of_millis`, `of_seconds`, `of_minutes`, `of_hours`, `of_days`, `to_millis`, `to_seconds`, `add`, `sub`, `negate`, `is_negative`), `Offset` (`utc`, `of_seconds`, `of_hours_minutes`, `seconds`), `Instant` (`of_millis`, `epoch`, `to_millis`, `to_seconds`, `add`, `sub`, `since`, `is_before`, `is_after`, `to_datetime`, `to_rfc3339`, `to_rfc3339_at`), `now`, `instant_from_millis`, `Date` (`epoch`, `of`, `year`, `month`, `day`, `to_epoch_day`, `of_epoch_day`, `weekday`, `day_of_year`, `add_days`, `add_months`, `add_years`, `end_of_month`, `start_of_month`, `days_until`, `to_iso`), `is_leap_year`, `days_in_month`, `TimeOfDay` (`of`, `midnight`, `hour`, `minute`, `second`, `milli`, `to_millis_of_day`, `to_iso`), `DateTime` (`of`, `date`, `time`, `to_local_millis`, `add_months`, `add_years`, `add`, `to_instant`, `to_iso`, `to_rfc3339`), `OffsetDateTime` (`of`, `datetime`, `offset`, `to_instant`, `to_rfc3339`), `parse_date`, `parse_time`, `parse_datetime`, `parse_rfc3339`, `parse_instant`, `zone_data_version`, `Zone` (`name`, `offset_at`, `abbreviation_at`, `is_dst_at`, `to_datetime`, `resolve`), `LocalResult`, `zone`, and the constants `MIN_MILLIS`, `MAX_MILLIS`, `MIN_YEAR`, `MAX_YEAR`, `MAX_OFFSET_SECONDS`, `MAX_TEXT` | None |

`Set` is a prelude name, joined to a program that writes it, like `Map`: a struct over one `Map<T, Bool>` written in Oska (ADR 0032), so it has no table code of its own and shares the table, the fixed hash and the limits of `Map`. An item type needs `Eq` and `Hash`; a type that lacks one is `E0266` at the call, a `Secret` item is `E0351` and `E0354`, `Float` is `E0266` because it has no `Hash`, and `add` and `remove` need a `var` (`E0230`). A new item past the entry limit (4,194,304, or the lower `Set.with_max_entries(n)`) panics with `P0044`, and items that collide under every hash with `P0045`, as for a `Map`. `use std.set` still works.

`Deque` is a prelude name, joined to a program that writes it, like `Map`: a ring over a `List<Option<T>>` written in Oska (ADR 0032), so its pushes and pops are amortized O(1) and count as steps on both backends. An item limit of 4,194,304 (`Deque.with_max_entries(n)` lowers it) panics with `P0051` through the prelude function `deque_item_limit`.

`SortedMap`, `SortedEntry` and `SortedSet` are prelude names, joined to a program that writes one of them, like `Map`: a sorted `List` with a binary search written in Oska (ADR 0033), so a lookup is O(log n) calls of `cmp` and an insert or a remove is O(n) steps on both backends. A key or an item type needs `Ord`; a type that lacks it is `E0265` at the call (`Float` included, because it has no total order), and a `Secret` is `E0356`. `put`, `add` and `remove` need a `var` (`E0230`). There is no entry limit and no new panic code. A `cmp` that is not a total order gives a wrong answer, never a memory error, and `--max-steps` still bounds the run. `use std.sorted` still works. See the [guide](guide/sorted.md).

`std.regex` is written in Oska like `std.json` and is not a prelude name: `use std.regex`. It is a Pike-style simulation (ADR 0044), so a search never backtracks and costs at most `64 * (n + 1) * m` steps. `compile` takes a trusted `String`, so untrusted text as a pattern or as a replacement template is `E0300`. Its one trust assertion is in `escape` and `escape_template`, which return a trusted `String` that holds only literal characters. Its errors are `RegexError` values with the codes `R0001` to `R0016`, listed in the [guide](guide/regex.md), not checker diagnostics. The property tables are written by `scripts/bump-rust.sh`.

`Map` and `Entry` are prelude names: a program writes them with no `use`, and `use std.map` still works. They are declared in `std.map`, which is written in Oska like `std.json` and is joined to a program that writes either name (a program that never does is unchanged): an insertion-ordered table (ADR 0028) over a `List` of entries and two `Bytes` tables of positions, so it runs on both backends as the program's own code, and its probes count as steps. A key type needs `Eq` and `Hash`; a type that lacks one is `E0266` at the call, a `Secret` key is `E0351` and `E0354`, and `put` and `remove` need a `var` (`E0230`). A map holds at most 4,194,304 entries (`Map.with_max_entries(n)` lowers it): a new key past the limit panics with `P0044`. A lookup looks at 64 slots at most; a `put` that cannot place its key that close to its slot rebuilds under the next of three fixed hashes and panics with `P0045` after the last. The two panics are the prelude functions `map_entry_limit` and `map_probe_limit`, which `std.map` calls.

Four modules are internal and a program is not meant to import them: `std.montgomery` (the modular arithmetic of `std.ecdsa` and `std.rsa`), `std.p256_ops` (the secret-integer P-256 arithmetic of `std.p256` and `std.ecdsa`'s signing), `std.net_error` (the one classification of a network `IoError`, shared by `std.dns` and `std.tls`) and `std.x509_roots` (the pinned roots). They are not hidden: `use std.net_error` checks, like `use std.x509_roots`, but their names are not a stable interface and may change in any release.

`std.json` is written in Oska, not declared in prelude mode: a program that imports it is checked and run with the module's source as one more module of the program, so every rule above holds for it, and its code runs on both backends as the program's own does. A single file keeps its own names, and the authority report and the audit sites list only the program's own: the module reaches no capability, and its one trust assertion, which vouches for a number's text or a plain key once each character is checked, is the toolchain's to review. A message names the module's items as code writes them, as `json.Value`. Its strings from `parse` are untrusted values, so a field of a parsed document is `E0300` in a structural position, and its numbers and booleans are trusted.

`std.mcp` is written in Oska too, and imports `std.json`. It adds no capability: an implementation of its `Toolset` reaches only what its own fields hold, and the authority report splits that per tool under `call` (see [Report](#report)). Its `ToolSpec` and `ToolResult` have private fields, so a program builds them only with their functions (`E0360` otherwise), and a result's text is an untrusted value.

`serve` and `handle` are generic over the toolset, so the authority report shows them as `generic T (tools)` (`serve` also lists the `Stdin` and `Stdout` it is given), never as pure. `serve` derives each tool's MCP annotations from the capability kinds the checker computed for it: the checker gives every implementation of `Toolset` a `reached` method that answers with the kinds of the tool it is asked about (the whole toolset's for a tool it does not split out), replacing any `reached` a program writes, so no program can claim an annotation. `readOnlyHint` is true only when every kind is `FsRead`, `DirRead`, `FileRead`, `Env`, `Clock`, `Random` or `Sched`: a write, network, spawn or budget capability, `Stdin`, `Stdout`, `Stderr` or a kind not on that list makes it false. `destructiveHint` is true when the tool reaches `Fs`, `FsWrite`, `Dir`, `DirWrite`, `FileWrite` or `Spawn`, and `openWorldHint` when it reaches `Net`, `NetConnect`, `NetListen`, `Connection` or `Spawn`. A capability reached through a bounded type parameter could be any, so it adds the kind `?`, which sets all three hints as far as it can. `idempotentHint` is never sent. The wire protocol, the two eras and the error codes are described in `docs/guide/examples/notes_server.md`.

A sink literal's tag names the module that provides it. The literal has the type that module declares for it, and the module must be imported (`E0310`). A tag no module provides is `E0311`. The sink modules are signature-only. `std.html` has a runtime: `text` escapes `&`, `<`, `>`, `"`, and `'`, so its output is safe in an element's content and in a quoted attribute value, and `TrustedHtml` markup passes through unescaped. `std.sql` and `std.proc` have none yet.

Each sink separates a **data position**, declared `Untrusted<String>`, from a **structural position**, declared `String` or a sink literal type. Untrusted text in a `String` structural position is `E0300`; any text where a sink literal is required is `E0341`.

| Sink | Data position | Structural position |
| --- | --- | --- |
| `std.sql` | `Db.query`'s `params: List<Untrusted<String>>` | `Db.query`'s `query: SqlLiteral`; `connect`'s `url` |
| `std.proc` | `run`'s `args: List<Untrusted<String>>` | `run`'s `program`; `run` also needs `Spawn` |
| `std.html` | `text`'s argument, which is escaped | `TrustedHtml.new`'s `markup` |
| Paths | `Path.from`, also as the `dir` of a directory capability's `restrict_to` | `restrict_to`'s `dir` and `restrict_to_file`'s `file` on `Fs`, `FsRead`, and `FsWrite` |
| Network | `Connection.send`'s `body` | `restrict_to`'s `host` on `Net` and `NetConnect` |

Values that come back from a sink are untrusted: `Row.get`, `Output.stdout`, `Html.render`, and `Connection.receive`. `Db` and `Connection` are capability-bearing (`Db` holds a `NetConnect`, `Connection` a `HostConnect`), and every sink type except the error types has private fields, so code outside the module can't construct one (`E0271`).

## Syntax diagnostic codes

The lexer and the parser report these. A file with a syntax error is still checked: `oskac check` reports the syntax errors with the checker codes of the code outside every broken item, and nothing inside one. A file that parses reaches the checker, and its codes are in the [checker table below](#diagnostic-codes). Each code below has a failing example and its fix, as the checker codes do (see [Examples](#syntax-examples)).

| Code | Meaning | Fix | Applicability |
| --- | --- | --- | --- |
| `E0001` | A character that starts no token, such as `$` or a backtick. Spans the character. A module wrapped in a Markdown fence, as a model often writes code, is refused like any other: the check is about exactly the bytes that would run. | Remove the fence's opening line (three or more backticks, with or without an info string such as `oska`) and its closing line, when the fence wraps the whole module. A backtick anywhere else has none. | machine |
| `E0002` | A string literal that is not closed before the end of the file. Spans the literal from its opening quote. | None. | — |
| `E0003` | An invalid escape in a string: a backslash followed by anything but one of the escapes. Spans the backslash. | None. | — |
| `E0004` | A `{` or `}` in a sink literal such as `sql"..."`, which never interpolates. Write `\{` or `\}` for a literal brace. | None. | — |
| `E0005` | A `;`: Oska has no semicolons, because a line break ends a statement. | Remove the `;` when it ends a line. | machine |
| `E0100` | The parser expected an expression, a type, or a pattern and found something else. | None. | — |
| `E0101` | The parser expected a specific token, such as a `)`, and found another. The message names it. Items must also be separated by a line break, so two items on one line give this code. | None. | — |
| `E0102` | A `{...}` hole in a string that holds more than a name or a field path, such as `{n + 1}`. Compute the value with `let` first. | Hoist the expression into `let value = ...` on its own line before the statement (`value2` and so on when the module already has the word, or for a later hole of the same statement), and put the name in the hole. The fix is `maybe` when the expression may reach a capability or holds `?`, `return`, `break` or `continue`, when hoisting changes when it runs (in a `while` condition, on the right side of `&&`, `\|\|` or `implies`, or in an `else if` condition), or when something that runs before the hole in its statement could have an effect, leave early or change what the hole reads (a call, `?`, arithmetic, a comparison, or an earlier expression hole). None for a hole in a closure or `match` arm whose body is not a block, or in a guard. | machine when the expression calls only pure functions and none of the maybe cases holds, maybe otherwise |
| `E0103` | A bare `{ ... }` block used as a statement. | None. | — |
| `E0104` | A `let` or `var` without an initializer. | None. | — |
| `E0105` | A chained comparison such as `a < b < c`. Comparison operators do not chain. | None. | — |
| `E0106` | An assignment whose left side is not a name or a field path, such as `x + 1 = 2`. | None. | — |
| `E0107` | A statement at module level, where only items are allowed. | None. | — |
| `E0108` | A bitwise or shift operator (`&`, `\|`, `^`, `<<`, `>>`) mixed with a different binary operator, or a range, without parentheses, such as `x & mask == 0` or `a + b << 3`. Oska does not let operator precedence decide what such code means. A chain of one of `&`, `\|` or `^`, such as `a ^ b ^ c`, needs none; shifts do not associate, so `a << b << c` needs them too. The message shows the expression with the parentheses added. | Put parentheses around each operand that is itself a mixed operation, grouping as Rust's precedence does: `(x & mask) == 0`, `(a + b) << 3`. A nested mix is reported innermost first, so a second fix may follow. | machine |
| `E0110` | An `ensures` clause without a `\|r\|` binding for the return value. | None. | — |
| `E0111` | A `self` or `var self` receiver that is not the first parameter. | None. | — |
| `E0112` | `var` on a parameter other than the `self` receiver. A parameter is always an immutable binding. | Remove `var`. | machine |
| `E0113` | A `where` clause. Bounds are written inline, as in `fn f<T: Eq>(x: T)`. | None. | — |
| `E0120` | A missing comma between the declared fields of a struct or the variants of an enum. | Insert the `,`. | machine |
| `E0130` | A glob import such as `use std.sql.*`. Name what you import. | None. | — |
| `E0131` | A renaming import such as `use std.sql.query as q`. | None. | — |
| `E0132` | An attribute name outside the fixed set, which holds only `integration`. | None. | — |
| `E0133` | `unsafe`, which Oska does not have. | None. | — |
| `E0140` | An or-pattern such as `A \| B`. Write one arm for each. | None. | — |
| `E0141` | A range pattern such as `1..5`. | None. | — |
| `E0142` | An `@` binding such as `v @ Some(_)`. | None. | — |
| `E0143` | A comma between `match` arms. Each arm sits on its own line. | Remove the `,` when the next arm is already on its own line. | machine |
| `E0150` | A `self` or `var self` receiver on a function outside an `impl` or `trait` block. | None. | — |
| `E0151` | `pub` on an `impl` block. Mark its methods `pub` instead. | Remove `pub`. | machine |
| `E0160` | A string pattern with an interpolation hole. A pattern is a plain literal. | None. | — |
| `E0161` | A test name with an interpolation hole. | None. | — |
| `E0162` | `pub` on a trait method. A trait method takes its visibility from the trait. | Remove `pub`. | machine |
| `E0163` | `pub test`. A test is never exported. | Remove `pub`. | machine |
| `E0164` | `pub use`. A re-export is not defined. | Remove `pub`. | machine |
| `E0165` | `#[integration]` on an item other than a `test`. | None. | — |
| `E0170` | `#[capability]` on an item other than a `struct`, in the prelude. In user code the attribute is `E0132` instead: no program can reach this code, so it has no example. | Remove the attribute. | machine |
| `E0171` | A syntax tree that holds an error node: text the parser could not read. Such a tree is for reading only, so `oskac build`, `run` and `test` refuse it. The parser makes an error node when it recovers from a syntax error, but then the report holds the syntax error instead and `E0171` is left out. Only a tree that reaches `check_tree` with an error node and no syntax error beside it reports `E0171`, and a source file cannot make one, so it has no example. | None. | — |

### Syntax examples

Each code has a program that fails with exactly that code and the same program fixed. `E0170` has no example: the checker reports it only for the prelude, and user code gets `E0132` instead, so no program can reach it. `E0171` has no example: a file with a syntax error reports that error instead, so only a hand-built tree given to `check_tree` reaches it.

#### `E0001`

~~~oska error=E0001
```oska
fn main() {
    let x = 1
}
```
~~~

```oska fixed=E0001
fn main() {
    let x = 1
}
```

#### `E0002`

```oska error=E0002
fn main() {
    let greeting = "hello
}
```

```oska fixed=E0002
fn main() {
    let greeting = "hello"
}
```

#### `E0003`

```oska error=E0003
fn main() {
    let path = "C:\data"
}
```

```oska fixed=E0003
fn main() {
    let path = "C:\\data"
}
```

#### `E0004`

```oska error=E0004
use std.sql

fn main() {
    let query = sql"SELECT {id}"
}
```

```oska fixed=E0004
use std.sql

fn main() {
    let query = sql"SELECT 1"
}
```

#### `E0005`

```oska error=E0005
fn main() {
    let x = 1;
}
```

```oska fixed=E0005
fn main() {
    let x = 1
}
```

#### `E0100`

```oska error=E0100
fn main() {
    let x = )
}
```

```oska fixed=E0100
fn main() {
    let x = 1
}
```

#### `E0101`

```oska error=E0101
fn first() {} fn second() {}
```

```oska fixed=E0101
fn first() {}
fn second() {}
```

#### `E0102`

```oska error=E0102
fn main() {
    let n = 1
    let text = "next is {n + 1}"
}
```

```oska fixed=E0102
fn main() {
    let n = 1
    let value = n + 1
    let text = "next is {value}"
}
```

#### `E0103`

```oska error=E0103
fn main() {
    {
        let x = 1
    }
}
```

```oska fixed=E0103
fn main() {
    let x = 1
}
```

#### `E0104`

```oska error=E0104
fn main() {
    let x
}
```

```oska fixed=E0104
fn main() {
    let x = 0
}
```

#### `E0105`

```oska error=E0105
fn main() {
    let a = 1
    let ok = 0 < a < 3
}
```

```oska fixed=E0105
fn main() {
    let a = 1
    let ok = 0 < a && a < 3
}
```

#### `E0108`

```oska error=E0108
fn main() {
    let x: U8 = 12
    let mask: U8 = 4
    let clear = x & mask == 0
}
```

```oska fixed=E0108
fn main() {
    let x: U8 = 12
    let mask: U8 = 4
    let clear = (x & mask) == 0
}
```

#### `E0106`

```oska error=E0106
fn main() {
    var x = 1
    x + 1 = 2
}
```

```oska fixed=E0106
fn main() {
    var x = 1
    x = 2
}
```

#### `E0107`

```oska error=E0107
let x = 1

fn main() {}
```

```oska fixed=E0107
fn main() {
    let x = 1
}
```

#### `E0110`

```oska error=E0110
fn double(n: Int) -> Int
    ensures r > 0
{
    n * 2
}
```

```oska fixed=E0110
fn double(n: Int) -> Int
    ensures |r| r > 0
{
    n * 2
}
```

#### `E0111`

```oska error=E0111
struct Counter { count: Int }

impl Counter {
    fn add(n: Int, self) -> Int {
        self.count + n
    }
}
```

```oska fixed=E0111
struct Counter { count: Int }

impl Counter {
    fn add(self, n: Int) -> Int {
        self.count + n
    }
}
```

#### `E0112`

```oska error=E0112
fn bump(var n: Int) -> Int {
    n + 1
}
```

```oska fixed=E0112
fn bump(n: Int) -> Int {
    n + 1
}
```

#### `E0113`

```oska error=E0113
fn same<T>(a: T, b: T) -> Bool where T: Eq {
    a == b
}
```

```oska fixed=E0113
fn same<T: Eq>(a: T, b: T) -> Bool {
    a == b
}
```

#### `E0120`

```oska error=E0120
struct Point {
    x: Int
    y: Int
}
```

```oska fixed=E0120
struct Point {
    x: Int,
    y: Int
}
```

#### `E0130`

```oska error=E0130
use std.html.*

fn main() {}
```

```oska fixed=E0130
use std.html.{text}

fn main() {}
```

#### `E0131`

```oska error=E0131
use std.html.text as escape

fn main() {}
```

```oska fixed=E0131
use std.html.{text}

fn main() {}
```

#### `E0132`

```oska error=E0132
#[integation]
test "reads a file" {
    t.assert(true)
}
```

```oska fixed=E0132
#[integration]
test "reads a file" {
    t.assert(true)
}
```

#### `E0133`

```oska error=E0133
unsafe fn dangerous() {}
```

```oska fixed=E0133
fn safe() {}
```

#### `E0140`

```oska error=E0140
fn name(n: Int) -> String {
    match n {
        1 | 2 => "small"
        _ => "big"
    }
}
```

```oska fixed=E0140
fn name(n: Int) -> String {
    match n {
        1 => "small"
        2 => "small"
        _ => "big"
    }
}
```

#### `E0141`

```oska error=E0141
fn name(n: Int) -> String {
    match n {
        1..5 => "small"
        _ => "big"
    }
}
```

```oska fixed=E0141
fn name(n: Int) -> String {
    match n {
        _ => if n < 5 { "small" } else { "big" }
    }
}
```

#### `E0142`

```oska error=E0142
fn show(x: Option<Int>) -> Int {
    match x {
        v @ Some(_) => 1
        None => 0
    }
}
```

```oska fixed=E0142
fn show(x: Option<Int>) -> Int {
    match x {
        Some(_) => 1
        None => 0
    }
}
```

#### `E0143`

```oska error=E0143
fn show(x: Option<Int>) -> Int {
    match x {
        Some(_) => 1,
        None => 0
    }
}
```

```oska fixed=E0143
fn show(x: Option<Int>) -> Int {
    match x {
        Some(_) => 1
        None => 0
    }
}
```

#### `E0150`

```oska error=E0150
fn size(self) -> Int {
    1
}
```

```oska fixed=E0150
struct Box { n: Int }

impl Box {
    fn size(self) -> Int {
        1
    }
}
```

#### `E0151`

```oska error=E0151
struct Box { n: Int }

pub impl Box {
    fn size(self) -> Int {
        1
    }
}
```

```oska fixed=E0151
struct Box { n: Int }

impl Box {
    pub fn size(self) -> Int {
        1
    }
}
```

#### `E0160`

```oska error=E0160
fn greet(name: String) -> Int {
    match name {
        "hi {name}" => 1
        _ => 0
    }
}
```

```oska fixed=E0160
fn greet(name: String) -> Int {
    match name {
        "hi" => 1
        _ => 0
    }
}
```

#### `E0161`

```oska error=E0161
test "adds {n}" {
    t.assert(true)
}
```

```oska fixed=E0161
test "adds" {
    t.assert(true)
}
```

#### `E0162`

```oska error=E0162
trait Show {
    pub fn show(self) -> String
}
```

```oska fixed=E0162
trait Show {
    fn show(self) -> String
}
```

#### `E0163`

```oska error=E0163
pub test "adds" {
    t.assert(true)
}
```

```oska fixed=E0163
test "adds" {
    t.assert(true)
}
```

#### `E0164`

```oska error=E0164
pub use std.html

fn main() {}
```

```oska fixed=E0164
use std.html

fn main() {}
```

#### `E0165`

```oska error=E0165
#[integration]
fn setup() {}
```

```oska fixed=E0165
#[integration]
test "setup" {
    t.assert(true)
}
```

## Diagnostic codes

A code's fix has an applicability, as a diagnostic's `fix` says: `machine` when it is certainly right, `maybe` when it is a guess, such as the closest name to an unknown one, and `placeholders` when it leaves code to write, such as `todo()`. The syntax codes' fixes are `machine`, except `E0102`'s, which is `maybe` when hoisting the expression out of its hole could change what the program does. A fix that could widen authority is never `machine`, however certain: adding a bound to a type parameter (`E0260`, `E0265`) gives the function what its type argument can do, and qualifying an export (`E0340`) can name a capability such as `sql.Db`. They are `maybe`, so `oskac fix` leaves them to be read and applied by hand. A fix that only narrows authority can be `machine`: removing an unused parameter of `main` (`E0296`), which nothing calls. A code whose applicability depends on where the fix is offered gives the rule in its row, as `machine on main, maybe elsewhere`; a diagnostic's `fix` always says which one it is.

| Code | Meaning | Fix | Applicability |
| --- | --- | --- | --- |
| `E0200` | Unknown type or trait name, or a qualified path such as `sql.Query` whose first segment is not a module bound by a plain `use`. | Replace the name with the single closest declared name, when one is close enough. | maybe |
| `E0201` | A trait where a type is expected (`x: Display`), or a type where a trait is expected (`T: Int`). | None. | — |
| `E0202` | A type or trait name declared twice in the module, or one that redeclares a prelude name other than `Map`, `Entry`, `Set`, `Deque`, `SortedMap`, `SortedEntry` and `SortedSet`, which a program's own declaration shadows (ADR 0052); a free function declared twice, or one that redeclares a prelude function (`dbg`, `todo`); or a method or associated function declared twice for one type, across all of its inherent `impl` blocks; or a module constant whose name is also another constant's, a function's or a type's. Spans the second declaration's name. | None. | — |
| `E0203` | A `use pkg.…` in a single file: `pkg` paths name modules of a package, and a single file is not one. Spans the path. | None: make the program a package, with an `oska.toml` and its modules under `src/`. | — |
| `E0204` | A `use pkg.…` of a module the package does not have, or a `use pkg` that names no module. Spans the path. | Replace the path with the single closest module path, when one is close enough. | maybe |
| `E0205` | A name that the imported module does not declare, in a `use pkg.…` brace group or after its qualifier, as in `util.nmae`. Spans the name. | Replace the name with the single closest item of the module, when one is close enough. | maybe |
| `E0206` | Something private to another module of the package used from this one: an item that is neither `pub(pkg)` nor `pub`, used through a brace group or a qualifier; a struct field without `pub`, read or assigned; a struct with such a field, built or matched; an inherent method that is neither `pub(pkg)` nor `pub`, called or named; or a method of a private trait, called through a value or its type. Items, fields and methods are private to their module by default; the module of an `impl` decides its methods'. In a package that depends on another, only the dependency's `pub` items and methods can be used: a private or `pub(pkg)` item, or a `pub(pkg)` method, of a dependency is this error too, with no fix, because the dependency's files are not yours to edit. Spans the name, or the constructor or pattern. | Insert `pub(pkg) ` at the item, method or trait's declaration, after its attributes, or `pub ` before each private field: the fix's edits are in the declaring module's file, which the fix names (`path`). | machine |
| `E0207` | Modules that import each other in a cycle, reported once at the `use` that starts it, naming every module in the cycle. Spans the path. | None: move what the modules share into a module that imports none of them. | — |
| `E0208` | A `use` that binds a name the module already binds: two imports with the same qualifier (`use pkg.a.util` and `use pkg.b.util`, or a `pkg` and a `std` module of one name), an import named like an item the module declares, or two brace groups importing one name from different modules. There is no renaming. Spans the second binding. | None. | — |
| `E0209` | `use std.rt`, or a name starting `rt_sys_` or `rt_mem_`, anywhere but the toolchain's own `std.rt` source, in a single file or a package module. `std.rt` holds the system-call and memory intrinsics the native runtime is built on; a raw system call bypasses every capability, so user code cannot reach one (ADR 0013). Both prefixes are reserved, declared or not. Spans the path or the name. | None: use the capability `main` receives (`Stdout`, `Fs`, `Clock`, ...). | — |
| `E0210` | A struct or enum whose own fields name a capability-bearing type (a built-in capability, a `cap` type, or a `cap fn`, including inside written type arguments such as `List<Stdout>`) is not declared `cap`. A field typed by a type parameter, as in `struct Box<T> { value: T }`, does not count. Spans the type's name. | Insert `cap` before `struct` or `enum`. | machine |
| `E0211` | A `main` parameter whose type is not a built-in capability or `Args`. Spans the parameter's type. | None. | — |
| `E0212` | `main` returns something other than `()` or `Result<(), E>` (spans the return type), or `E` has no `impl Display` (spans `E`). | None. | — |
| `E0213` | A type, enum variant, trait, or type parameter name that does not start with an uppercase letter (ADR 0005). | None. | — |
| `E0214` | A function, method, field, parameter, or local variable (`let`, `var`, `for`) name that starts with an uppercase letter (ADR 0005). A leading `_` is allowed. Pattern bindings need no check: an uppercase name in a pattern is a variant (`E0250`). | None. | — |
| `E0215` | A struct or enum with no base case: every way to build it contains itself, as in `struct Loop { me: Loop }`. Recursion through `Option`, `List`, or an enum variant without the type needs no indirection. Each type in a cycle is reported. | None. | — |
| `E0216` | A call to `dbg(...)` when checking with `--release`. Spans the call. | Replace `dbg(expr)` with `expr`, when it has one argument. | machine |
| `E0217` | A `main` parameter whose type is a directory or file capability: `Dir`, `DirRead`, `DirWrite`, `FileRead`, or `FileWrite`. Only attenuation makes one, with `restrict_to` or `restrict_to_file` on `Fs`, `FsRead`, or `FsWrite`, because the runtime has no root to give. Spans the parameter's type. | None. | — |
| `E0218` | A `requires` or `ensures` clause on a method of `impl Trait for Type`. A trait method's contract lives on the trait's declaration and binds every impl, however it is called, so an impl declares none of its own: move the clause to the trait. A method of an inherent `impl` keeps its contract. Spans the clause. | None. | — |
| `E0219` | A `requires` or `ensures` clause on `main`. Nothing in the program calls `main`, so there is no caller to blame for a false `requires`; check the condition in the body. Spans the clause. | None. | — |
| `E0220` | Type mismatch: an expression's type differs from the type expected there. There are no implicit conversions. | None. | — |
| `E0221` | Unknown value name, or `self` outside a method with a receiver. | Replace the name with the single closest local, function, or prelude variant, when one is close enough. | maybe |
| `E0222` | A literal out of range for its type: an integer literal that does not fit, such as `300` as a `U8`, or a `Float` literal that rounds to infinity, such as `1e999` (the largest `Float` is about `1.7976931348623157e308`). A literal too small for a subnormal rounds to zero and is no error. | None. | — |
| `E0223` | Operator not defined for its operand's type: arithmetic and ordering need numbers (`+` is not for strings), unary `-` needs a signed number, `..` needs integers, and the bitwise and shift operators (`&`, `\|`, `^`, `~`, `<<`, `>>`) need `U8`, `U32` or `U64`, which the message names. On secrets the operators are for the secret integers only, `ct_select` picks between secret integers, `Secret<Bool>` and `Secret<Bytes>`, and `Secret.new` makes those types only. | None. | — |
| `E0224` | Wrong number of arguments in a call or construction. | None. | — |
| `E0225` | Argument label that does not match its parameter or field, or a label on a positional field. | Replace the label with the parameter's name, or remove it. | maybe |
| `E0226` | Named field constructed without its label. | Insert the field's label. | machine |
| `E0227` | Unknown field, or a method used without calling it. | Replace the field with the single closest field, when one is close enough. | maybe |
| `E0228` | Unknown method, variant, or associated function, or an associated function called on a value. `unwrap` and `expect` on an `Option` or `Result` are refused with a message that lists `?`, `unwrap_or` and `match`. A method that only other type arguments have, as `rotl` on a `Secret<Int>`, names the types that have it. | Replace the name with the single closest member, when one is close enough. | maybe |
| `E0229` | Assignment to something that is not a `var` binding: a `let` binding, a parameter, or a field of `self` in a method without `var self`. | Change `let` to `var`, or `self` to `var self`. None for parameters. | machine |
| `E0230` | Mutating method (`var self`) called on something that is not a `var` binding. | Change `let` to `var`, or `self` to `var self`. | machine |
| `E0231` | Call of a value that is not a function. | None. | — |
| `E0232` | `break` or `continue` outside a loop. | None. | — |
| `E0233` | A type that inference cannot work out, such as `let xs = List.new()` with no later use. | None. | — |
| `E0234` | A type name used as a value, or a type that cannot be constructed. | None. | — |
| `E0235` | `for` over a value that is not a `List` or a range of integers. | None. | — |
| `E0236` | A module constant whose initializer names itself, directly (`const A: Int = A`) or through other constants (`A` names `B`, and `B` names `A`). A constant lowers to a function its uses call, so the cycle would call itself until the stack overflowed. The message names the cycle from the constant (`A -> B -> A`). Each constant on a cycle is reported, at its initializer. | None. | — |
| `E0237` | An integer where a `Float` is required: an `Int` or sized integer returned as, passed as, assigned to or combined with a `Float`, as in `x + 1` or `let y: Float = 1`. There is no implicit conversion from an integer to a `Float`, because one above 2^53 would round silently (ADR 0027). Spans the integer. A `Float` where an integer is required stays `E0220`. | None: write the literal with a decimal point, as `1.0`, or convert a value with `.to_float()` (it panics above 2^53, `P0049`) or `.to_float_rounded()`. | — |
| `E0238` | An array of one length where another is required: `Array<U8, 4>` given for `Array<U8, 3>`, or a list literal whose item count is not the length of the array type it is checked against. The length is part of the type (ADR 0071). The message names both lengths. Spans the value. | None: give the value exactly the required number of items, or change the length where the type is written. | — |
| `E0239` | A constant index out of range: `at` or `set` on an `Array` with an integer literal at or past its length. Only an integer literal index is checked at compile time; any other index (`a.at(i)`, `a.at(1 + 2)`, a `const`) stops at run time with `P0002` when out of range. Spans the index. | None: use an index from 0 to the length minus 1, or give the array a longer length. | — |
| `E0240` | An expression statement whose `Result` value is dropped. Discard one deliberately with `let _ = f()`. Spans the expression. | None. | — |
| `E0241` | `?` on a value that is neither a `Result` nor an `Option`. Spans the `?` expression. | None. | — |
| `E0242` | `?` on a `Result` whose error type is not the enclosing function's error type, with no `impl From` to convert it. Spans the `?` expression. | None. | — |
| `E0243` | `?` in a function (or closure) that does not return the same kind: an `Option` in a function returning `Result` (convert with `.ok_or(err)?`), a `Result` in one returning `Option`, or either in one returning neither. Spans the `?` expression. | None. | — |
| `E0250` | A pattern that names no variant or struct. Under ADR 0005 an uppercase name in a pattern is always a fieldless variant, never a binding, so a misspelled `Nnoe` is an error rather than a catch-all. Bare names are the prelude's variants (`None`, `Some`, `Ok`, `Err`); other variants are written `Enum.Variant`. Spans the name. | Replace the name with the single closest variant, qualified when it belongs to a user enum (`Empty` becomes `Shape.Empty`). | maybe |
| `E0251` | A constructor pattern with the wrong number of fields, such as `Some` or `Shape.Square(a, b)`. Spans the pattern. | None. | — |
| `E0252` | A named field matched without its label (`Shape.Circle(r)`) or with the wrong one, or a label on a positional field. | Insert, correct, or remove the label. | maybe |
| `E0253` | A `match` that is not exhaustive, checked with the pattern-usefulness algorithm through nested constructor patterns. Guarded arms never count. `Int` and `String` matches need a `_` or binding arm. Spans the scrutinee; the message lists the missing patterns. | Add an arm for each missing pattern after the last arm, with `todo()` as its body. | placeholders |
| `E0254` | An unreachable arm: the earlier unguarded arms already match every value it does, as with any arm after a `_` or binding arm. Spans the arm's pattern. | None. | — |
| `E0260` | A method called on a value of a generic parameter whose bounds provide no method of that name. A generic body is checked once, against its bounds only. Spans the method name. | Add the bound, when exactly one trait has the method. | maybe |
| `E0261` | An `impl Trait for Type` that leaves out a required method (one without a default body). Spans the trait in the `impl`. | Insert a stub for each missing method before the `impl`'s closing brace, with the trait's signature (`Self` replaced) and `todo()` as its body. A method with generic parameters of its own gets them and their bounds from the trait, renamed only where one would shadow a generic of the `impl`. | placeholders |
| `E0262` | An `impl` method whose signature differs from the trait's, once `Self` and the trait's arguments are replaced. Receiver, parameter types, and return type must all match. Spans the method name. | None. | — |
| `E0263` | An `impl Trait` method that the trait does not declare. Spans the method name. | None. | — |
| `E0264` | A method call that two or more of the receiver's traits (or a parameter's bounds) provide, when the type's own `impl` does not. Spans the method name. Call it qualified instead: `Display.to_string(x)`. | None. | — |
| `E0265` | A type that does not implement a trait it must: `==` and `!=` need `Eq`; a call must satisfy the callee's bounds; a qualified call `Trait.method(x)` needs `x`'s type to implement `Trait`; an interpolation hole needs `Display`; a `Float` key or item of a `SortedMap` or `SortedSet` is refused here, because `Float` is not `Ord` (ADR 0033). Spans the operator expression, the call, or the hole. | On a generic parameter of the enclosing function, add the bound. | maybe |
| `E0266` | A type used as a `Map` key or a `Set` item that is not one: a key or item type needs `Eq` and `Hash` (ADR 0028). The core types are keys (integers, `Bool`, `String`, `Path`, `Bytes`, and an `Option` or `List` of a key type); a struct or enum is a key when it has an `impl Eq` and every field is a key. A `Secret`, or a type that holds one, is refused with `E0351` (not `Eq`) and `E0354` (not `Hash`) instead, and a `Float` is refused as a key once `Float` exists. Reported where a `Map` or `Set` method is called, instead of `E0265`; on a type parameter of the enclosing function, or a type that holds one such as `List<K>`, it stays `E0265`, whose fix adds the bound where the type is the parameter itself. It fires where a `Map` or `Set` method is called, so a `Map<Point, Int>` that is only written in an annotation and never used is accepted. Spans the call. | None: write `impl Eq` for the key type, or key the map (or fill the set) by a field that is a key. | — |
| `E0270` | A `cap fn` used where a plain `fn` is expected: a closure that captures a capability-bearing value (a built-in capability, a `cap` type, a `cap fn`, or a container of one, including a capability-bearing `self`), or a `cap fn` value passed on. The rule is part of type compatibility, so it holds on every route: arguments, returns, assignments, `?`, generic instantiation, and inside type arguments such as `Option<cap fn()>` or `List<cap fn()>`, which never become `Option<fn()>` or `List<fn()>`. A plain `fn` may always be used as a `cap fn`. Where values meet, a plain `fn` and a `cap fn` join to `cap fn` rather than conflicting, as trusted and untrusted text join to untrusted: the elements of a list, `if` and `match` branches, and the arguments of a generic function for one type parameter, including inside type arguments. So `[pure_fn, capturing_closure]` is a `List<cap fn() -> Int>`, and anything that calls its elements must declare `cap fn`. An annotation fixes the flag, so `let fs: List<fn() -> Int> = [pure_fn, capturing_closure]` is still `E0270`. A value already used as a plain `fn`, by flowing into a plain `fn` slot or by being called in a contract, rejects a `cap fn` that arrives later, as with `fs = [capturing_closure]` after `run_all(fs)`. A closure is a `cap fn` when anything it captures turns out capability-bearing, even if that is settled only later in the body (`let g = || xs` before `xs.push(out)`), so a closure already used as a plain `fn` is then `E0270` at the closure. A mutating method's receiver takes what the method writes into it, so `push` cannot add a `cap fn` to a `List<fn()>`. | None. | — |
| `E0271` | Construction of a prelude struct with private fields, such as a built-in capability (`Stdout(handle: 1)`) or `Args`, or a `Secret<String>` made with `Secret.new`. Capabilities cannot be forged; they come from `main`, and secret text comes from `Env.secret`. | None. | — |
| `E0272` | Reading a private field of a prelude type, such as `out.handle`. | None. | — |
| `E0273` | A call of `read_to_string`, `list_dir`, `write`, or `create_dir` on `Fs`, `FsRead`, or `FsWrite`, whether written `read.read_to_string(path)`, qualified as `FsRead.read_to_string(read, path)`, or taken as a value. These types only attenuate, so a file is read or written through a directory capability (`restrict_to`) or a file capability (`restrict_to_file`). The message shows the shape of the fix, such as `fs.restrict_to("<root>").read_to_string(path)`. The root is the programmer's to choose, so there is no machine fix. Spans the call. | None. | — |
| `E0274` | A type argument breaks what a generic body assumes of its type parameter (see above): a capability-bearing type for a parameter that a contract uses or that a plain `fn` closure captures, or a type holding a `Scope` for a parameter that an unscoped closure captures. Checked at a call of a generic function or method, where a bound is satisfied through a generic impl, and at an impl of a trait for its `Self` and its generics. A generic that instantiates the parameter with one of its own passes the assumption on. The message names the type, the parameter, and why it must stay pure. Spans the called function's or method's name, the call when a bound is satisfied through an impl, or the impl's type. | None. | — |
| `E0280` | A contract clause (`requires` or `ensures`) calls a function that is not pure: one with a capability-bearing parameter or receiver, or a `cap fn` value. A generic call is judged once instantiated: it is impure when any argument, parameter, or receiver type is capability-bearing after its generics are solved, as in `apply(log, out)` with `fn apply<T>(f: fn(T), x: T)` and `out: Stdout`. An operator that dispatches to a trait impl is judged the same way: `==` or `!=` on capability-bearing operands (an `Eq` impl), an interpolation hole of a capability-bearing value (a `Display` impl), and a `?` inside a closure that converts a capability-bearing error (a `From` impl). Each is judged again once the body's types are solved, so a value that turns out capability-bearing later, on a loop's next pass, is caught. Spans the call, the comparison, the hole, or the `?`. | None. | — |
| `E0281` | A `requires` or `ensures` condition whose type is not `Bool`. Spans the condition. | None. | — |
| `E0282` | A `?` or a `return` directly inside a `requires` or `ensures` expression, outside any closure. A contract is a condition that evaluates to a `Bool`, so there is no function to leave. A closure in a contract may use both for itself. Spans the `?` expression or the `return` statement. | None. | — |
| `E0290` | Two `impl Trait for Type` that overlap: some instantiation of each implements the same trait, with the same arguments, for the same type, as with `impl<T> Display for Box<T>` and `impl Display for Box<Int>`. An impl that overlaps a prelude impl, such as `impl Eq for Int`, conflicts too. Spans the second impl's trait. | None. | — |
| `E0291` | An inherent `impl` for a prelude type, such as `impl FsRead { ... }`: only the prelude declares methods on its types. Write a free function, or implement a trait. Spans the `impl`'s type. | None. | — |
| `E0292` | A `Scope` handle that could outlive its `scope` block: `Scope` in a function's or method's return type, in a struct or enum field's type, or in the type of a `scope` block's value, including inside wrappers such as `Option<Scope>` or `List<Scope>`. `Scope` stays allowed as a parameter type. A closure that captures a `Scope`, or a value holding one, is **scoped** and cannot escape either: it cannot be a `scope` block's value, be returned, be stored in a field, or be passed to a user function's parameter (a prelude or `std` function, such as `spawn` or `map`, accepts it). A `var` declared outside a `scope` block cannot be left holding the handle or such a closure; this is conservative, and also rejects keeping a closure that captures an enclosing block's handle. Nor can a `var` that already holds a handle, of an enclosing block, take one of an inner block: inside a `scope` block, assigning to a `var` (or `self`) from outside it, or calling a mutating method such as `push` on one, is rejected when the value written mentions a local of the block that holds a `Scope`, such as its handle or a closure capturing it. A closure is scoped by what its captures hold when it is checked, so one that captures a value whose type is known only later, as in `var xs = []` followed by `let g = || xs.len()` and then `xs.push(s)`, is rejected when that type turns out to hold a `Scope`; declare the value with its type first. Spans the type, the closure, or the `scope` expression. | None. | — |
| `E0293` | A call to `todo()` when checking with `--release`. Spans the call. | None. | — |
| `E0294` | A `use` whose path starts with neither `std.` nor `pkg.`: only the standard library and the package's own modules can be imported. Spans the path. | None. | — |
| `E0295` | A `use std.*` of a module that does not exist. Spans the module path. | Replace the path with the single closest module, when one is close enough. | maybe |
| `E0296` | **Unused authority**, when checking with `--release`: a capability-bearing parameter (one the authority report lists under `via`: a capability, a `cap` type, a `cap fn`, a type that carries a capability through a type argument such as `List<Stdout>`, or a parameter of a bounded type parameter) that its function or inherent method never uses. Any read of the parameter counts as a use: a method call on it, passing it on, attenuating it, storing it, returning it, capturing it in a closure, or reading it in a contract. A read of a `let`, `for`, closure parameter, match binding or `scope` handle that shadows it is not a read of it, and neither is `let _ = name`, which only discards it. A method whose signature a trait fixes, in an `impl Trait for Type` or as a trait's default method, is exempt; a receiver is not judged. A leading `_` does not silence it (ADR 0016). Spans the parameter. | Remove the parameter. `machine` on `main`, which nothing calls; `maybe` on any other function, whose callers must change too. | machine on main, maybe elsewhere |
| `E0297` | **Unused authority** in a `cap struct`, when checking with `--release`: a capability-bearing field (one whose type is a capability, a `cap` type, a `cap fn`, or a type that carries a capability through a type argument) that no code in the program reads. Any read counts, in any function, method or module: a field access, which covers calling a method on the field and passing it on, or a `match` pattern that matches the field against a nested pattern, or binds it to a name that is then read. `let _ = value.field` is not a read, and neither is a pattern that discards the field with `_` or binds it to a name nothing reads. A field typed by one of the struct's own type parameters is judged only when that parameter has a bound, as ADR 0002 says. Reported only when the program has no other error but the release check's own (`E0216`, `E0293`, `E0296`), since a body that failed to check may read a field. A leading `_` does not silence it (ADR 0016). Spans the field. | Remove the field. `maybe`: every construction and pattern of the struct changes too. | maybe |
| `E0298` | **Hole note**: a call to `todo()` in a normal check. It is a note, not an error: it refuses nothing, changes no exit code, and appears in the report's `notes` array, not in `diagnostics`. The message names the type the call must give, the names of that type in scope, and the capabilities available there, so code can fill the hole in one step. A release check makes no note: there the same call is `E0293`. Spans the call. | None. | — |
| `E0300` | Untrusted text in a structural position: an `Untrusted<String>` used where trusted `String` is required, such as a `String` parameter, field, or return type, or an `Untrusted<Bytes>` where trusted `Bytes` is. Reported instead of `E0220` when trust is the only difference. Like `E0270`, the rule is part of type compatibility, so it holds on every route, including inside type arguments such as `Option<Untrusted<String>>`. Trusted `String` may always be used as `Untrusted<String>`. The message suggests a validator or `.assume_trusted()`. Spans the expression. Its `related` places are its **flow path**, in order and inside one function: the parameter, field or call where the value got its flag, each step (a binding, an interpolation, a branch, and so on), and the place it is refused; the human report prints each as a `flow:` line. A call of another function starts the path unless its result's type comes from its arguments, and a call given a function has none. A path is exact: where no start is found, or more than one source could apply (a name assigned two flagged values, a field of a value built from several, a result that may come from either of two arguments, or a receiver of a declared `var self` method, which may have written anything into it), there is no path. | None. | — |
| `E0310` | A sink literal, such as `sql"..."`, whose module is not imported. Spans the tag. | Insert `use std.<module>` at the start of the file. | machine |
| `E0311` | A sink literal whose tag no `std.*` module provides, such as `sqll"..."`. Spans the tag. | Replace the tag with the single closest known tag, when one is close enough. | maybe |
| `E0312` | A name that the module does not export, in a `use` brace group (`use std.sql.{Query}`) or a qualified path (`sql.Query`). Spans the name. | Replace the name with the single closest export, when one is close enough. | maybe |
| `E0320` | `Untrusted<T>` where `T` is neither text nor `Bytes`, such as `Untrusted<Int>`, `Untrusted<List<String>>`, `Untrusted<List<U8>>`, or `Untrusted<T>` for a generic `T`. Trust is a flag on text and bytes only; every other type is trusted. Text inside a container is written inside it, as in `List<Untrusted<String>>`. Checked in signatures, declarations, and type annotations in bodies. Spans the `Untrusted<...>` type. | None. | — |
| `E0321` | Classified text flowing into a lower classification, such as a `Classified<String, Confidential>` passed where `String` (`Public`) is required, or a `Classified<String, Restricted>` where `Classified<String, Internal>` is. Reported instead of `E0220` when classification is the only difference. Like `E0300`, the rule is part of type compatibility, so it holds on every route: through a slice or any other prelude text or byte operation, a list, a map, a struct field, a generic's result and string interpolation, all of which give the highest classification of their inputs. The message names the value and both classifications. A classification flows up, never down. Spans the expression. Its `related` places are its **flow path**, as for `E0300`, of the level refused or higher: where the value got it, each step, and the place it is refused; none where more than one source could apply. A level a declaration or `lower` writes starts the path at that call. | None. | — |
| `E0322` | `Classified<T, L>` where `T` is neither text nor `Bytes`, or `L` is not `Public`, `Internal`, `Confidential` or `Restricted`, or an argument is missing. Classification is a flag on text and bytes only; text inside a container is written inside it, as in `List<Classified<String, Internal>>`. Spans the `Classified<...>` type. | None. | — |
| `E0323` | Text or bytes above `Public` passed to a sink: `Stdout.println`, `Stderr.println` (the log path) `dbg`, or a prompt of `std.llm`'s `Model.ask` (its instructions and its data). Each sink has a ceiling (ADR 0029), `Public` by default, and code cannot raise it. The argument may be a value, a string that interpolates classified text, or a list, struct or option that holds it; the message names the value, its classification, the sink and the ceiling. An `Int` or `Bool` made by inspecting classified text is unclassified and may be printed. Spans the argument. Its `related` places are its **flow path**, as for `E0300`, of the level refused or higher: where the value got it, each step, and the place it is refused; none where more than one source could apply. A level a declaration or `lower` writes starts the path at that call. | None. | — |
| `E0325` | `declass.lower(value, level)` where `level` is not written out as one of `Public`, `Internal`, `Confidential`, `Restricted` or `ClassLevel.Public` and so on, such as a variable of type `ClassLevel`. The checker lowers the type by the level, so it must see it. Spans the level. | None. | — |
| `E0326` | `declass.lower(value, level)` where `value` holds no text or bytes, such as an `Int`: there is no classification to lower. Spans the value. | None. | — |
| `E0328` | Text or bytes above the ceiling of a connection, passed to `Connection.send`, `send_bytes` or `HostConnect.exchange_datagram`. A `HostConnect` and the connections it opens have a ceiling (ADR 0029), `Public` unless the capability's type says more, as in `HostConnect<Internal>`; code cannot raise it. The argument may be a value, a string that interpolates classified text, or a list, struct or option that holds it; the message names the value, its classification and the ceiling. Text read from a connection is still untrusted. Spans the argument. Its `related` places are its **flow path**, as for `E0300`, of the level refused or higher: where the value got it, each step, and the place it is refused; none where more than one source could apply. A level a declaration or `lower` writes starts the path at that call. | None. | — |
| `E0329` | `restrict_classification` misused: the level is not written out (`host.restrict_classification(Internal)`), or it is above the ceiling the capability has. Attenuation only lowers a ceiling, and no call raises one. Spans the call, or the level. | None. | — |
| `E0330` | `restrict_classification` on a `std.llm` `Model` with a level above `Public`. A ceiling is `Public` unless the authority baseline raises it, and attenuation only keeps or lowers it, so a higher level would raise it (ADR 0029). The level is written out, as `Public` or `ClassLevel.Public`. Spans the level. | None. | — |
| `E0340` | A module's export written unqualified, such as `Db` after a plain `use std.sql`, which imports only the module. Spans the name. | Qualify it with the module's name: `sql.Db`. | maybe |
| `E0341` | Text where a sink literal type is required, such as a `String`, an `Untrusted<String>`, a string literal, or an interpolated string passed to `Db.query` as query text. Only a `sql"..."` literal makes an `SqlLiteral`, so SQL can't be built from text. Reported instead of `E0220`. Spans the expression. | None. | — |
| `E0350` | A `Secret` interpolated into a string, such as `"Bearer {key}"`, or a value that holds one anywhere inside, such as a `List<Secret<String>>`, an `Option<Secret<String>>`, or a struct with a `Secret` field. Spans the hole, braces included. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply. | None. | — |
| `E0351` | A `Secret` compared with `==` or `!=`, on either side. Spans the comparison. Also reported, without a fix, where a `Secret` must be `Eq`: an `Eq` bound, or a call to `.eq`. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply. | Rewrite `a == b` to `a.constant_time_eq(b)` and `a != b` to `!a.constant_time_eq(b)`, with the secret as the receiver (parenthesized when needed). When both sides are secrets, it rewrites to `a.constant_time_eq_secret(b)` instead, so nothing is exposed. A secret integer rewrites to `a.ct_eq(b)` (`a.ct_eq(b).not()` for `!=`), and a `Secret<Bool>` to `a.xor(b).not()` (`a.xor(b)` for `!=`), with a public operand made secret by `Secret.new`. That rewrite is `maybe`: `ct_eq` and `xor` give a `Secret<Bool>` where `==` gave a `Bool`, so a `Bool` position needs a change of its own. | machine on secret text and bytes, maybe on a secret integer or boolean |
| `E0352` | A `Secret` used where it must be `Display`: a `Display` bound, or a call to `.to_string()`. Spans the call, or the method name. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply, or where a type bound refuses the secret (a hash or ordered key, or a generic's bound). | None. | — |
| `E0353` | A secret deciding a branch: the condition of an `if` or a `while`, a `requires` or `ensures` condition, a `match` scrutinee or guard, a range bound (as in `for i in 0..k`), or an operand of `&&`, `\|\|`, `implies` or `!`. Reported instead of `E0220` and `E0281`. Spans the condition, or the whole `&&`, `\|\|`, `implies` or `!` expression. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply, or where a type bound refuses the secret (a hash or ordered key, or a generic's bound). | For `!a`, rewrite to `a.not()`; for `a && b` and `a \|\| b` with both operands secret, rewrite to `a.and(b)` and `a.or(b)`, which evaluate both. Otherwise none: combine secret conditions with `and`, `or`, `xor`, `not` and `ct_select`. | machine |
| `E0354` | A secret deciding a memory address: a secret as the index, offset, slice bound, length or count of a prelude method (`List.at`, `Bytes.read_u32_be`, `String.slice`, `Bytes.zeroed`, `String.repeat`), or a secret, or a type that holds one, where it must be `Hash`, as a hash key (a `Map` key or a `Set` item): a `Hash` bound, or a call to `.hash()`. Reported instead of `E0220`; a secret passed to an `Int` parameter of the module's own function is a plain `E0220`. Spans the argument, the call, or the method name. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply, or where a type bound refuses the secret (a hash or ordered key, or a generic's bound). | None: index with a public value. | — |
| `E0355` | A secret deciding a variable-time instruction or a panic: an operand of `/` or `%`, or a secret shift amount (the right operand of `<<` or `>>`) or rotation amount (`rotl`, `rotr`). Spans the operation, or the amount of a rotation. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply, or where a type bound refuses the secret (a hash or ordered key, or a generic's bound). | None. | — |
| `E0356` | A secret ordered with `<`, `<=`, `>` or `>=`, on either side, or with `cmp` (a `Secret` is not `Ord`, ADR 0034); a `Secret` key or item of a `SortedMap` or `SortedSet` is refused here too (ADR 0033). Spans the comparison or the method name. Its `related` places are its **flow path**, as for `E0300`, of the secret: where the value became one, each step, and the refused use; none where more than one source could apply, or where a type bound refuses the secret (a hash or ordered key, or a generic's bound). | None: compare for equality with `constant_time_eq` (`ct_eq` on a secret integer), or read the values with `.expose()`. | — |
| `E0357` | A `Secret<Float>`, written as a type (a parameter, a result, a field, a `let` annotation, or inside another type) or made with `Secret.new` of a `Float`. Float arithmetic is not constant-time on common hardware (a subnormal operand is slower), so no secret flows through it. Spans the type, or the call. | None: keep the secret as a secret integer or `Secret<Bytes>`, or read it with `.expose()` where it may be public. | — |
| `E0360` | A name declared by an imported `std` module but not exported by it, written unqualified; or something private to a `std` module written in Oska, such as `std.json`, used from a program: an item, a field, or a struct with private fields, built or matched. Spans the name, or the constructor or pattern. | None: the module keeps it private. | — |
| `E0361` | **Vacuous contract**, when checking with `--release`: a `requires` or `ensures` clause that is constant `true` or `false`, as `ensures \|r\| true`. Literals, comparisons of integer, string and boolean literals and of `()` with `()`, `!`, `&&`, `\|\|` and `implies` are folded, so `x > 0 \|\| true` is constant too. An ordinary check accepts it (ADR 0085). To fix it, write a condition that depends on a value, or remove the clause. Spans the clause. | None: only the author knows what the function promises. | — |
| `E0362` | **Vacuous contract**, when checking with `--release`: a `requires` or `ensures` clause that compares a value with itself, as `r == r` or `xs.n >= xs.n`, with `==`, `!=`, `<`, `<=`, `>` or `>=`. A value that is or holds a `Float` is accepted, since a NaN is not equal to itself, and so is a value of a type parameter, which may be a `Float`. A comparison with a function or method call on either side is accepted, since a call may give another value each time, as `self.next() < self.next()` does. To fix it, compare the value with a different one, or remove the comparison. Spans the comparison. | None: only the author knows what was meant. | — |
| `E0363` | **Vacuous contract**, when checking with `--release`: an `ensures` clause that never uses the result it names, as `ensures \|r\| x > 0`. A function or method whose result type is `()` is exempt: its result holds nothing to promise. A clause already reported as `E0361` or `E0362` is not reported again. To fix it, state something about the result, or move a condition on the inputs to `requires`. Spans the clause. | None: only the author knows what the function promises. | — |
| `E0364` | **Vacuous contract**, when checking with `--release`: the `requires` clauses of one function that no integers can meet, as `x > 0` with `x < 0`, or `x < 0` for a `U8`. Judged are comparisons of an integer name, or a field of one, with an integer literal, combined with `!`, `&&`, `\|\|` and `implies`, within the range of the type; every other condition is taken to allow any value, so clauses that some input meets are never refused, and some that none meets are accepted. A call or method call may change a value, so a name used in one is not judged, and in a function whose `requires` clauses hold a call no field is. A block, `if`, `match` or `scope` in a clause stops judging the same way. A clause already reported as `E0361` or `E0362` is left out. To fix it, change or remove one of the comparisons. Spans the first clause that contradicts those before it. | None: only the author knows which bound is wrong. | — |
| `E0400` | `oska.toml` is malformed: a table header with no `]`, a key with no `=`, no value after `=`, a string that is not closed or has an unknown escape (`\u` and `\U` take exactly 4 and 8 hex digits), text after a value, a carriage return not followed by a line feed, a byte-order mark, or text that is not UTF-8. Spans the offending text; the manifest's path, line and column are in the report. A byte-order mark, or a bare carriage return, is reported alone. | Remove a byte-order mark. | machine |
| `E0401` | `oska.toml` uses TOML outside the strict subset (tables, single-line strings, arrays of strings, comments). The message names the feature: dotted keys, dates, multiline strings, inline tables, arrays of tables, quoted keys, integers, floats, booleans, or nested arrays. Spans the unsupported text. | None. | — |
| `E0402` | An unknown key or table in `oska.toml`: `oska.toml` has the tables `[package]` (keys `name`, `version`, `oska` and `edition`), `[dependencies]`, `[approved]` and `[crypto]` (keys `policy`, `tls_hybrid` and `fips`). A key outside any table is also unknown. Spans the key, or the table's name. | Replace the name with the single closest known name, when one is close enough. | maybe |
| `E0404` | `oska.toml` has no `[package]` table (spans the start of the file), or `[package]` has no `name` or no `version` (spans the table's name). | None. | — |
| `E0405` | A value of the wrong kind: in `[package]`, `name`, `version` or `oska` given as an array; a dependency that is an array, not a string; in `[crypto]`, a `policy` that is not `default`, `cnsa-2.0` or `compat`, or a `tls_hybrid` that is not `true` or `false`; an approval that is a string, not an array of kinds; in `[package]`, a `name` that is not snake_case, or a `version` or `oska` that is not semver (`MAJOR.MINOR.PATCH`, with an optional `-prerelease` and `+build`). Spans the value. | None. | — |
| `E0406` | A key written twice in `[package]`, an alias written twice in `[dependencies]` or in `[approved]`, or a table written twice. Spans the second one's name. | None. | — |
| `E0407` | `oska` in `[package]` names a newer `oskac` than the one running: the package needs that version or newer. `oska` is a minimum, never an exact pin, so a newer `oskac` always accepts it; versions are compared by semver precedence, pre-releases included, so `0.5.0-rc.1` is older than `0.5.0`. The message names both versions and how to install a newer `oskac`. Every command that reads the manifest (`check`, `run`, `test` and `build`) reports it, and reports nothing else: the manifest's other keys and the package's modules may be written for the newer toolchain, so none is checked. Spans the value. | None: install a newer `oskac`, or lower `oska` if the package does not need the newer one. | — |
| `E0408` | A dependency alias in `[dependencies]` that cannot be one: it is not snake_case, it is `pkg` or `std` (which start `use` paths), or it is the first name of a module of the package, so `use <alias>.x` would be ambiguous (the package loader reports this one, `check_alias_clashes`). Spans the alias. | Rename the alias: to its snake_case spelling when the only problem is case or `-`, and, for a module clash, to `<alias>_dep` in `[dependencies]` and `[approved]` (the `use` lines are the author's). | maybe |
| `E0409` | A dependency that is not `"<url>@<minimum version>"` (ADR 0042): no `@`, more than one `@`, a URL with a scheme or that is not a host and a path, a version that is not bare semver, a package at major version 2 or higher whose URL does not end `/v<major>`, or a `/vN` suffix that does not match the version (or on a version below 2). The message starts with the alias. Spans the value. | Remove the scheme or a leading `v` of the version, add or correct the `/vN` suffix, or remove it below major 2 (not when the string is written with escapes). | machine |
| `E0410` | A file or directory name of a module under `src/` that `use pkg.<path>` could not name, or that would read as something else: not snake_case, a keyword such as `fn` or `match`, hidden (starting with `.`), or, as the module path's first name, `pkg` or `std`, which start import paths, or `main`, the entry module. Spans the start of the file. | None: rename the file or directory. | — |
| `E0411` | A symlinked `oska.toml`, or a symlinked file or directory under `src/`. A package's source is what is in its tree, so `oskac` follows no link, and opens each file without following one. A symlink cannot be written in a documentation example, so it has no example. | None: replace the link with the file or directory. | — |
| `E0412` | `main` declared in a module other than `src/main.osk`. Spans the name. | None. | — |
| `E0413` | A directory given to `oskac check`, `run` or `test` that is not a package: it has no `oska.toml`, no `src/` directory, or no `.osk` file under `src/`. The message says how to make one, and names the package above, when the directory is inside one. | None. | — |
| `E0414` | `oskac run` on a library: a package with no `src/main.osk` has no `main` to run. | None. | — |
| `E0415` | An approval problem in `oska.toml` (ADR 0042): a dependency with no entry under its alias in `[approved]` (spans the alias), an `[approved]` entry with no dependency (spans its alias), or an approved kind that is not a capability kind such as `Fs`, `Net`, `Stdout`, `cap fn` or `generic T` (spans the string). | A missing approval is added as `alias = []` and an orphan approval is removed; a kind with stray blanks is trimmed. | maybe |
| `E0417` | A package that is not in the package cache. The message names the package, its version and the cache path, and where the package should be: `<cache>/v1/<url>/<version>/`. The cache is `--package-cache=<dir>`, else `OSKA_PACKAGE_CACHE`, else `packages` under `OSKA_HOME`, else `~/.oska/packages`. Reading never fetches or writes the cache. A cache needs a program that cannot be written in a documentation example, so it has no example. | None: fill the cache with the package at that version, or point `--package-cache` or `OSKA_PACKAGE_CACHE` at a cache that has it. | — |
| `E0418` | A package in the cache that is refused: a symlink or a Windows reparse point, a file that is not regular (a device or a pipe), a file with an execute bit (where the file system shows one), a name that is not a plain path segment (an empty or `.` or `..` segment, a NUL, a backslash or a colon, in the URL, the version or a file), a `commit` that is not one line of 40 hex digits, or a missing `files/` or `commit`. Nothing is followed, so a link cannot lead out of the package. The cache is not a program, so it has no example. | None: refill the cache with the package, as it is at its tag. | — |
| `E0419` | Packages that depend on each other in a cycle (ADR 0010), counting a package that depends on itself. The message lists the packages of the cycle in order, `a` -> `b` -> `a`. Resolution reads the manifests of the packages, which a documentation example cannot hold, so it has no example. | None: remove one dependency of the cycle, or move what the packages share into a package that depends on neither. | — |
| `E0420` | A requirement no cached version satisfies: a package requires `url@version`, minimal version selection picks exactly that version, and it is not in the package cache. The message names the package, the version, who requires it and where the package should be (`<cache>/v1/<url>/<version>/`). It is not `E0417`, which is for a package the build reads and finds missing. A package cache needs a directory on disk, so it has no example. | None: fill the cache with the package at that version or newer, or lower the minimum version in `oska.toml` to one the cache has. | — |
| `E0421` | A cached package whose own `oska.toml` names another version than the directory it is in, so the cache is wrong, not the requirement. A package cache needs a directory on disk, so it has no example. | None: refill the cache with the package as it is at its tag. | — |
| `E0426` | An `oska.lock` that is not a lockfile (ADR 0042): not JSON, a missing, repeated or unknown key, a `commit` or `sha256` that is not lowercase hex of the right length, an `authority` that is not sorted, or packages not sorted bytewise by URL or listed twice. A lockfile is a file on disk and is written by `oskac`, so it has no example. | None: `oskac` writes the file, so delete it and run the command again. | — |
| `E0427` | An `oska.lock` whose `format` is not 2. The message names the format it found. An `oska.lock` written by an `oskac` before the `edition` key is format 1. A lockfile is a file on disk, so it has no example. | None: delete `oska.lock`, then run `oskac check` to write it again, or use the `oskac` that wrote the file. | — |
| `E0428` | A cached package that is not the one `oska.lock` locks: the SHA-256 of its canonical listing differs (the message names the package, its version, and both hashes), or it was fetched at another commit (both commits are named). The package changed after it was locked, or the cache was tampered with. A cache and a lockfile are files on disk, so it has no example. | None: refill the cache with the locked package, or delete `oska.lock` and review the new contents before locking them. | — |
| `E0429` | A cached package whose files have no canonical listing (ADR 0042): a path that is not relative with `/` segments, or that holds an empty or `.` or `..` segment, a NUL, a backslash or a colon, or one path listed twice. The reader refuses these first (`E0418`), so this is a second line of defence. A cache is a directory on disk, so it has no example. | None: refill the cache with the package as it is at its tag. | — |
| `E0430` | A package below an approved dependency has authority that the dependency's `[approved]` array does not cover (ADR 0041, ADR 0042). A package's authority is counted over its `pub` items alone, and the approval of a direct dependency covers the union over every package reachable from it, each kind covered by a kind it can be attenuated into, so a widening anywhere below it fails `check`, `run`, `test` and `build` until it is approved. The message names the package, the kinds and the path of aliases from the direct dependency to it (`json -> text`), and spans the alias in `[approved]`. It needs packages in a package cache, which a documentation example cannot hold, so it has no example. | None: review the package, then add the kinds to the dependency's `[approved]` array, or pin a version that does not need them. | — |
| `E0435` | `oska.lock` would change and `--locked` refuses any change (ADR 0042). `--locked` is the default when `CI` is set and not empty. The message says what changes (the file is missing, or which packages are added, removed or changed) and how to write it. A lockfile is a file on disk, so it has no example. | None: run the command without `--locked` and with `CI` unset to write `oska.lock`, review the change, and commit it. | — |
| `E0436` | `oska.lock` cannot be written: the package directory is read-only or the file cannot be replaced. The message names the operating system's reason. A directory on disk cannot be made read-only in a documentation example, so it has no example. | None: make the package directory writable, or give `--locked` and commit a current `oska.lock`. | — |
| `E0437` | `oskac build --target wasm32` refuses a program that can reach, from `main`, a capability that WASI 0.1 cannot honour: `HostConnect`, `NetConnect`, `Net`, `NetListen`, `LoopbackListen`, `Spawn` or `Sched`, and with them the TLS client and `std.http` (ADR 0047). The message names the capability, the call or parameter that needs it and the function that has it. Code that is linked but never reached does not count, and no flag lifts it. It needs a `--target`, so it has no example. | None: remove the call, or build for a native platform; the table in the [CLI reference](guide/cli-reference.md#the-wasm32-refused-set) gives each capability's fix, and [Building for WebAssembly](guide/wasm32.md) explains the target. | — |
| `E0439` | `edition` in `[package]` is not an edition `oskac` knows (ADR 0052): it is not a four-digit year in a string, or it is a year that has no edition. Spans the value. The message names the editions this `oskac` knows and says that leaving `edition` out means the current one. An `edition` written as an array is `E0405`, and one written twice is `E0406`. A lockfile that names an unknown edition for a package is `E0426`. | None: use a known edition, or leave `edition` out. | — |
| `E0440` | `std.embedded.asset`'s argument is not a literal string with no interpolation hole (ADR 0060). The name of an embedded asset is a build-time constant, never computed at run time, so a variable, an expression, or a string with a `{hole}` fails here, even one built from trusted text. It needs `--embed`, so it has no example. | None: write the asset's name as a plain string literal. | — |
| `E0441` | `std.embedded.asset`'s literal argument names no asset the build embeds: no `--embed` flag and no `[[embed]]` entry in `oska.toml` gives that name (ADR 0060, ticket #1172). The message names the unknown asset. It needs `--embed`, so it has no example. | None: add a `--embed` flag or a `[[embed]]` entry with that name, or fix the typo. | — |
| `E0443` | An `Array` type that is not `Array<T, N>`: not exactly two type arguments, a number as the item type (`Array<3, Int>`), a type as the length (`Array<Int, String>`), a length that is not a decimal integer (`0x10`) or does not fit an `Int`, or a number as a type argument of any other type (`List<3>`). Also a length parameter used as a type (`fn f<const N: Int>(a: N)`) and a type parameter used as a length (`fn f<N>(a: Array<U8, N>)`). A length is a decimal integer literal, a length parameter, or a sum or product of those (`2 * K + 1`); a module `const` is not a length (`Array<U8, K>` is refused), and a type with a length parameter takes the same lengths. The length of an `Array` is part of its type (ADR 0071). The message says which rule failed. Spans the type. | None: write `Array<T, N>` with a type `T` and a length `N`: a decimal integer from 0 to 9223372036854775807, a `const N: Int` parameter, or a sum or product of them. | — |
| `E0446` | A length that is not an integer literal, a length parameter (`const N: Int`), or a sum or product of those: `Array<U8, N - 1>`, `N / 2`, `N % 2`, a name that is not a length parameter (a module `const` included). A length is written with `+` and `*` only (ADR 0071). The message names the operator or name that is refused. Spans the length. | None: write the length with integers, length parameters, `+` and `*`, or name a length parameter. | — |
| `E0447` | A value of a use-once type placed where a copy would happen without a word: a list literal item. The message says why. Spans the item (ADR 0082). | None: keep the value in a variable, or in a struct that is moved. | — |
| `E0448` | A value of a use-once type (`affine` or `linear`, or a struct or enum that holds one) used after it moved: it was bound to another name, passed as an argument, returned, or consumed by an `own self` method, and then named again. The message gives the byte where it moved. A move inside a branch counts after the branch. Spans the later use (ADR 0082). | None: use the value once, borrow it (a method with `self`, or a `ref` parameter), or bind a new value. | — |
| `E0449` | A closure that mentions a local of a use-once type, which would capture it. Spans the name inside the closure (ADR 0082). | None: pass the value to the closure as a parameter. | — |
| `E0450` | A value of a use-once type declared outside a loop and moved in the loop body, so that it is gone on the next round. The message gives the byte of the move. Spans the use on the next round (ADR 0082). | None: move the value before the loop, or bind a new value inside the body. | — |
| `E0451` | A value of a `linear` type that a path ends without consuming: a `linear` local, parameter or struct that is never moved on some path, a `return` before it is used, or an `if` or `match` where only some branches consume it. To consume it, pass it on, return it, or call an `own self` method. The message names the value. Spans the declaration of the value (ADR 0082). | None: consume the value on every path. | — |
| `E0452` | A struct or enum declared `affine` that has a field of a `linear` type declared in the same module, which would let a value that must be consumed be dropped. Spans the field type (ADR 0082). | None: declare the type `linear`. | — |
| `E0453` | A `ref` parameter that is moved: passed on as an ordinary argument, bound to another name, or returned. A `ref` parameter is read in place for the length of the call (ADR 0082). Spans the use. | None: read it in place, pass it on as another `ref` argument, or take the parameter by value. | — |
| `E0454` | A local lent to a `ref` parameter and moved by another argument of the same call, as in `both(t, t)` where the first parameter is `ref`. Spans the moving argument (ADR 0082). | None: pass the value to one parameter only, or lend it to both. | — |
| `E0455` | An associated length (`A.EK`) that cannot be read: `A` is a type parameter bound to no trait that declares the name, `Self.EK` is written outside a trait that declares it, the name is not one the trait declares, or it is written on a concrete type (`MlKem768.EK`), or where a type goes. Spans the length (ADR 0071). | None: bound the parameter with `A: Trait`, declare `const EK: Int` in the trait, or pass the length as a length parameter. | — |
| `E0456` | An `impl` of a trait that declares lengths that does not give one of them, gives one the trait does not declare, or gives one twice. Spans the trait name, or the length's name (ADR 0071). | None: write `const NAME = <length>` for each length the trait declares, and no other. | — |
| `E0457` | An `impl` gives a length that is not an integer, or a sum or product of integers and the lengths of its own type parameters, such as `5 - 1` or a type name. Spans the value (ADR 0071). | None: write the length with integers, `+`, `*` and `A.EK` of the impl's own type parameters. | — |
| `E0458` | `oskac check` found a call that reaches a parameter set the project's `[crypto] policy` does not allow: ML-KEM-512 and ML-DSA-44 under `default`, anything but ML-KEM-1024 and ML-DSA-87 under `cnsa-2.0`. Spans the call that reaches it; the message names the function that does (ADR 0061). | None: use the parameter set the message names, or set `[crypto] policy = "compat"` in `oska.toml`. | — |
| `E0459` | `oskac check` found a call that reaches a quantum-vulnerable algorithm (X25519, Ed25519, ECDSA, RSA, ECDH P-256) on or after the date the policy disallows it: 2036-01-01 under `default` and `compat`, 2031-01-01 under `cnsa-2.0`. From the earlier deprecation date it is a note and refuses nothing. The date is the system clock's, or `--today DATE` or `OSKA_TODAY` (ADR 0061). Spans the call that reaches it. | None: move to ML-KEM or ML-DSA, with the hybrid until peers support it. | — |
| `E0460` | FIPS mode (`[crypto] fips = true` in `oska.toml`, or `oskac check --fips`) found a call that reaches X25519 with no ML-KEM beside it, which the mode refuses; with `[crypto] tls_hybrid = false`, a call that reaches X25519 through TLS is one too. The hybrid X25519MLKEM768, ML-KEM-768 and ML-KEM-1024 pass. Spans the call. FIPS mode uses only approved algorithms, implemented in Oska: Oska is not FIPS 140-3 validated (ADR 0061). | None: use the hybrid (`std.hybrid`, or `tls_hybrid = true`) or ML-KEM. | — |

`E0403`, which refused a `[dependencies]` table, is retired: the table is read now, and its code is never reused.

### Checker examples

Each code has a program that fails with exactly that code and the same program fixed. `E0411` has no example: a symlink cannot be written in a documentation example. `E0417` has no example: a package cache is a directory on disk, which a documentation example cannot hold. `E0418` has no example: it needs a cache with a symlink or another refused file in it, which a documentation example cannot hold. `E0419` has no example: it needs the manifests of several packages in a cache, which a documentation example cannot hold. `E0420` has no example: it needs a package cache, which a documentation example cannot hold. `E0421` has no example: it needs a package cache with a wrong package in it, which a documentation example cannot hold. `E0426` has no example: a lockfile is a file on disk, which a documentation example cannot hold. `E0427` has no example: it needs a lockfile of another format, a file on disk. `E0428` has no example: it needs a package cache and a lockfile that disagree, files on disk. `E0429` has no example: it needs a package cache with a path that cannot be listed, a directory on disk. `E0430` has no example: it needs a package cache with a widening package in it, a directory on disk. `E0435` has no example: it needs a lockfile that is out of date, a file on disk. `E0436` has no example: it needs a package directory that cannot be written. `E0437` has no example: it needs a `--target`. `E0440` has no example: it needs `--embed`, which a documentation example cannot give. `E0441` has no example: it needs `--embed`, which a documentation example cannot give.

Each package example is a whole package, written as its files one after another: a line `==> path <==` starts a file. `oskac check` runs the package (`run` and `tests` in the block's info string run it, or test it, instead).

#### `E0200`

```oska error=E0200
fn greet(name: Strng) {}
```

```oska fixed=E0200
fn greet(name: String) {}
```

#### `E0201`

```oska error=E0201
fn show(x: Display) {}
```

```oska fixed=E0201
fn show<T: Display>(x: T) -> Untrusted<String> {
    x.to_string()
}
```

#### `E0202`

```oska error=E0202
fn helper() {}

fn helper() {}
```

```oska fixed=E0202
fn helper() {}

fn other_helper() {}
```

#### `E0203`

```oska error=E0203
use pkg.util

fn main() {}
```

```oska fixed=E0203
fn main() {}
```

#### `E0204`

```oska error=E0204 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.utils

fn main() {}
==> src/util.osk <==
pub(pkg) fn shout(s: String) -> String {
    "{s}!"
}
```

```oska fixed=E0204 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.util

fn main() {}
==> src/util.osk <==
pub(pkg) fn shout(s: String) -> String {
    "{s}!"
}
```

#### `E0205`

```oska error=E0205 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.util.{shuot}

fn main() {}
==> src/util.osk <==
pub(pkg) fn shout(s: String) -> String {
    "{s}!"
}
```

```oska fixed=E0205 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.util.{shout}

fn main() {}
==> src/util.osk <==
pub(pkg) fn shout(s: String) -> String {
    "{s}!"
}
```

#### `E0206`

```oska error=E0206 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.util.{shout}

fn main() {}
==> src/util.osk <==
fn shout(s: String) -> String {
    "{s}!"
}
```

```oska fixed=E0206 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.util.{shout}

fn main() {}
==> src/util.osk <==
pub(pkg) fn shout(s: String) -> String {
    "{s}!"
}
```

#### `E0207`

```oska error=E0207 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.a

fn main() {}
==> src/a.osk <==
use pkg.b

pub(pkg) fn one() -> Int {
    1
}
==> src/b.osk <==
use pkg.a

pub(pkg) fn two() -> Int {
    2
}
```

```oska fixed=E0207 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.a

fn main() {}
==> src/a.osk <==
use pkg.b

pub(pkg) fn one() -> Int {
    1
}
==> src/b.osk <==
pub(pkg) fn two() -> Int {
    2
}
```

#### `E0208`

```oska error=E0208 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.a.util
use pkg.b.util

fn main() {}
==> src/a/util.osk <==
pub(pkg) fn one() -> Int {
    1
}
==> src/b/util.osk <==
pub(pkg) fn two() -> Int {
    2
}
```

```oska fixed=E0208 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
use pkg.a.util
use pkg.b.util.{two}

fn main() {}
==> src/a/util.osk <==
pub(pkg) fn one() -> Int {
    1
}
==> src/b/util.osk <==
pub(pkg) fn two() -> Int {
    2
}
```

#### `E0209`

```oska error=E0209
use std.rt

fn main() {}
```

```oska fixed=E0209
fn main() {}
```

#### `E0210`

```oska error=E0210
struct Logger { out: Stdout }
```

```oska fixed=E0210
cap struct Logger { out: Stdout }
```

#### `E0211`

```oska error=E0211
fn main(count: Int) {}
```

```oska fixed=E0211
fn main(io: Stdout) {
    let _ = io.println("hi")
}
```

#### `E0212`

```oska error=E0212
fn main() -> Int {
    0
}
```

```oska fixed=E0212
fn main() {}
```

#### `E0213`

```oska error=E0213
struct point { x: Int }
```

```oska fixed=E0213
struct Point { x: Int }
```

#### `E0214`

```oska error=E0214
fn Double(n: Int) -> Int {
    n * 2
}
```

```oska fixed=E0214
fn double(n: Int) -> Int {
    n * 2
}
```

#### `E0215`

```oska error=E0215
struct Loop { me: Loop }
```

```oska fixed=E0215
struct Node { next: Option<Node> }
```

#### `E0216`

```oska error=E0216 release
fn main() {
    let x = dbg(1)
}
```

```oska fixed=E0216 release
fn main() {
    let x = 1
}
```

#### `E0217`

```oska error=E0217
fn main(docs: DirRead) {}
```

```oska fixed=E0217
fn main(fs: FsRead) {
    let docs = fs.restrict_to("docs")
}
```

#### `E0218`

```oska error=E0218
trait Shape {
    fn size(self) -> Int
}

struct Square { side: Int }

impl Shape for Square {
    fn size(self) -> Int
        ensures |r| r > 0
    {
        self.side
    }
}
```

```oska fixed=E0218
trait Shape {
    fn size(self) -> Int
        ensures |r| r > 0
}

struct Square { side: Int }

impl Shape for Square {
    fn size(self) -> Int {
        self.side
    }
}
```

#### `E0219`

```oska error=E0219
fn main()
    requires 1 > 0
{
}
```

```oska fixed=E0219
fn main() {
    let ready = 1 > 0
}
```

#### `E0220`

```oska error=E0220
fn main() {
    let x: Int = "one"
}
```

```oska fixed=E0220
fn main() {
    let x: Int = 1
}
```

#### `E0221`

```oska error=E0221
fn main() {
    let count = 1
    let total = cuont + 1
}
```

```oska fixed=E0221
fn main() {
    let count = 1
    let total = count + 1
}
```

#### `E0222`

```oska error=E0222
fn main() {
    let x: U8 = 300
}
```

```oska fixed=E0222
fn main() {
    let x: U8 = 200
}
```

#### `E0223`

```oska error=E0223
fn main() {
    let text = "a" + "b"
}
```

```oska fixed=E0223
fn main() {
    let a = "a"
    let b = "b"
    let text = "{a}{b}"
}
```

#### `E0224`

```oska error=E0224
fn add(a: Int, b: Int) -> Int {
    a + b
}

fn main() {
    let n = add(1)
}
```

```oska fixed=E0224
fn add(a: Int, b: Int) -> Int {
    a + b
}

fn main() {
    let n = add(1, 2)
}
```

#### `E0225`

```oska error=E0225
fn add(a: Int, b: Int) -> Int {
    a + b
}

fn main() {
    let n = add(x: 1, b: 2)
}
```

```oska fixed=E0225
fn add(a: Int, b: Int) -> Int {
    a + b
}

fn main() {
    let n = add(a: 1, b: 2)
}
```

#### `E0226`

```oska error=E0226
struct Point { x: Int, y: Int }

fn main() {
    let p = Point(1, 2)
}
```

```oska fixed=E0226
struct Point { x: Int, y: Int }

fn main() {
    let p = Point(x: 1, y: 2)
}
```

#### `E0227`

```oska error=E0227
struct Point { x: Int, y: Int }

fn main() {
    let p = Point(x: 1, y: 2)
    let z = p.z
}
```

```oska fixed=E0227
struct Point { x: Int, y: Int }

fn main() {
    let p = Point(x: 1, y: 2)
    let z = p.x
}
```

#### `E0228`

```oska error=E0228
fn main() {
    let t = "  hi ".trimm()
}
```

```oska fixed=E0228
fn main() {
    let t = "  hi ".trim()
}
```

#### `E0229`

```oska error=E0229
fn main() {
    let x = 1
    x = 2
}
```

```oska fixed=E0229
fn main() {
    var x = 1
    x = 2
}
```

#### `E0230`

```oska error=E0230
struct Counter { count: Int }

impl Counter {
    fn tick(var self) {
        self.count = self.count + 1
    }
}

fn main() {
    let c = Counter(count: 0)
    c.tick()
}
```

```oska fixed=E0230
struct Counter { count: Int }

impl Counter {
    fn tick(var self) {
        self.count = self.count + 1
    }
}

fn main() {
    var c = Counter(count: 0)
    c.tick()
}
```

#### `E0231`

```oska error=E0231
fn main() {
    let x = 1
    x()
}
```

```oska fixed=E0231
fn main() {
    let f = || 1
    let y = f()
}
```

#### `E0232`

```oska error=E0232
fn main() {
    break
}
```

```oska fixed=E0232
fn main() {
    while true {
        break
    }
}
```

#### `E0233`

```oska error=E0233
fn main() {
    let xs = List.new()
}
```

```oska fixed=E0233
fn main() {
    let xs: List<Int> = List.new()
}
```

#### `E0234`

```oska error=E0234
fn main() {
    let x = Int
}
```

```oska fixed=E0234
fn main() {
    let x = 1
}
```

#### `E0235`

```oska error=E0235
fn main() {
    for i in 5 {
        let j = i
    }
}
```

```oska fixed=E0235
fn main() {
    for i in 0..5 {
        let j = i
    }
}
```

#### `E0236`

```oska error=E0236
const A: Int = B
const B: Int = A
```

```oska fixed=E0236
const A: Int = B
const B: Int = 1
```

#### `E0237`

```oska error=E0237
fn mean(total: Float, count: Int) -> Float {
    total / count
}
```

```oska fixed=E0237
fn mean(total: Float, count: Float) -> Float {
    total / count
}
```

#### `E0238`

```oska error=E0238
fn main(io: Stdout) {
    let key: Array<U8, 4> = [1, 2, 3]
    let n = key.len()
    let _ = io.println("{n}")
}
```

```oska fixed=E0238
fn main(io: Stdout) {
    let key: Array<U8, 3> = [1, 2, 3]
    let n = key.len()
    let _ = io.println("{n}")
}
```

#### `E0239`

```oska error=E0239
fn main(io: Stdout) {
    let a: Array<Int, 3> = [10, 20, 30]
    let x = a.at(3)
    let _ = io.println("{x}")
}
```

```oska fixed=E0239
fn main(io: Stdout) {
    let a: Array<Int, 3> = [10, 20, 30]
    let x = a.at(2)
    let _ = io.println("{x}")
}
```

#### `E0240`

```oska error=E0240
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("hi")
    Ok(())
}
```

```oska fixed=E0240
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("hi")?
    Ok(())
}
```

#### `E0241`

```oska error=E0241
fn first() -> Option<Int> {
    let n = 1?
    Some(n)
}
```

```oska fixed=E0241
fn first() -> Option<Int> {
    let n = 1
    Some(n)
}
```

#### `E0242`

```oska error=E0242
fn parse() -> Result<Int, String> {
    Err("bad")
}

fn run() -> Result<Int, Int> {
    let n = parse()?
    Ok(n)
}
```

```oska fixed=E0242
fn parse() -> Result<Int, String> {
    Err("bad")
}

fn run() -> Result<Int, String> {
    let n = parse()?
    Ok(n)
}
```

#### `E0243`

```oska error=E0243
fn double(x: Option<Int>) -> Result<Int, String> {
    let n = x?
    Ok(n * 2)
}
```

```oska fixed=E0243
fn double(x: Option<Int>) -> Result<Int, String> {
    let n = x.ok_or("missing")?
    Ok(n * 2)
}
```

#### `E0250`

```oska error=E0250
fn count(x: Option<Int>) -> Int {
    match x {
        Some(n) => n
        Nnoe => 0
    }
}
```

```oska fixed=E0250
fn count(x: Option<Int>) -> Int {
    match x {
        Some(n) => n
        None => 0
    }
}
```

#### `E0251`

```oska error=E0251
fn count(x: Option<Int>) -> Int {
    match x {
        Some => 1
        None => 0
    }
}
```

```oska fixed=E0251
fn count(x: Option<Int>) -> Int {
    match x {
        Some(_) => 1
        None => 0
    }
}
```

#### `E0252`

```oska error=E0252
enum Shape {
    Circle { radius: Int },
    Empty,
}

fn size(s: Shape) -> Int {
    match s {
        Shape.Circle(r) => r
        Shape.Empty => 0
    }
}
```

```oska fixed=E0252
enum Shape {
    Circle { radius: Int },
    Empty,
}

fn size(s: Shape) -> Int {
    match s {
        Shape.Circle(radius: r) => r
        Shape.Empty => 0
    }
}
```

#### `E0253`

```oska error=E0253
fn count(x: Option<Int>) -> Int {
    match x {
        Some(n) => n
    }
}
```

```oska fixed=E0253
fn count(x: Option<Int>) -> Int {
    match x {
        Some(n) => n
        None => 0
    }
}
```

#### `E0254`

```oska error=E0254
fn count(x: Option<Int>) -> Int {
    match x {
        _ => 0
        Some(n) => n
    }
}
```

```oska fixed=E0254
fn count(x: Option<Int>) -> Int {
    match x {
        Some(n) => n
        _ => 0
    }
}
```

#### `E0260`

```oska error=E0260
trait Measure {
    fn size(self) -> Int
}

fn total<T>(x: T) -> Int {
    x.size()
}
```

```oska fixed=E0260
trait Measure {
    fn size(self) -> Int
}

fn total<T: Measure>(x: T) -> Int {
    x.size()
}
```

#### `E0261`

```oska error=E0261
trait Shape {
    fn area(self) -> Int
    fn name(self) -> String
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> Int {
        self.side * self.side
    }
}
```

```oska fixed=E0261
trait Shape {
    fn area(self) -> Int
    fn name(self) -> String
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> Int {
        self.side * self.side
    }
    fn name(self) -> String {
        "square"
    }
}
```

#### `E0262`

```oska error=E0262
trait Shape {
    fn area(self) -> Int
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> String {
        "big"
    }
}
```

```oska fixed=E0262
trait Shape {
    fn area(self) -> Int
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> Int {
        self.side * self.side
    }
}
```

#### `E0263`

```oska error=E0263
trait Shape {
    fn area(self) -> Int
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> Int {
        self.side * self.side
    }
    fn name(self) -> String {
        "square"
    }
}
```

```oska fixed=E0263
trait Shape {
    fn area(self) -> Int
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> Int {
        self.side * self.side
    }
}

impl Square {
    fn name(self) -> String {
        "square"
    }
}
```

#### `E0264`

```oska error=E0264
trait Short {
    fn describe(self) -> String
}

trait Long {
    fn describe(self) -> String
}

struct Cat { name: String }

impl Short for Cat {
    fn describe(self) -> String {
        "cat"
    }
}

impl Long for Cat {
    fn describe(self) -> String {
        "a cat"
    }
}

fn show(c: Cat) -> String {
    c.describe()
}
```

```oska fixed=E0264
trait Short {
    fn describe(self) -> String
}

trait Long {
    fn describe(self) -> String
}

struct Cat { name: String }

impl Short for Cat {
    fn describe(self) -> String {
        "cat"
    }
}

impl Long for Cat {
    fn describe(self) -> String {
        "a cat"
    }
}

fn show(c: Cat) -> String {
    Short.describe(c)
}
```

#### `E0265`

```oska error=E0265
struct Point { x: Int }

fn main() {
    let a = Point(x: 1)
    let b = Point(x: 1)
    let same = a == b
}
```

```oska fixed=E0265
struct Point { x: Int }

fn main() {
    let a = Point(x: 1)
    let b = Point(x: 1)
    let same = a.x == b.x
}
```

#### `E0266`

```oska error=E0266
struct Point { x: Int }

fn main() {
    var seen: Map<Point, Int> = Map.new()
    seen.put(Point(x: 1), 1)
}
```

```oska fixed=E0266
struct Point { x: Int }

fn main() {
    var seen: Map<Int, Int> = Map.new()
    seen.put(1, 1)
}
```

#### `E0270`

```oska error=E0270
fn apply(f: fn()) {
    f()
}

fn main(io: Stdout) {
    apply(|| {
        let _ = io.println("hi")
    })
}
```

```oska fixed=E0270
fn apply(f: cap fn()) {
    f()
}

fn main(io: Stdout) {
    apply(|| {
        let _ = io.println("hi")
    })
}
```

#### `E0271`

```oska error=E0271
fn main() {
    let out = Stdout(handle: 1)
}
```

```oska fixed=E0271
fn main(out: Stdout) {
    let _ = out.println("hi")
}
```

#### `E0272`

```oska error=E0272
fn main(out: Stdout) {
    let h = out.handle
}
```

```oska fixed=E0272
fn main(out: Stdout) {
    let _ = out.println("hi")
}
```

#### `E0273`

```oska error=E0273
fn count(fs: FsRead, path: Path) -> Result<Int, IoError> {
    Ok(fs.read_to_string(path)?.len())
}
```

```oska fixed=E0273
fn count(fs: FsRead, path: Path) -> Result<Int, IoError> {
    Ok(fs.restrict_to("/srv/app").read_to_string(path)?.len())
}
```

#### `E0274`

```oska error=E0274
trait Speak {
    fn ok(self) -> Bool
}

impl Speak for Stdout {
    fn ok(self) -> Bool {
        let _ = self.println("checking")
        true
    }
}

fn check<T: Speak>(x: T) -> Int
    requires x.ok()
{
    1
}

fn main(out: Stdout) {
    let n = check(out)
}
```

```oska fixed=E0274
trait Speak {
    fn ok(self) -> Bool
}

impl Speak for Int {
    fn ok(self) -> Bool {
        self > 0
    }
}

fn check<T: Speak>(x: T) -> Int
    requires x.ok()
{
    1
}

fn main() {
    let n = check(5)
}
```

#### `E0280`

```oska error=E0280
fn ready(io: Stdout) -> Bool {
    true
}

fn run(io: Stdout) -> Int
    requires ready(io)
{
    1
}
```

```oska fixed=E0280
fn ready(n: Int) -> Bool {
    n > 0
}

fn run(n: Int) -> Int
    requires ready(n)
{
    1
}
```

#### `E0281`

```oska error=E0281
fn run(n: Int) -> Int
    requires n
{
    n
}
```

```oska fixed=E0281
fn run(n: Int) -> Int
    requires n > 0
{
    n
}
```

#### `E0282`

```oska error=E0282
fn first(xs: List<Int>) -> Option<Int> {
    xs.get(0)
}

fn run(xs: List<Int>) -> Int
    requires first(xs)? > 0
{
    1
}
```

```oska fixed=E0282
fn run(xs: List<Int>) -> Int
    requires xs.len() > 0
{
    1
}
```

#### `E0290`

```oska error=E0290
struct Box<T> { value: T }

impl<T> Display for Box<T> {
    fn to_string(self) -> String {
        "box"
    }
}

impl Display for Box<Int> {
    fn to_string(self) -> String {
        "int box"
    }
}
```

```oska fixed=E0290
struct Box<T> { value: T }

impl<T> Display for Box<T> {
    fn to_string(self) -> String {
        "box"
    }
}
```

#### `E0291`

```oska error=E0291
impl FsRead {
    fn docs(self) -> DirRead {
        self.restrict_to("docs")
    }
}
```

```oska fixed=E0291
fn docs(fs: FsRead) -> DirRead {
    fs.restrict_to("docs")
}
```

#### `E0292`

```oska error=E0292
fn leak() -> Scope {
    scope |s| { s }
}
```

```oska fixed=E0292
fn work() -> Int {
    1
}

fn run() -> Int {
    scope |s| {
        let task = s.spawn(|| work())
        task.join()
    }
}
```

#### `E0293`

```oska error=E0293 release
fn main() {
    todo()
}
```

```oska fixed=E0293 release
fn main() {}
```

#### `E0294`

```oska error=E0294
use mylib.helpers

fn main() {}
```

```oska fixed=E0294
use std.html

fn main() {}
```

#### `E0295`

```oska error=E0295
use std.htm

fn main() {}
```

```oska fixed=E0295
use std.html

fn main() {}
```

#### `E0296`

```oska error=E0296 release
fn main(out: Stdout, net: Net) {
    let _ = out.println("hi")
}
```

```oska fixed=E0296 release
fn main(out: Stdout) {
    let _ = out.println("hi")
}
```

#### `E0297`

```oska error=E0297 release
cap struct Tools {
    out: Stdout,
    net: Net,
}

fn main(out: Stdout, net: Net) {
    let tools = Tools(out: out, net: net)
    let _ = tools.out.println("hi")
}
```

```oska fixed=E0297 release
cap struct Tools {
    out: Stdout,
}

fn main(out: Stdout) {
    let tools = Tools(out: out)
    let _ = tools.out.println("hi")
}
```

#### `E0298`

```oska error=E0298 note
fn main(out: Stdout) {
    let n: Int = todo()
}
```

```oska fixed=E0298 note
fn main(out: Stdout) {
    let n: Int = 1
}
```

#### `E0300`

```oska error=E0300
fn greet(name: String) -> String {
    "Hello, {name}"
}

fn show(user: Untrusted<String>) -> String {
    greet(user)
}
```

```oska fixed=E0300
fn greet(name: Untrusted<String>) -> Untrusted<String> {
    "Hello, {name}"
}

fn show(user: Untrusted<String>) -> Untrusted<String> {
    greet(user)
}
```

#### `E0310`

```oska error=E0310
fn main() {
    let query = sql"SELECT 1"
}
```

```oska fixed=E0310
use std.sql

fn main() {
    let query = sql"SELECT 1"
}
```

#### `E0311`

```oska error=E0311
use std.sql

fn main() {
    let query = sqll"SELECT 1"
}
```

```oska fixed=E0311
use std.sql

fn main() {
    let query = sql"SELECT 1"
}
```

#### `E0312`

```oska error=E0312
use std.sql.{SqlLitreal}

fn main() {}
```

```oska fixed=E0312
use std.sql.{SqlLiteral}

fn main() {}
```

#### `E0320`

```oska error=E0320
fn count(n: Untrusted<Int>) {}
```

```oska fixed=E0320
fn count(n: Int) {}
```

#### `E0321`

```oska error=E0321
fn log_line(line: String) {}

fn show(email: Classified<String, Confidential>) {
    log_line(email)
}
```

```oska fixed=E0321
fn log_line(line: Classified<String, Confidential>) {}

fn show(email: Classified<String, Confidential>) {
    log_line(email)
}
```

#### `E0322`

```oska error=E0322
fn count(n: Classified<Int, Internal>) {}
```

```oska fixed=E0322
fn count(n: Int) {}
```

#### `E0323`

```oska error=E0323
fn show(io: Stdout, email: Classified<String, Confidential>) -> Result<(), IoError> {
    io.println(email)
}
```

```oska fixed=E0323
fn show(io: Stdout, email: Classified<String, Confidential>) -> Result<(), IoError> {
    let n = email.len()
    io.println("{n} characters")
}
```

#### `E0325`

```oska error=E0325
fn show(declass: Declassify, email: Classified<String, Confidential>, level: ClassLevel) -> String {
    declass.lower(email, level)
}
```

```oska fixed=E0325
fn show(declass: Declassify, email: Classified<String, Confidential>, level: ClassLevel) -> String {
    declass.lower(email, Public)
}
```

#### `E0326`

```oska error=E0326
fn show(declass: Declassify, n: Int) -> Int {
    declass.lower(n, Public)
}
```

```oska fixed=E0326
fn show(declass: Declassify, n: Int) -> Int {
    n
}
```

#### `E0328`

```oska error=E0328
fn leak(host: HostConnect, email: Classified<String, Confidential>) {
    match host.connect() {
        Ok(c) => { let _ = c.send(email) }
        Err(_) => {}
    }
}
```

```oska fixed=E0328
fn leak(host: HostConnect<Confidential>, email: Classified<String, Confidential>) {
    match host.connect() {
        Ok(c) => { let _ = c.send(email) }
        Err(_) => {}
    }
}
```

#### `E0329`

```oska error=E0329
fn narrow(host: HostConnect) -> HostConnect {
    host.restrict_classification(Confidential)
}
```

```oska fixed=E0329
fn narrow(host: HostConnect<Confidential>) -> HostConnect<Internal> {
    host.restrict_classification(Internal)
}
```

#### `E0330`

```oska error=E0330
use std.budget.{Budget}
use std.llm

fn ask(model: llm.Model, budget: Budget) -> Result<Untrusted<String>, llm.LlmError> {
    model.restrict_classification(Confidential).ask(budget, "Say hello", "hi")
}
```

```oska fixed=E0330
use std.budget.{Budget}
use std.llm

fn ask(model: llm.Model, budget: Budget) -> Result<Untrusted<String>, llm.LlmError> {
    model.restrict_classification(Public).ask(budget, "Say hello", "hi")
}
```

#### `E0340`

```oska error=E0340
use std.sql

fn run(q: SqlLiteral) {}
```

```oska fixed=E0340
use std.sql

fn run(q: sql.SqlLiteral) {}
```

#### `E0341`

```oska error=E0341
use std.sql

fn run(db: sql.Db, id: Untrusted<String>) {
    let rows = db.query("SELECT * FROM users", [id])
}
```

```oska fixed=E0341
use std.sql

fn run(db: sql.Db, id: Untrusted<String>) {
    let rows = db.query(sql"SELECT * FROM users WHERE id = ?", [id])
}
```

#### `E0350`

```oska error=E0350
fn main(env: Env) {
    let key = env.secret("API_KEY")
    let header = "Bearer {key}"
}
```

```oska fixed=E0350
fn main(env: Env) {
    let key = env.secret("API_KEY")
    let value = key.expose()
    let header = "Bearer {value}"
}
```

#### `E0351`

```oska error=E0351
fn main(env: Env) {
    let key = env.secret("API_KEY")
    let ok = key == "hunter2"
}
```

```oska fixed=E0351
fn main(env: Env) {
    let key = env.secret("API_KEY")
    let ok = key.constant_time_eq("hunter2")
}
```

#### `E0352`

```oska error=E0352
fn main(env: Env) {
    let key = env.secret("API_KEY")
    let text = key.to_string()
}
```

```oska fixed=E0352
fn main(env: Env) {
    let key = env.secret("API_KEY")
    let text = key.expose()
}
```

#### `E0353`

```oska error=E0353
fn both(a: Secret<Bool>, b: Secret<Bool>) -> Secret<Bool> {
    a && b
}
```

```oska fixed=E0353
fn both(a: Secret<Bool>, b: Secret<Bool>) -> Secret<Bool> {
    a.and(b)
}
```

#### `E0354`

```oska error=E0354
fn lookup(table: List<U8>, k: Secret<U32>) -> U8 {
    table.at(k)
}
```

```oska fixed=E0354
fn lookup(table: List<U8>, i: Int) -> U8 {
    table.at(i)
}
```

#### `E0355`

```oska error=E0355
fn halve(k: Secret<U32>) -> Secret<U32> {
    k / 2
}
```

```oska fixed=E0355
fn halve(k: Secret<U32>) -> Secret<U32> {
    k >> 1
}
```

#### `E0356`

```oska error=E0356
fn small(k: Secret<U32>) -> Bool {
    k < 16
}
```

```oska fixed=E0356
fn small(k: Secret<U32>) -> Secret<Bool> {
    (k >> 4).ct_eq(Secret.new(0))
}
```

#### `E0357`

```oska error=E0357
fn scale(k: Secret<Float>) {
}
```

```oska fixed=E0357
fn scale(k: Secret<U64>) {
}
```

#### `E0360`

```oska error=E0360
use std.json

fn zero() -> json.Number {
    json.Number(text: "0")
}
```

```oska fixed=E0360
use std.json

fn zero() -> json.Number {
    json.Number.from_int(0)
}
```

#### `E0361`

```oska error=E0361 release
fn double(n: Int) -> Int ensures |r| true {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

```oska fixed=E0361 release
fn double(n: Int) -> Int ensures |r| r == n * 2 {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

#### `E0362`

```oska error=E0362 release
fn double(n: Int) -> Int ensures |r| r == r {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

```oska fixed=E0362 release
fn double(n: Int) -> Int ensures |r| r == n * 2 {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

#### `E0363`

```oska error=E0363 release
fn double(n: Int) -> Int ensures |r| n >= 0 {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

```oska fixed=E0363 release
fn double(n: Int) -> Int requires n >= 0 ensures |r| r >= n {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

#### `E0364`

```oska error=E0364 release
fn double(n: Int) -> Int requires n > 0 requires n < 0 ensures |r| r > n {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

```oska fixed=E0364 release
fn double(n: Int) -> Int requires n > 0 requires n < 100 ensures |r| r > n {
    n * 2
}

fn main() {
    let _ = double(1)
}
```

#### `E0400`

```oska error=E0400 package
==> oska.toml <==
[package]
name = "demo
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0400 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0401`

```oska error=E0401 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
released = 2026-11-10
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0401 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0402`

```oska error=E0402 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
licence = "MIT"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0402 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0404`

```oska error=E0404 package
==> oska.toml <==
[package]
name = "demo"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0404 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0405`

```oska error=E0405 package
==> oska.toml <==
[package]
name = "demo"
version = "1.0"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0405 package
==> oska.toml <==
[package]
name = "demo"
version = "1.0.0"
==> src/main.osk <==
fn main() {}
```

#### `E0406`

```oska error=E0406 package
==> oska.toml <==
[package]
name = "demo"
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0406 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0407`

```oska error=E0407 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
oska = "999.0.0"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0407 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
oska = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0408`

```oska error=E0408 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"

[dependencies]
Json = "github.com/acme/json@1.2.0"

[approved]
Json = []
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0408 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"

[dependencies]
json = "github.com/acme/json@1.2.0"

[approved]
json = []
==> src/main.osk <==
fn main() {}
```

#### `E0409`

```oska error=E0409 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"

[dependencies]
json = "github.com/acme/json@2.0.0"

[approved]
json = []
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0409 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"

[dependencies]
json = "github.com/acme/json/v2@2.0.0"

[approved]
json = []
==> src/main.osk <==
fn main() {}
```

#### `E0410`

```oska error=E0410 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
==> src/Text_Tools.osk <==
fn shout() {}
```

```oska fixed=E0410 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
==> src/text_tools.osk <==
fn shout() {}
```

#### `E0412`

```oska error=E0412 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
==> src/tools.osk <==
fn main() {}
```

```oska fixed=E0412 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
==> src/tools.osk <==
fn run() {}
```

#### `E0413`

```oska error=E0413 package
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0413 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
```

#### `E0414`

```oska error=E0414 package run
==> oska.toml <==
[package]
name = "greetings"
version = "0.1.0"
==> src/greeting.osk <==
fn greet() {}
```

```oska fixed=E0414 package run
==> oska.toml <==
[package]
name = "greetings"
version = "0.1.0"
==> src/main.osk <==
fn main() {}
==> src/greeting.osk <==
fn greet() {}
```

#### `E0415`

```oska error=E0415 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"

[dependencies]
json = "github.com/acme/json@1.2.0"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0415 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"

[dependencies]
json = "github.com/acme/json@1.2.0"

[approved]
json = []
==> src/main.osk <==
fn main() {}
```

#### `E0439`

```oska error=E0439 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
edition = "2999"
==> src/main.osk <==
fn main() {}
```

```oska fixed=E0439 package
==> oska.toml <==
[package]
name = "demo"
version = "0.1.0"
edition = "2026"
==> src/main.osk <==
fn main() {}
```

#### `E0443`

```oska error=E0443
fn main(io: Stdout) {
    let key: Array<U8, String> = [1, 2, 3]
    let n = key.len()
    let _ = io.println("{n}")
}
```

```oska fixed=E0443
fn main(io: Stdout) {
    let key: Array<U8, 3> = [1, 2, 3]
    let n = key.len()
    let _ = io.println("{n}")
}
```

#### `E0446`

```oska error=E0446
fn first<const N: Int>(a: Array<U8, N - 1>) -> U8 {
    a.at(0)
}

fn main(io: Stdout) {
    let _ = io
}
```

```oska fixed=E0446
fn first<const N: Int>(a: Array<U8, N + 1>) -> U8 {
    a.at(0)
}

fn main(io: Stdout) {
    let _ = io
}
```

#### `E0448`

```oska error=E0448
affine struct Token { id: Int }

fn take(t: Token) -> Int {
    t.id
}

fn main(io: Stdout) {
    let a = Token(id: 1)
    let n = take(a) + a.id
    let _ = io
}
```

```oska fixed=E0448
affine struct Token { id: Int }

fn take(t: Token) -> Int {
    t.id
}

fn main(io: Stdout) {
    let a = Token(id: 1)
    let n = take(a)
    let _ = io
}
```

#### `E0449`

```oska error=E0449
affine struct Token { id: Int }

fn main(io: Stdout) {
    let a = Token(id: 1)
    let f = || a.id
    let _ = f()
    let _ = io
}
```

```oska fixed=E0449
affine struct Token { id: Int }

fn main(io: Stdout) {
    let a = Token(id: 1)
    let f = |t: Token| t.id
    let _ = f(a)
    let _ = io
}
```

#### `E0453`

```oska error=E0453
affine struct Token { id: Int }

fn take(t: Token) -> Int {
    t.id
}

fn look(ref t: Token) -> Int {
    take(t)
}

fn main(io: Stdout) {
    let _ = io
}
```

```oska fixed=E0453
affine struct Token { id: Int }

fn look(ref t: Token) -> Int {
    t.id
}

fn main(io: Stdout) {
    let _ = io
}
```

#### `E0447`

```oska error=E0447
affine struct Token { id: Int }

fn main(io: Stdout) {
    let a = Token(id: 1)
    let items = [a]
    let _ = io
}
```

```oska fixed=E0447
affine struct Token { id: Int }

fn main(io: Stdout) {
    let a = Token(id: 1)
    let _ = a
    let _ = io
}
```

#### `E0451`

```oska error=E0451
linear struct Ticket { id: Int }

impl Ticket {
    pub fn redeem(own self) -> Int {
        self.id
    }
}

fn main(io: Stdout) {
    let t = Ticket(id: 1)
    let _ = io
}
```

```oska fixed=E0451
linear struct Ticket { id: Int }

impl Ticket {
    pub fn redeem(own self) -> Int {
        self.id
    }
}

fn main(io: Stdout) {
    let t = Ticket(id: 1)
    let _ = t.redeem()
    let _ = io
}
```

#### `E0452`

```oska error=E0452
linear struct Ticket { id: Int }

impl Ticket {
    pub fn redeem(own self) -> Int {
        self.id
    }
}

affine struct Wallet { ticket: Ticket }

fn main(io: Stdout) {
    let _ = io
}
```

```oska fixed=E0452
linear struct Ticket { id: Int }

impl Ticket {
    pub fn redeem(own self) -> Int {
        self.id
    }
}

linear struct Wallet { ticket: Ticket }

fn main(io: Stdout) {
    let _ = io
}
```

#### `E0450`

```oska error=E0450
affine struct Token { id: Int }

fn take(t: Token) -> Int {
    t.id
}

fn main(io: Stdout) {
    let a = Token(id: 1)
    for i in 0..3 {
        let _ = take(a)
    }
    let _ = io
}
```

```oska fixed=E0450
affine struct Token { id: Int }

fn take(t: Token) -> Int {
    t.id
}

fn main(io: Stdout) {
    let a = Token(id: 1)
    let _ = take(a)
    let _ = io
}
```

#### `E0454`

```oska error=E0454
affine struct Token { id: Int }

fn both(ref a: Token, b: Token) -> Int {
    a.id + b.id
}

fn main(io: Stdout) {
    let t = Token(id: 1)
    let _ = both(t, t)
    let _ = io
}
```

```oska fixed=E0454
affine struct Token { id: Int }

fn both(ref a: Token, ref b: Token) -> Int {
    a.id + b.id
}

fn main(io: Stdout) {
    let t = Token(id: 1)
    let _ = both(t, t)
    let _ = io
}
```

#### `E0455`

```oska error=E0455
trait Kem {
    const EK: Int
}

fn zeros<A>(a: A) -> Array<U8, A.EK> {
    todo()
}
```

```oska fixed=E0455
trait Kem {
    const EK: Int
}

fn zeros<A: Kem>(a: A) -> Array<U8, A.EK> {
    todo()
}
```

#### `E0456`

```oska error=E0456
trait Kem {
    const EK: Int
}

struct One { x: Int }

impl Kem for One {
}
```

```oska fixed=E0456
trait Kem {
    const EK: Int
}

struct One { x: Int }

impl Kem for One {
    const EK = 1184
}
```

#### `E0457`

```oska error=E0457
trait Kem {
    const EK: Int
}

struct One { x: Int }

impl Kem for One {
    const EK = 1200 - 16
}
```

```oska fixed=E0457
trait Kem {
    const EK: Int
}

struct One { x: Int }

impl Kem for One {
    const EK = 1184
}
```

#### `E0458`

```oska error=E0458 today=2026-12-28
use std.mlkem

fn main(io: Stdout) -> Result<(), IoError> {
    let d: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    let z: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    match d {
        Ok(dd) => match z {
            Ok(zz) => match mlkem.keygen_512(dd, zz) {
                Ok(_) => io.println("ok")
                Err(_) => io.println("err")
            }
            Err(_) => io.println("z")
        }
        Err(_) => io.println("d")
    }
}
```

```oska fixed=E0458 today=2026-12-28
use std.mlkem

fn main(io: Stdout) -> Result<(), IoError> {
    let d: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    let z: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    match d {
        Ok(dd) => match z {
            Ok(zz) => match mlkem.keygen_768(dd, zz) {
                Ok(_) => io.println("ok")
                Err(_) => io.println("err")
            }
            Err(_) => io.println("z")
        }
        Err(_) => io.println("d")
    }
}
```

#### `E0459`

```oska error=E0459 today=2036-01-01
use std.ed25519

fn main(io: Stdout) -> Result<(), IoError> {
    match ed25519.PublicKey.from_bytes(Bytes.zeroed(32)) {
        Some(k) => io.println(if ed25519.verify(k, Bytes.new(), Bytes.zeroed(64)) { "y" } else { "n" })
        None => io.println("none")
    }
}
```

```oska fixed=E0459 today=2036-01-01
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("no signature to check")
}
```

#### `E0460`

```oska error=E0460 fips
use std.x25519

fn main(io: Stdout, env: Env) -> Result<(), IoError> {
    let secret = env.secret("KEY").to_bytes()
    match x25519.public_key(secret) {
        Some(_) => io.println("ok")
        None => io.println("no")
    }
}
```

```oska fixed=E0460 fips
use std.hybrid

fn main(io: Stdout, env: Env) -> Result<(), IoError> {
    let random = env.secret("KEY").to_bytes()
    match hybrid.client_keygen(random) {
        Ok(_) => io.println("ok")
        Err(_) => io.println("no")
    }
}
```
