# Oska design notes

This is a working draft. Decisions that are hard to reverse are recorded in [`adr/`](adr/), and terms are defined in [`GLOSSARY.md`](../GLOSSARY.md). The background research is in [`research/2026-11-ai-first-secure-language.md`](research/2026-11-ai-first-secure-language.md).

## Principles

1. **Secure by default, unsafe only on explicit request.** The safe path is the shortest path. Anything dangerous has to be opted into, is named, and can be found with grep.
2. **No ambient authority.** I/O, network, filesystem, environment, clock, randomness, scheduling, and process spawning are *capabilities*: values passed as arguments. A function without a capability-bearing parameter cannot perform that effect.
3. **Legible to humans and models.** A function signature tells you everything the function can do. There is one obvious way to write things, and no syntax depends on context. Everything that runs is visible on the page: there are no user macros ([ADR 0003](adr/0003-no-user-defined-macros.md)), no glob imports, and no code that runs when a module loads.
4. **Machine-first tooling.** Every diagnostic has a stable code and a precise span. Where possible it also carries a fix that tools can apply automatically. Diagnostics are emitted as JSON with `--format=json`.

## Safety baseline

- **Memory safety** comes from value semantics and reference counting. There are no raw pointers, lifetimes, or shared mutable references ([ADR 0001](adr/0001-value-semantics-with-reference-counting.md)).
- **No null:** absent values are `Option<T>`.
- **Errors as values:** functions return `Result<T, E>`. Panics are not catchable.
- **Checked integers:** `Int` is a 64-bit signed integer, and overflow panics. Sized types (`I32`, `U8`, …) convert only explicitly (`to_u8()` checked, `wrapping_to_u8()` keeping the low bits, between `Int`, `U8`, `U16`, `U32` and `U64`), and wrapping arithmetic is an explicit operation (`wrapping_add`, `wrapping_sub` and `wrapping_mul` on `U8`, `U32` and `U64`). Saturating arithmetic, and `BigInt` for arbitrary-precision numbers, are Not built yet. The unsigned types `U8`, `U32` and `U64` have the bitwise operators `^ & | ~ << >>` and the rotations `rotl` and `rotr`; a shift or rotation by the type's width or more, or a rotation by a negative amount, panics (`P0008`). `Int` has none ([ADR 0012](adr/0012-tls-git-and-crypto-are-written-in-oska.md)).
- **No implicit conversions,** with one exception: `?` converts an error type through an explicitly written `impl From<E1> for E2`.
- **Immutable by default:** bindings are immutable (`let`) unless declared `var`.
- **No global mutable state.** At module level you can only declare constants, functions, and types.
- **Untrusted data:** text and bytes from outside the program arrive as **untrusted values** (`Untrusted<String>`, `Untrusted<Bytes>`). See [Untrusted data and sinks](#untrusted-data-and-sinks).

## Types and modules

- **Types:** structs, sum types (enums with data) with exhaustive `match`, generics, and traits (explicitly implemented interfaces).
- **Traits in v0:**
  - Traits can provide default method implementations.
  - There are no associated types.
  - There are no trait objects (`dyn`): all dispatch is static, through generics. A collection that holds different types uses an enum.
  - **Orphan rule:** `impl Trait for Type` is allowed only in the package that defines `Trait` or the package that defines `Type`.
- **Mutation:** a mutating method declares `var self` and can only be called on a `var` binding. No other parameter can be mutated, so everything else flows out through return values.
- **Not included:** inheritance, overloading, higher-kinded types, and user-defined macros.
- **Built-in derivations:** the compiler can generate implementations for a fixed set of traits. A hash is derived. Derived equality and serialization are Not built yet.
- **Modules:** one file is one module. Items are private unless marked `pub(pkg)` (visible across the package) or `pub` (the package's API). Imports are explicit `use` paths, and glob imports are not allowed. The first segment says where a name comes from: `pkg` is this package, `std` the standard library, and any other name a dependency's alias ([ADR 0010](adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md)).

## Syntax

The syntax is close to Rust's, and departs from it only where Rust's rules depend on context (principle 3). The AST export is described in [`ast.md`](ast.md).

```oska
use std.sql.{Db}

enum Shape {
    Circle { radius: Int },
    Square { side: Int },
}

pub struct Account { pub id: Int, balance: Int }

impl Account {
    pub fn deposit(var self, amount: Int)
        requires amount > 0
    {
        self.balance = self.balance + amount
    }
}

fn describe(s: Shape) -> String {
    match s {
        Shape.Circle(radius: r) if r > 100 => "big circle"
        Shape.Circle(radius: _) => "circle"
        Shape.Square(side: n) => "square"
    }
}

test "deposit adds to the balance" {
    var a = Account(id: 1, balance: 0)
    a.deposit(amount: 5)
    t.assert_eq(a.balance, 5)
}
```

### Statements

- A newline ends a statement when the line's last token is an identifier, a literal, `self`, `return`, `break`, `continue`, `)`, `]`, `}`, or `?`. This is Go's rule.
- Newlines inside `(...)` and `[...]` never end a statement. Newlines inside `{...}` follow the rule above again, even when the braces are nested inside parentheses, such as a closure body passed as an argument.
- A newline does not end a statement if the next line starts with `requires`, `ensures`, `else`, or `{`. This lets a function header span several lines with contract clauses, and lets `else` start a new line.
- A bare `{ ... }` block cannot be a statement on its own. As a consequence, `let x = { ... }` and blocks after `if`, `for`, and the like are unaffected.
- If an expression continues onto the next line, the current line must end with an operator or `.`.
- There is no `;`.
- Trailing commas are allowed. The formatter decides where they go.
- Blocks are expressions: a block evaluates to its last expression. `return` exits early.
- `let` and `var` always need an initializer (`let x: List<Int> = List.new()`). A declaration without one is a parse error.
- Fields in `struct` and `enum` declarations are separated by commas, even when each field is on its own line.

  Both rules are needed because a line ending in a generic type's closing `>` does not end a statement: `>` is treated as an operator, which continues onto the next line.
- A body-less signature (a trait method, or a prelude function) whose return type ends in `>` still ends at the line break when the next line starts with `fn`, `pub`, `#`, or `}`.

### Names, types, and calls

- **Paths:** `.` is the only path separator. It is used for modules, types, enum variants, fields, and methods (`use std.sql`, `Shape.Circle`, `dir.read_to_string`). Name resolution, not the parser, decides what each segment refers to.
- **Type arguments:** `<T>` appears only in type positions (`List<Int>`, `fn first<T>(xs: List<T>)`). There is no turbofish. Write a type annotation instead, as in `let xs: List<Int> = List.new()`.
- **Bounds:** generic bounds are written inline (`<T: Eq + Hash>`). There are no `where` clauses.
- **Construction** uses call syntax ([ADR 0004](adr/0004-call-style-constructors.md)):
  - Fields declared by name must all be named, in declaration order: `Point(x: 1, y: 2)`.
  - Fields declared by position are passed by position: `Some(x)`, `Meters(3)`.
- **Visibility:** items and fields are private unless marked `pub`. `pub` is not allowed in some places:
  - **`pub use`:** re-exports are not defined in v0, so an import is visible only in its own module.
  - **`pub test`:** tests are run by the test runner and never referenced by name.
  - **`pub impl`:** mark each method `pub` instead.
  - **A trait method:** it takes its visibility from the trait.
- **Argument labels:** any call can label its arguments, as in `copy(src: a, dst: b)`. Labels are optional, and the compiler checks them against the parameter names.
- **Methods** are defined in `impl Type` and `impl Trait for Type` blocks, with `self` as an explicit first parameter. Associated functions are called through the type: `List.new()`.
- **Imports:** `use a.b` or `use a.b.{X, y}`. There is no renaming and there are no glob imports.

### Control flow and patterns

- **Conditionals and matching:** `if cond { } else { }`, and `match x { pattern => expr }` with one arm per line and no commas.
- **Loops:** `for x in xs { }`, `while cond { }`, `break`, and `continue`. There is no `loop` keyword; write `while true` instead.
- **Ranges:** `a..b` is the only range syntax, and it excludes `b`.
- **No `as` casts.** Conversions are explicit calls, such as `x.to_u8()`.
- **Patterns:** `_`, literals, bindings, constructor patterns, and `if` guards. There are no or-patterns, range patterns, or `@` bindings in v0. A string pattern must be a plain literal, with no `{...}` interpolation.
- **Constants:** module-level constants are declared with `const NAME: T = expr`. A constant is in scope in every function, method, test and later constant of its module, with its declared type; a body can name it like a local, and a local of the same name shadows it.

### Closures, contracts, and other forms

- **Closures:** `|x| expr` or `|x| { ... }`. A closure literal has no `cap` marker. Whether it is capability-bearing is inferred from what it captures, then checked against the parameter type it is passed to (`fn` or `cap fn`).
- **Contracts:** contract clauses go between the return type and the body, one clause per line. `ensures |r| ...` binds the return value. `implies` binds more loosely than `||` and is right-associative.
- **Attributes:** written `#[name]` or `#[name(args)]`, and allowed only on items. Attribute names come from a fixed set, currently only `#[integration]`, which is allowed only on `test` items. Unknown names are errors.
- **String interpolation:** `{...}` inside a string may hold only a name or a field path, as in `{n}` or `{user.name}`; inside a method the path may start with `self`, as in `{self.balance}`, and is checked like any other path (an untrusted field keeps the string untrusted, and a secret cannot be interpolated). Compute anything else with `let` first.
- **Sink literals:** `sql"..."` and similar. They cannot contain `{}`.

## Type checking

The checker is `oskac check`, built as its own crate, `oska-check`, on top of the parser. Its diagnostic codes are `E02xx`. Its report format and codes are described in [`checker.md`](checker.md).

### Scope and reporting

- A check covers a **package** (a directory with an `oska.toml` and modules under `src/`, or a single file) plus the **prelude**.
  - `use` resolves `std.*` paths and, in a package, `pkg.*` paths to the package's own modules. An alias from `[dependencies]` in `oska.toml` is the first segment of a path to a module of a dependency, read from the package cache.
  - The modules are checked as one program, in a deterministic order. Every report entry names its file, and a function is named with its module path. A fix may edit another module's file.
  - Packages are designed in [ADR 0010](adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md); the first milestone below shipped the modules, and the offline dependencies milestone shipped dependencies, the lockfile and approval. Fetching from git is a later spec. See the [packages guide](guide/packages.md).
- The checker reports every independent error.
  - Checking continues past an error in one function and moves on to the others.
  - An expression that fails to check gets an error type. The error type suppresses follow-on errors that would only repeat the first one.
- `oskac check --format=json` emits `{"diagnostics": [...], "functions": [...]}`. For each function it reports:
  - `authority`: the built-in capabilities the function can reach. `cap` structs and type arguments are expanded, and each capability keeps its written name, such as `FsRead` or the directory capability `DirRead` that `restrict_to` gives.
  - `via`: the capabilities each parameter supplies.
  - `pure`: whether the function is pure.

  The report is produced even when there are no errors. The human-readable output shows the same information.
- `dbg(...)` is an error when checking with `--release`.

### Inference

- Inference is local and bidirectional. Function signatures are always written out in full; nothing is inferred across function boundaries.
- `let` bindings are inferred from their initializer, and closure parameters from the type the closure is expected to have.
- Generic type arguments are inferred within a single function body.
- An integer literal takes the integer type it is expected to have (`let x: U8 = 200`), and `Int` when there is none. A literal that is out of range for its type is a compile error.
- A generic function is checked once against its bounds, not again for each call. `fn f<T: Eq>(a: T, b: T)` can use `==` but not `+`.

### Method calls

- Methods are looked up on the type's own `impl` first, then in traits implemented for the type. In a single file, every trait is visible.
- If two traits provide a method with the same name, the call is an error. The fix is to call it qualified: `Display.to_string(x)`.

### The prelude

- The prelude is written as Oska declarations and embedded in the compiler. Its function signatures have no bodies, because the runtime implements them. Only prelude functions may omit a body.
- **Built-in capabilities** are opaque structs marked `#[capability]`, an attribute only the prelude can use. Their fields are private, so code outside the prelude cannot construct one: privacy alone stops capabilities from being forged.
- **Automatically imported:** primitive types, `String`, `Bool`, `Option`, `Result`, `List`, `Path`, the built-in capabilities, `Args`, and the core traits (`Eq`, `Hash`, `Display`, `From`).
- **Imported explicitly:** sink and library modules such as `std.sql`, `std.html`, and `std.json` need `use`.
- The prelude grows only as the examples, the design-notes samples, and the tests need it.

### Capability rules

- A type that names a capability in its own fields must be declared `cap`. If it is not, the error comes with a fix that inserts `cap`.
- A generic container is capability-bearing when it is instantiated with a capability, so `List<Stdout>` and `Box<Stdout>` need no `cap` ([ADR 0002](adr/0002-capabilities-are-the-effect-system.md)).
- A method's receiver counts towards its authority. A method on a `cap struct` is therefore never pure.
- **`main` must be a valid root of authority:**
  - Its parameters must be built-in capabilities or program inputs (`Args`).
  - It must return `()` or `Result<(), E>` where `E: Display`.
- A closure that captures a capability-bearing value has type `cap fn`. Passing it where a plain `fn` is expected is an error.

### Patterns and values

- **Capitalization is enforced** ([ADR 0005](adr/0005-capitalization-is-enforced.md)):
  - Types, variants, and traits start with an uppercase letter.
  - Variables, functions, fields, and parameters start with a lowercase letter.
  - A bare uppercase name in a pattern is always a fieldless variant.
- **`match` must be exhaustive:**
  - The check covers nested constructor patterns. Guards never count towards it.
  - Matching on `Int` or `String` needs a `_` or binding arm.
  - The error lists the missing patterns, and its fix adds arms for them.
  - Any arm after a binding or `_` arm is unreachable, which is an error.
- **Ignoring a `Result` is an error.** To discard one on purpose, write `let _ = f()`.
- **`?` works on `Result` and on `Option`,** inside a function that returns the same kind. To cross from one to the other, convert explicitly, for example with `.ok_or(err)?`.
- **Shadowing is allowed.** For example, `let email = Email.parse(email)?` replaces the raw value with the validated one.
- **`+` is defined only for numbers.** Build strings with interpolation.
- **Recursive types need no indirection** (`struct Node { next: Option<Node> }`). A type with no base case, such as `struct Loop { me: Loop }`, is an error.

## Capabilities

```oska
fn read_config(dir: DirRead, path: Path) -> Result<Config, ConfigError> {
    let text = dir.read_to_string(path)?  // Untrusted<String>
    Config.parse(text)                     // validation: Untrusted<String> -> Config
}
```

Capabilities are the effect system. Oska has no separate effect annotations ([ADR 0002](adr/0002-capabilities-are-the-effect-system.md)).

### Root of authority

```oska
fn main(fs: Fs, net: Net, args: Args) -> Result<(), AppError> {
    let config_fs = fs.restrict_to("/etc/myapp").read_only()
    let config = read_config(config_fs, Path.new("config.toml"))?
    serve(net.connect_only(), config)
}
```

- `main` is the only **root of authority**. The runtime grants exactly the capabilities its signature declares, and grants them to nothing else. You can read a whole program's authority from that one signature.
- `main` can also receive **program inputs** such as `Args`. These are plain data and grant no authority.

**Built-in capabilities:**

| Capability | Grants |
| --- | --- |
| `Stdin`, `Stdout`, `Stderr` | Standard streams |
| `Fs` | Filesystem, only to attenuate: it reads and writes nothing itself. Attenuates to `FsRead`, `FsWrite`, a directory capability (`Dir`, `DirRead`, `DirWrite`), or a file capability (`FileRead`, `FileWrite`). |
| `Net` | Network, only to attenuate: it connects to nothing itself. Attenuates to `NetConnect`, `NetListen`, or a host capability (`HostConnect`, one host and port) with `restrict_to(host, port)`; `NetListen` attenuates to a loopback listener (`LoopbackListen`) with `restrict_to_loopback(port)` ([ADR 0025](adr/0025-network-access-goes-through-host-narrowed-capabilities.md)). |
| `Env` | Environment variables. These can hold secrets. |
| `Budget` | Spending model tokens and calls, counted by the runtime. Attenuates to a smaller `Budget` with `limit(tokens, calls)`. |
| `Clock`, `Random` | Nondeterministic inputs |
| `Sched` | Parallel tasks that hold capabilities (`scope(sched)`); channels and `select` (both Not built yet) |
| `Spawn` | Starting OS processes |

### Rules

- Capabilities cannot be forged. You can only get one by **attenuation** from a capability you already hold, or by being passed one.
- Attenuation never widens authority. There is no way to get a broader capability back from a narrower one.
- If code has no value of the right capability type, it cannot perform the effect, and the compiler rejects it.

### Capability-bearing types

- Any type that contains a capability must be declared with `cap`, for example `cap struct Logger { out: Stdout }`.
- Omitting `cap` is a compile error that comes with an automatic fix.
- A function type `fn(T) -> U` accepts only pure closures. Accepting a closure that captures a capability requires `cap fn(T) -> U`.
- A plain `fn` may flow into a `cap fn` slot, but never the reverse. Where values meet (list elements, `if` and `match` branches, and the arguments of a generic for one type parameter), a plain `fn` and a `cap fn` join to `cap fn`, so `[pure_fn, capturing_closure]` is a `List<cap fn() -> Int>` without an annotation. The checker solves this like trust, with the same one-way mechanism. An explicit `fn` annotation still rejects the capturing closure, and the join never turns a `cap fn` into a plain `fn`: whatever calls the joined closures must declare `cap fn`.
- A **pure function** has no capability-bearing parameters. It cannot perform effects, and it is deterministic.

There are two deliberate exceptions to the rules above:

- `dbg(expr)` writes to stderr in debug and test builds. In release builds it is a compile error.
- Panics stop the current task but are not effects on the outside world.

### Package authority

- A dependency can only use the capabilities you pass it.
- The lockfile `oska.lock` records each package's **authority**: the union of the capability-bearing types in its `pub` API.
- The `[approved]` table of `oska.toml` lists the authority of each direct dependency, and covers the whole subgraph below it ([ADR 0041](adr/0041-a-dependency-approval-covers-its-subgraph-and-packages-come-from-a-cache.md)).
- If an upgrade widens the authority of any package below a dependency, the build fails (`E0430`) until someone approves the change in `oska.toml`.
- The manifest keys, the lockfile format and the package cache are in [ADR 0042](adr/0042-the-manifest-names-dependencies-by-alias-and-the-lockfile-hashes-a-canonical-listing.md) and the [packages guide](guide/packages.md#dependencies).

### Network, TLS and HTTP

- **Host capabilities.** `Net` and `NetConnect` grant no connection. `restrict_to(host, port)` gives a `HostConnect`, which alone can `connect()`, and `connect()` takes no destination. The host is a structural position, so untrusted text there is `E0300`; a program that must reach a host chosen at run time validates it and writes `.assume_trusted()`, which `oskac audit` lists. This is ADR 0008's rule for files, applied to hosts ([ADR 0025](adr/0025-network-access-goes-through-host-narrowed-capabilities.md)). Package authority orders `Net` > `NetConnect` > `HostConnect` and `Net` > `NetListen` > `LoopbackListen`. Listening is loopback-only until a server design exists.
- **Resolution** is meant to be part of `connect()`: one stub resolver written in Oska, `std.dns`, the same on all five platforms, which parses every answer as untrusted input. `std.dns` is a module a program can call, and `connect()` resolves names with it on both backends ([ADR 0026](adr/0026-name-resolution-is-an-oska-stub-resolver-and-windows-asks-iphlpapi-for-its-servers.md)).
- **Everything read is untrusted.** `Connection.receive` gives `Untrusted<String>`, `receive_bytes` gives `Untrusted<Bytes>`, and failures are worded from Oska's message table, never the operating system's.
- **TLS and HTTP are libraries written in Oska** ([ADR 0012](adr/0012-tls-git-and-crypto-are-written-in-oska.md)). `std.tls` is a TLS 1.3 client whose core is a pure engine (bytes, randomness and time in; bytes and events out). `tls.connect` takes a `HostConnect` and uses `host.name()` for both the server name and the certificate check, so one capability fixes what is connected to and what is verified. `std.x509` holds the pinned Mozilla roots. `std.http.get` sends an HTTP/1.1 GET over it, follows no redirect and returns an `Untrusted<Bytes>` body. See the guides for [networking](guide/networking.md), [TLS](guide/tls.md) and [HTTP](guide/http.md).

## Arrays and length parameters

Decided in [ADR 0071](adr/0071-an-array-is-written-array-t-n-and-its-length-is-a-sum-or-product-of-constants-and-length-parameters.md); built by spec #1255.

- **Type:** `Array<T, N>` is an array of exactly `N` items. The length is part of the type, so `Array<U8, 32>` and `Array<U8, 64>` differ, and mixing them is a compile error that names both lengths.
- **Length parameter:** a generic declares one as `const N: Int` in its angle brackets, as in `fn first_half<const N: Int>(a: Array<U8, N>)`. It has no bound. A generic is checked once against its parameters and each call solves the length from its arguments.
- **Length rule:** a length is an integer literal, a length parameter, or `+` and `*` of those. Nothing else is a length, and a module `const` is not one yet (`Array<U8, K>` with `const K: Int` is `E0443`). The checker normalizes a length to a sum of products before it compares two, so `2 * K + 2 * K` equals `4 * K`.
- **Values:** an array is a value (copy on write) and its items keep their trust flag. A constant index out of range is a compile error; a run-time one stops with `P0002`. Building one from a `List` or `Bytes` checks the length and returns a `Result`. Every array lives on the heap on every backend (native code keeps the `List` layout; there is no packed or stack layout yet), so a 57 KB matrix of polynomials never meets a stack. The threshold and the benchmark (`scripts/bench-native.sh`, workload `array`) are recorded in ADR 0071.
- **Limits:** an array is charged under `--max-memory` as a `List` is: its room when it is made, a copy when a write meets an array that another value shares, and nothing for a write to an array held alone. Under `--max-steps` a step is a call or a loop back-edge, as for any code ([ADR 0021](adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)): making an array (a literal or `Array.from_list`), `len`, `get`, `at` and `set` are not steps, and a call of a function generic over a length is one. Every backend counts alike, whatever the array's layout.
- **Not in Oska Core:** programs with arrays are outside the core IR export, as generic programs are, so the Lean model does not change. The export finds an array by the identifier token `Array` in the source (the lexer's tokens, not the raw text), so the word inside a string or a comment never refuses a program; no user item can be named `Array` (`E0202`, `E0214`), so a real `Array` token is an array.

## Untrusted data and sinks

Trust is a flag that the checker tracks on text types ([ADR 0006](adr/0006-trust-is-a-flag-on-text.md)). `Untrusted<String>` is how a signature spells "this text may be untrusted". It is not a wrapper type.

- **Sources.** Text read through a capability (files, network, stdin, and the environment through `Env.get`) is untrusted. So is text from program inputs (`Args.get`).
- **Flow.**
  - Trusted text may flow into any slot that accepts untrusted text. Untrusted text may never flow into a trusted slot.
  - The checker enforces this one-way rule with the same mechanism that stops a `cap fn` from flowing into a `fn`.
- **Propagation.**
  - Prelude text operations follow their inputs. If any text input is untrusted, every text type in the result is untrusted. For example, `.lines()` returns `List<Untrusted<String>>`.
  - Interpolating an untrusted value makes the whole string untrusted. Every interpolation hole must be `Display`.
  - A value that **holds untrusted text**, such as an `IoError` or a struct with an `IoError` field, turns into untrusted text. Its `to_string()` by any route (`e.to_string()`, `IoError.to_string(e)`, `Display.to_string(e)`) and its interpolation `"{e}"` are untrusted, so text from outside the program cannot become trusted without an audit site.
  - Inside a generic body, text that comes from a type parameter is untrusted, because the parameter may stand for untrusted text. That covers interpolating a `T` and the text result of a call on a `T` receiver or with a `T` argument, so `fn f<T: Display>(x: T) -> String { x.to_string() }` is an error.
  - A generic function or trait method follows the trust of its type arguments. If what any generic, or `Self` in a qualified trait call, is instantiated with holds untrusted text, every text type in the result is untrusted. So `fn show<T: Display>(x: T) -> String` returns untrusted text for an untrusted `x`, whether its body uses `x.to_string()` or `"{x}"`.
  - Results that are not text are trusted. For example, `.count()` returns a trusted `Int`.
- **User code.**
  - In user code, a `String` parameter, field, or return type means **trusted**.
  - Code that accepts raw input declares `Untrusted<String>`.
  - User functions are explicit about trust. They cannot be generic over it.
  - An impl method may return trusted text where its trait declares `Untrusted<String>`, because trusted text may flow into untrusted.
  - The `message` of `IoError`, `SqlError`, and `ProcError` is `Untrusted<String>`, because it can carry text from outside the program. Their `to_string()` is untrusted text for the same reason.
- **Validation.**
  - Checks that produce non-text results need nothing special. That includes `len`, `contains`, `starts_with`, `parse_int`, and matching against string literals.
  - A **validator** turns untrusted text into trusted text with `.assume_trusted()`. That call is a **trust assertion**.

```oska
pub fn parse(s: Untrusted<String>) -> Result<Email, ParseError> {
    if !s.contains("@") { return Err(ParseError.Invalid) }
    Ok(Email(raw: s.assume_trusted()))
}
```

- **Sinks.** A **data position** accepts untrusted values. A **structural position** rejects them. A structural position is any parameter declared `String`.

| Sink | Data position (untrusted OK) | Structural position (trusted only) | Not provided |
| --- | --- | --- | --- |
| SQL (`std.sql`) | Parameters: `db.query(sql"SELECT * FROM users WHERE id = ?", [id])` | Query text, which must be an `sql"..."` literal | Concatenation or interpolation |
| Process (`std.proc`) | Arguments: `run("git", ["log", branch])` | The program name | A shell string. Running a shell is a separate, explicitly named capability. |
| HTML (`std.html`) | Text, which is escaped for its context | `TrustedHtml` | Writing untyped strings into markup |
| Paths | `Path.from` (see below) | The root passed to `restrict_to` or `restrict_to_file` on `Fs`, `FsRead`, or `FsWrite` | `..` traversal outside a directory capability |
| Network | Request bodies | The host passed to `restrict_to` on `Net` or `NetConnect` | |
| Output | `Stdout.println` and `Stderr` | | |

- **Sink modules.**
  - The sink modules are part of the prelude, and each needs a `use` (for example, `use std.sql`). A file's imports therefore show which sinks it talks to.
  - A sink literal's tag must name an imported sink, so `sql"..."` requires `use std.sql`. An unknown tag is an error with a "did you mean" fix.
  - Sink literals cannot contain `{}` interpolation.
  - Building a query string by hand is a compile error with a stable diagnostic code. It is not a lint.
- **Paths.**
  - `Path.from` accepts untrusted text, because the protection for paths comes from **attenuation**, not from trust tracking.
  - Every read and write goes through a directory or file capability, because `Fs`, `FsRead`, and `FsWrite` only attenuate ([ADR 0008](adr/0008-file-access-goes-through-confined-capabilities.md)). A path a user chose is therefore always resolved beneath a root the code named, and the runtime rejects any path that escapes it.
  - The first root, cut from `Fs`, `FsRead`, or `FsWrite`, is trusted text. Narrowing an existing directory capability takes a `Path`, which may come from untrusted text, because the result stays beneath the same root.
  - Reading anywhere takes `restrict_to("/")`, which is visible in the code and in the authority report.
- **Secrets.**
  - `env.secret("API_KEY")` returns `Secret<String>`. In contrast, `env.get` returns `Untrusted<String>`.
  - A `Secret` has no `Display`; `dbg` prints it as `<redacted>`.
  - A `Secret` cannot be interpolated, nor can any value that holds one, such as a `List<Secret<String>>` or a struct with a `Secret` field.
  - A `Secret` cannot be compared with `==`, because that would leak timing information. Use `a.constant_time_eq(text)` instead, or `a.constant_time_eq_secret(b)` to compare two secrets without exposing either. A fix rewrites `==` to the right one.
  - The only way to read a secret's value is `.expose()`. It keeps the trust of what the secret holds: `env.secret` gives trusted text, and exposing a `Secret<Bytes>` made from untrusted bytes gives untrusted bytes.
  - Secret integers (`Secret<U8>`, `Secret<U32>`, `Secret<U64>`), `Secret<Bool>` and `Secret<Bytes>` are made with `Secret.new(value)`, which is not an audit site. Code computes on them with wrapping `+ - *`, the bitwise operators, rotations, `ct_eq` and `ct_select`, and the checker refuses a secret that would decide a branch (`E0353`), a memory address (`E0354`), a variable-time instruction or a panic (`E0355`), or an ordering (`E0356`).
- **Audit.**
  - Every trust assertion (`.assume_trusted()`) and every secret exposure (`.expose()`) is an **audit site**.
  - `oskac check --format=json` lists all audit sites, with their spans, in an `"audit"` array. The human-readable report lists them too.
- **Scope.**
  - Trust is tracked on text and on `Bytes`, and on nothing else: `Untrusted<...>` of any other type is `E0320`. Bytes from a capability (`read_bytes`, `receive_bytes`) are `Untrusted<Bytes>`, every `Bytes` operation follows trust as text operations do, and `.assume_trusted()` on bytes is an audit site.
  - The diagnostic codes are `E03xx`. The range covers trust, sinks, and secrets, and also the `std` modules: imports, qualified names, and sink literal tags.
- **Runtime implementations.** The sink modules start as signature-only prelude declarations. Their runtime implementations arrive with the interpreter.

## Concurrency

- Lightweight tasks run inside `scope |s| { ... }` blocks.
  - `s.spawn(|| work())` starts a task and returns a handle, and `h.join()` returns the task's result.
  - A scope does not exit until all of its tasks have finished.
  - The scope handle cannot escape the block.
  - Nothing can spawn a task outside a scope.
- There is no `async`/`await`, so functions do not come in async and non-async versions.
- Tasks can share immutable values freely, and they receive capabilities as arguments like any function.
- **Deterministic parallelism** needs no capability, so pure code can use it. `par_map` and `join` are library functions built on scopes.
- **Which tasks run in parallel** ([ADR 0046](adr/0046-tasks-run-in-parallel-and-a-capability-holding-task-needs-sched.md)). A task whose closure captures no capability, a plain `fn`, may run on a worker thread in any scope, because it can only compute. A task that captures a capability (a `cap fn`) runs in parallel only in a scope that holds `Sched`, written `scope(sched) |s| { ... }`; in any other scope it runs in spawn order, so no program gains nondeterminism it did not name.
- **Channels and `select`** (Not built yet) are nondeterministic, so they will require `Sched`.

## Contracts

```oska
fn withdraw(acct: Account, amount: Int) -> Result<Account, Error>
    requires amount > 0
    ensures |r| r.is_ok() implies r.unwrap().balance >= 0
{
    if amount > acct.balance {
        return Err(Error.InsufficientFunds)
    }
    Ok(Account(id: acct.id, balance: acct.balance - amount))
}
```

- Contracts are machine-checkable specifications. Code an agent writes only has to be *checkable*, not right the first time.
- A contract may only call pure functions. The compiler enforces this for every call, for the trait impls that `==`, `!=` and interpolation dispatch to, and for generic code: a type parameter that a contract uses cannot be instantiated with a capability-bearing type, and a trait whose contract uses `self` cannot be implemented for one. So evaluating a contract never performs an effect, apart from `dbg(...)`, which a release build rejects as it does everywhere. It is also a plain condition: a `?` or `return` directly in a clause is a compile error.
- Contracts are checked at runtime in all builds, `--release` included.
  - `requires` is evaluated on entry, after the arguments and before the body. A false one panics with `P0006`, "precondition violated", at the **call site**: the caller broke the contract.
  - `ensures` is evaluated whenever the function returns, on every path (falling off the end, an early `return`, and `?`), with `r` bound to the value being returned. A false one panics with `P0007`, "postcondition violated", at the **clause**, and the message names the return that broke it: the function broke its promise.
  - Both are ordinary panics (exit code 101, the usual JSON shape). A panic while a clause is evaluated is reported unchanged. A function a clause calls keeps its own contract.
- A trait method's contract is declared on the trait and binds every impl, however the call reaches it: through the trait, a qualified call, or a direct method call. A method of `impl Trait for Type` declares no contract of its own, because the trait is the one place a method's contract lives. `main` declares none either: nothing calls it, so there is no caller to blame. Both are compile errors.
- **Pre-state values (Not built yet, #92).** In the `ensures` of a mutating method, `old(expr)` is the value of `expr` when the function was entered: `ensures self.balance == old(self.balance) - amount`.
  - `expr` must mention `self` and follows the same purity rules as any clause.
  - It is evaluated after `requires` and before the body, and it costs only what it names. `old(self)` keeps a snapshot, which may cost a copy when the body first writes.
  - A panic during capture is reported unchanged, at entry.
  - It is a compile error anywhere else: outside `ensures`, outside a `var self` method, with `r` inside it, or nested in another `old`.
  - A trait contract may use `old`, and it binds every impl.
- `oskac check --format=json` already reports each contract with a status: `runtime-checked`, `proved` or `counterexample` ([ADR 0045](adr/0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md)). Only `runtime-checked` is produced; there is no prover, and no date for one. Whether to build one is decided by an eval gate: the evaluation harness has a contract task class and a baseline run with run-time checking only, and the maintainer sets the pass threshold after seeing that baseline, with no number guessed in advance. A prover, if one is accepted, will not remove a run-time check without an explicit flag.

## Testing

- Tests are top-level items: `test "a descriptive name" { ... }`. They take no parameters. The name is a plain string, with no `{...}` interpolation, and a test is never `pub`.
- Inside a test, the built-in value `t` holds deterministic stand-in capabilities: an in-memory `t.fs`, a fixed `t.clock`, a seeded `t.random`, and a recording `t.stdout`.
- Tests that need real capabilities opt in with `#[integration]`. They run only with `oskac test --integration`.
- `oskac test file.osk` runs every `test` block and reports each one as passed or failed. With `--format=json`, the report is JSON.
- **The stand-ins:**
  - an in-memory `Fs`
  - a `Clock` fixed at the Unix epoch
  - a `Random` with a fixed seed
  - a recording `Stdout`; `t.printed()` returns one entry per `println`

## Runtime

A program runs on one of two backends, which must agree byte for byte:

- **The native backend** (`oska-native`): `oskac build` compiles a checked program to an aarch64 or x86_64 executable for Linux or macOS, or an x86_64 one for Windows, on any host, with no assembler or linker ([ADR 0011](adr/0011-oska-generates-native-code-itself.md)). A Linux executable is static; a macOS one calls the system through `libSystem` and is ad-hoc signed; a Windows one imports only Windows' own libraries, among them `kernel32.dll`, `ntdll.dll`, `bcryptprimitives.dll`, `iphlpapi.dll` and `ws2_32.dll` ([ADR 0020](adr/0020-windows-intrinsics-are-kernel32-and-ntdll-calls.md)). Its runtime is the Oska module `std.rt`, the only place system calls are allowed ([ADR 0013](adr/0013-system-calls-only-in-std-rt.md)). On every supported platform, `oskac run` and `oskac test` compile with it for the host and run the executable.
- **The interpreter** (`oska-run`): `oskac run --interpret` and `oskac test --interpret`, and the reference the differential suite holds the native backend to. A program the native backend cannot compile yet (`E0390`) is an error, not a run here (the parity gate).

The **differential suite** runs every program of the corpus (the interpreter's runtime tests, the examples, the guide's programs, the CLI fixtures and the site generator) on both and fails on any difference in stdout, stderr, exit code, panic or the files left behind. See the [CLI reference](guide/cli-reference.md#platform-support) for which host uses which.

### Pipeline

- `oskac run` type-checks the program first. If the check reports any diagnostic, the program does not run, and the diagnostics are printed the same way `oskac check` prints them.
- The checker produces a **checked program**, and the interpreter executes it ([ADR 0007](adr/0007-interpreter-runs-the-checked-program.md)). The interpreter never re-resolves names or dispatch. The checked program also records the type of every expression and slot and the type arguments of every generic call, which the interpreter ignores and the native backend lays values out and monomorphizes from. The native backend, too, reads only the checked program.

### Native backend benchmark

`scripts/bench-native.sh` is run by the maintainer, on a Raspberry Pi 5 (aarch64 Linux), and for x86_64 Linux, macOS and Windows on demand in CI (`.github/workflows/bench.yml`); it is never a required check. Each workload runs as `oskac run --interpret` and as the executable `oskac build` wrote, after both are checked to print the same. Times are the best CPU time (user plus system) of 5 runs, which other work on the Pi does not stretch as it does the wall clock; the interpreter's includes checking the program, as `oskac run` does.

Recorded on 2026-11-12, `oskac` 0.2.0, before and after the profiling-driven tuning round that followed the milestone's review ("before" is a run of the build without it, in the same session):

| Workload | What it does | Interpreter | Native before | Native after | Speedup after |
| --- | --- | ---: | ---: | ---: | ---: |
| loop | 5M iterations of integer arithmetic | 1008 ms | 21 ms | 22 ms | 46x |
| text | 200k lines built by interpolation | 232 ms | 13 ms | 10 ms | 23x |
| bulk text | `replace` and `trim` over 520 KB, 40 times | 26 ms | 26 ms | 24 ms | 1.1x |
| lists | 1M pushes, a `for` pass, 1M indexed reads | 921 ms | 15 ms | 15 ms | 61x |
| recursion | `fib(30)`, about 2.7M calls | 748 ms | 9 ms | 9 ms | 83x |
| site | the site generator building this site | 2226 ms | 165 ms | 104 ms | 21x |

The loop's 21 or 22 ms is the same code: the script prints whole milliseconds, and the run lands either side of one.

- **Program logic** (integer loops, list operations, calls) is where the native backend earns its keep: 46 to 83 times faster, beyond the 20 times milestone 2 set out to reach.
- **Text building** went from 6 to 17 times faster after the review, then to 23. A pc sampler showed number formatting (a division per digit, twice: once to count, once to write) at 60% of the time and the allocation, copy and free of each number's own text next. Now an `Int` hole is written straight into the interpolated text (digits counted by comparisons, then written four and two at a time from a table of pairs, a multiplication by the reciprocal instead of a division below 2^32), and literals up to 32 bytes are copied inline a word at a time. The last step was the optimizer: it now inlines small functions with branches, loops and calls of their own on the hot path, so the program calls `std.rt` once per hole and once for the allocation instead of three levels deep.
- **The site generator** went from 9 to 15 times faster after the review, then to 21. It splits text into characters and compares them, so one-byte ASCII texts are shared static objects (no allocation, no count), short text equality compares one word, and `String` methods borrow their local arguments (no retain before the call and release after). `for c in text.chars()` walks the text a character at a time with no list (`heading_level` and `indent` look at a line's first few characters only). The biggest single step was the allocator: blocks up to 64 KiB now come from size classes and are reused, where before every text or list over 2 KiB had a mapping of its own, mapped, faulted in and unmapped (about 1,850 times per run, 2,400 page faults, now 500).
- **What is left.** The site's system time (about 10 to 30 ms of the 104, from run to run) is the kernel writing the site's files, the same system calls the interpreter makes. The user time is spread thin: copying text (`llms.txt` and the HTML are built by appending to a growing text, which copies it each time, as the interpreter does), text equality, and calls into `std.rt` too large to inline. More would take a real optimizer (appending in place to a text nothing else holds, keeping values in registers across calls), not more tuning.
- **Bulk text operations** such as `replace` and `trim` over a large text are about as fast as the interpreter's, and are expected to be: the interpreter does them in Rust, so it spends its time where native code does.

#### x86_64 Linux

Recorded on 2026-11-15, `oskac` 0.3.0, by `bench.yml` on GitHub's runners (4 vCPUs each) for the x86_64 backend (#165), with the same run on the arm64 runner beside it, since a runner's times are not comparable with the Pi's ([x86_64 run](https://github.com/aparsons/oska/actions/runs/43660499581/job/132648529138), [arm64 run](https://github.com/aparsons/oska/actions/runs/43660499581/job/132648529319)):

| Workload | x86_64 interpreter | x86_64 native | x86_64 speedup | arm64 interpreter | arm64 native | arm64 speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| loop | 714 ms | 15 ms | 48x | 745 ms | 15 ms | 50x |
| text | 89 ms | 5 ms | 18x | 127 ms | 5 ms | 25x |
| bulk text | 27 ms | 20 ms | 1.4x | 27 ms | 24 ms | 1.1x |
| lists | 476 ms | 12 ms | 40x | 559 ms | 12 ms | 47x |
| recursion | 473 ms | 4 ms | 118x | 498 ms | 6 ms | 83x |
| site | 1647 ms | 94 ms | 18x | 2113 ms | 89 ms | 24x |

The x86_64 runner is an Intel Xeon 6973P-C, the arm64 one a Neoverse N2. The x86_64 backend lands where the aarch64 one does: within a few milliseconds of it natively on every workload, and the speedups differ mostly because the interpreter is faster on the Xeon. Native times this short are whole milliseconds, so recursion's 118x against 83x is 4 ms against 6 ms, not a real gap.

#### macOS

Recorded on 2026-11-19, `oskac` 0.4.0, by `bench.yml` on GitHub's macOS runners for the two macOS backends (#173) ([Apple silicon run](https://github.com/aparsons/oska/actions/runs/44430250794/job/135245488259), [Intel run](https://github.com/aparsons/oska/actions/runs/44430250794/job/135245488815)). The Apple silicon runner is a virtual M1 with 3 cores, the Intel one an i7-8700B with 4:

| Workload | Apple silicon interpreter | Apple silicon native | Apple silicon speedup | Intel interpreter | Intel native | Intel speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| loop | 465 ms | 9 ms | 52x | 1537 ms | 43 ms | 36x |
| text | 153 ms | 8 ms | 19x | 315 ms | 9 ms | 35x |
| bulk text | 19 ms | 15 ms | 1.3x | 30 ms | 44 ms | 0.7x |
| lists | 516 ms | 10 ms | 52x | 1131 ms | 31 ms | 37x |
| recursion | 480 ms | 7 ms | 69x | 1212 ms | 9 ms | 135x |
| site | 3605 ms | 158 ms | 23x | 9260 ms | 373 ms | 25x |

- **Program logic** is native's on macOS as on Linux: 36 to 135 times faster than the interpreter on both Macs.
- **Bulk text on the Intel Mac** is the one workload where native is slower than the interpreter, 44 ms against 30. The interpreter does `replace` and `trim` in Rust, so it is already as fast as the machine allows, and the native runtime's byte loops are slower than Rust's on this older processor. It is the workload already expected to be about 1x.
- **The Intel runner is slow overall.** Its interpreter takes two to three times as long as on the Linux x86_64 runner, so compare the speedups, not the times, between machines. The macOS figures include each call into `libSystem`, where Linux makes the system call directly. The site, which writes many files, still lands at 23x and 25x, beside the Linux runners' 18x to 24x.

#### Windows

Recorded on 2026-11-20, `oskac` 0.5.0 with the Windows backend (#179), by `bench.yml` on GitHub's `windows-latest` runner, an AMD EPYC (family 25, model 1) with 4 vCPUs ([Windows run](https://github.com/aparsons/oska/actions/runs/44687864528/job/136126393427)), with the `ubuntu-latest` run of the same commit beside it, an AMD EPYC 7763 with 4 ([Linux run](https://github.com/aparsons/oska/actions/runs/44687864528/job/136126393305)). Git Bash's `time` does not see a native Windows process's CPU time, so the Windows figures are the best **wall-clock** time of 5 runs, and the Linux ones CPU time as above:

| Workload | Windows interpreter | Windows native | Windows speedup | Linux interpreter | Linux native | Linux speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| loop | 1099 ms | 34 ms | 32x | 956 ms | 11 ms | 87x |
| text | 227 ms | 29 ms | 7.8x | 141 ms | 7 ms | 20x |
| bulk text | 56 ms | 48 ms | 1.2x | 38 ms | 34 ms | 1.1x |
| lists | 812 ms | 32 ms | 25x | 660 ms | 13 ms | 51x |
| recursion | 890 ms | 28 ms | 32x | 649 ms | 6 ms | 108x |
| site | 8026 ms | 345 ms | 23x | 6115 ms | 270 ms | 23x |

- **Every short native run costs about 25 ms on Windows** before the program does anything: creating a process, loading `kernel32.dll` and `ntdll.dll`, and the wall clock counting it all. Wall time also counts the interpreter's start, but that is small beside its run. So the speedups for the short workloads (loop, text, lists, recursion) are lower than on Linux, and say more about process start than about the code.
- **The site, the one long workload, is where the backends compare:** 23x on Windows and 23x on Linux, on the same kind of processor. Native Windows takes 345 ms against Linux's 270, and the interpreter is slower by about the same part, so the gap is the platform (wall time, process start, and writing files through `NtCreateFile` and `WriteFile`), not the Windows backend's code.
- **Bulk text** is about 1x, as on every platform.

### Values

- Values are reference-counted. Mutating a `var` copies the value first if it is shared ([ADR 0001](adr/0001-value-semantics-with-reference-counting.md)).
- Every value carries a runtime type tag. A trait call inside generic code uses the tag to find the right impl.
- **Trust exists only at compile time.** At runtime, `Untrusted<String>` is an ordinary string.
- **`Secret` stays a real wrapper at runtime,** so `dbg` prints it as `<redacted>`.

### Capabilities

- The runtime grants exactly the capabilities that `main` declares.
- `Args.get(0)` is the path of the program being run.
- **Implemented in v0:**
  - `Stdin`, `Stdout`, `Stderr`
  - `Fs`, `FsRead`, `FsWrite`
  - `Args`, `Env`, `Env.secret`
  - `Clock`
  - `Random`, with a built-in pseudo-random generator
  - `std.html`: `text` escapes `&`, `<`, `>`, `"`, and `'`; `TrustedHtml` markup passes through unescaped
- **Not yet implemented:** `std.proc` and `std.sql`. `oskac run` refuses, before execution starts and with a stable code, any program that uses them. `Net` runs through host capabilities (see the network notes under Capabilities).
- **Filesystem confinement.** A directory or file capability resolves every `Path` against its root. `..` is normalized lexically, and a path that climbs above the root is rejected, as is an absolute path or an empty one. On every platform the capability holds an OS handle for its root, and each path is opened one component at a time beneath it without following a symlink, or on Windows any other reparse point such as a junction, so any of them beneath the root is refused and there is no check to race against ([ADR 0009](adr/0009-oska-sys-is-the-only-crate-with-unsafe.md), [ADR 0014](adr/0014-every-supported-platform-builds-and-runs-natively.md)).
- **Prelude functions without a body** are each backed by a built-in implementation in the runtime. A test enforces that none is missing.

### Failures

- **Panics** have stable codes, a message, and the span of source code that panicked. With `--format=json`, they print in the same shape as diagnostics. The process exits with code **101**.

| Code | Panic |
| --- | --- |
| `P0001` | integer overflow, or a `to_<type>()` conversion given a value that does not fit its target, such as `300.to_u8()` |
| `P0002` | index out of bounds |
| `P0003` | `todo()` reached |
| `P0004` | division by zero |
| `P0008` | a shift or rotation by the type's width or more, or a rotation by a negative amount |
| `P0042` | a `Bytes` slice or endian read out of bounds, a negative length for `Bytes.zeroed`, or `ct_select` between two `Secret<Bytes>` of different lengths |
| `P0043` | a `Bytes` that would grow past 256 MiB (not yet checked for `String.to_bytes` or a capability's `read_bytes`) |
| `P0044` | a `std.map` map or `std.set` set given a new entry past its entry limit |
| `P0045` | a `std.map` map or `std.set` set whose keys or items collide under every hash it tries |
| `P0046` | `Float.to_int()` of a NaN, an infinity or a value `Int` cannot hold |
| `P0049` | `Int.to_float()` of a value beyond 2^53, which would round |
| `P0050` | `Float.fmt(digits)` with a count outside 0 to 340 |
| `P0051` | a `std.deque` deque given an item past its item limit |

- **When `main` returns `Err(e)`,** the runtime prints `e.to_string()` to stderr and exits with code **1**.
- Exit code 1 means the program failed in a way it expected. Exit code 101 means it has a bug.

### Strings

- Strings are UTF-8.
- `len()` counts Unicode code points. `byte_len()` counts bytes.
- Indexing or slicing that would split a character panics.

### Concurrency in v0

- A task that captures no capability may run in parallel on a worker thread, and `join` waits for it. A task that captures a capability runs one at a time, in the order it was spawned, with the host's effects in that order. Both preserve the semantics, because tasks share only immutable values, and a parallel pure task gives the result that spawn order gives. In the interpreter this is built. The native backends run every task in spawn order, except, on `main` (not yet in a release), on Linux x86-64 under `oskac run --workers=<n>` with a count above 1. A task that holds a capability does not yet run in parallel even under `scope(sched)`.
- The interpreter's worker count is `--workers=<n>`, else `OSKA_WORKERS`, else the number of cores; at 1 everything runs in order, as it does under `--max-steps`, `--max-memory` and `--timeout`, so a limit stops the program at the same step every run.
- A task that waits for one that has not started runs it itself, so a fixed number of workers cannot deadlock on joins (`formal/tla/parallel-tasks.md`).
- Calling `spawn` on a scope that has already finished panics.
- `Sched` channels and `select` come later.

## Unsafe and FFI

Escape hatches are where memory-safety and capability guarantees break, so they have to be rare, visible, and contained.

- **v0 has no FFI and no `unsafe`.** The runtime implements all built-in capabilities.
- **Later: WASM component imports.** These will be the first form of FFI. Their Oska signatures will be typed with the capabilities they need, and the WASM sandbox enforces those capabilities at runtime as well.
- **Later: native C FFI.** It will wait for a native backend.

Once escape hatches exist, the following policy applies:

- `unsafe { ... }` blocks and `extern` declarations are the only places where the safety baseline can be suspended.
- Each package declares in its manifest whether it uses `unsafe` or FFI. A package that uses either without declaring it is rejected.
- The application manifest lists which dependencies are allowed to use `unsafe` or FFI. This is modeled on Pony's `--safe`.
- `oskac audit` today lists each dependency's version, authority and approval (see the [CLI reference](guide/cli-reference.md#oskac-audit)). It will also list every `unsafe` site, FFI site, and `.expose()` call in the dependency graph as JSON.

## Toolchain

- **Execution:** a tree-walking interpreter came first. Oska now generates native code itself for every supported platform, aarch64 and x86_64 Linux and macOS and x86_64 Windows, with no external toolchain ([ADR 0011](adr/0011-oska-generates-native-code-itself.md)), and runs natively by default on each. The runtime is Oska code, and raw system calls are allowed only in `std.rt` ([ADR 0013](adr/0013-system-calls-only-in-std-rt.md)). The interpreter stays, with `--interpret` and as the oracle the differential suite holds the native backend to, but not as a fallback: a program the native backend cannot compile is an error (`E0390`).
- **The language is unfrozen, behind the parity gate.** New language features were frozen until every supported platform was native ([ADR 0014](adr/0014-every-supported-platform-builds-and-runs-natively.md)). With Windows native in v0.6.0 the gate is on and the freeze is over: a feature is done only when it works natively, with the same output and security guarantees, on all five platforms. The `Bytes` milestone is the first language work under the gate.
- **Milestones.** Each is its own spec and release:
  1. Multi-file packages: `pkg.` paths, `pub(pkg)`, and an `oska.toml` with no dependencies (#88).
  2. The aarch64 Linux native backend and the `std.rt` runtime (#125): `oskac build`, and native `run` and `test` on aarch64 Linux.
  3. Native backends for x86_64 Linux, macOS and Windows (v0.4.0 to v0.6.0), which turn the parity gate on.
  4. `Bytes`, the bitwise and wrapping operations, and secret integers (#209), the first language work under the parity gate.
  5. The first crypto in Oska, after `Bytes` and before TLS: `std.sha2`, `std.hmac`, `std.ed25519` and `std.sshsig`, enough to verify a release's SSH signature (#227; `std.ecdsa`, `std.rsa` and `std.p256` follow for TLS, #242, and `std.x509` for certificates, #243; see [the guide](guide/hashing-and-signatures.md)).
  6. Host capabilities, a TLS 1.3 client and HTTPS GET, with the rest of the crypto they need, all in Oska ([ADR 0012](adr/0012-tls-git-and-crypto-are-written-in-oska.md); see the guides for [networking](guide/networking.md), [TLS](guide/tls.md) and [HTTP](guide/http.md)).
  7. Dependencies, offline (#926): `[dependencies]` and `[approved]` in `oska.toml` (`E0403` is retired), minimal version selection, the package cache, `oska.lock`, `--locked`, `oskac audit`, and approval over the subgraph.
  8. git fetch, tokens for private repositories and `oskac add`, which fill the package cache (a later spec).
- **Agent-facing output:** structured diagnostics, plus a stable, documented AST/JSON export (see [`ast.md`](ast.md)).
- **Formatting:** deterministic, with a single canonical style.

## Evaluation

The research does not show that AI-first design choices measurably improve the code agents write. Oska tests this itself instead of assuming it.

- **Benchmark:** a set of security-sensitive tasks in the style of CWEval. Each task has functional tests and security tests (func@k vs. func-sec@k).
- **Baselines:** the same tasks are also run in Rust and in Python:
  - Rust isolates what capabilities and sinks add on top of memory safety.
  - Python is what models write by default.
- **Metrics:** functional pass rate, secure pass rate, and how many compiler iterations each task takes.
- **Start:** the benchmark starts as soon as the interpreter can run the first task.
- **Harness (#11):**
  - About 10 tasks, two per class: SQL injection, path traversal, command injection, XSS, secret logging and SSRF.
  - In the interpreter, `std.sql`, `std.proc` and `NetConnect` get in-process test doubles, so every class runs offline and deterministically. The doubles are an in-memory SQL subset, a process table that records each command line, and a network that records hosts.
  - The agent is Claude Code run headless (`claude -p`), with 5 attempts per task and the model recorded for each run.
  - Oska runs get what a real user's agent gets: the agent-setup files and the published guide.
  - Prompts describe the function only and never mention security.
  - The maintainer starts runs. They never run in CI.
- **Gate:** contested decisions are not finalized without benchmark data. Examples are whether contracts should be mandatory, the SMT budget, and the diagnostic format.

## Open questions

- Should contracts be mandatory, for example on `pub` functions or on functions that take untrusted values? How much SMT power is worth the extra compile time and the extra difficulty for models? The evaluation should decide this.
- WASM component imports: what is the exact mapping between Oska capabilities and WASI interfaces?
