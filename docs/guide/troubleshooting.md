# Troubleshooting

Look up a problem by what you see, or by the diagnostic code. Every program below is checked against the real toolchain when the documentation is tested, so the code each one produces is the code shown. The complete code tables are in the [checker notes](../checker.md#diagnostic-codes), the [runtime notes](../runtime.md), and the [AST reference](../ast.md).

Tools should match on the `code`, never on the message. Read the first diagnostic first: a later one is often a consequence of it. A syntax error is reported alone.

## By symptom

### `oskac run` prints diagnostics and exits with 1

`oskac run` checks the program first and refuses to run it if the check reports anything. Run `oskac check file.osk` to see the same diagnostics with the authority report. Exit code 1 also means `main` returned `Err`; in that case the message is the error's `Display` text and no `error[...]` line appears.

### `oskac run` exits with 2 and runs nothing

The program uses something that cannot run yet, and `oskac` says so before running any of it: `E0370` for the capabilities `Spawn` and `Sched`, `E0371` for the modules `std.sql`, `std.proc` and `std.llm`, `E0380` for a few constructs the interpreter cannot run, and `E0390` for the native backend's [known gaps](../runtime.md#native-builds), which `--interpret` runs. The program may still pass `oskac check`. See [what the runtime refuses](capabilities.md#what-the-runtime-refuses).

### `oskac run` exits with 101

The program panicked, which means it has a bug. The last line on standard error has a `P` code, a message, and the byte range of the expression that panicked. See [debugging](debugging.md#panics).

### My `dbg` output is missing from a pipe or a file

`dbg` writes to standard error, not standard output. Redirect with `2>&1`, or read standard error.

### The program cannot read a file that exists

A directory capability refuses an absolute path, an empty path, a path that climbs out with `..`, and any path that goes through a symlink, whether the link points outside the root, inside it, or nowhere. On Linux and macOS it also refuses an existing file with more than one hard link. The refusal is an `Err(IoError)`, not a panic, so the program sees `Err`. Check the directory you passed to `restrict_to`, and that the path is relative to it. See [attenuation](capabilities.md#attenuation).

### The checker says `Fs`, `FsRead` or `FsWrite` cannot read or write (`E0273`)

Since v0.2.0 these three capabilities only attenuate: `read_to_string`, `list_dir`, `write`, and `create_dir` are gone from them. Narrow to a directory first, and call the method on the result: `fs.restrict_to("<root>").read_to_string(path)`. For one file, use `restrict_to_file("<file>")` and call `read_to_string()` or `write(text)` with no path. Code that must reach anywhere writes `restrict_to("/")`. See [attenuation](capabilities.md#attenuation) and [the notes for v0.2.0](../../CHANGELOG.md#v020).

### `env.secret` panics with `P0020`

The variable is not set. A secret has no stand-in value, so that a missing password can never become an empty one. Set the variable, or use `env.get`, which returns an `Option`.

### A contract that is violated stops the program

`requires` and `ensures` are evaluated on every call, in every build. A false `requires` panics with `P0006` at the call, and a false `ensures` panics with `P0007` at the clause. A program whose contracts were silently false in v0.1.0 now panics. Fix the caller for `P0006` and the function body for `P0007`, or correct the contract if it was wrong. For a failure you expect, such as bad user input, validate with an explicit `if` and return a `Result` instead, because a panic cannot be caught.

### `oskac` is not found

After a [source build](install.md#build-from-source), put `target/release/oskac` on your `PATH`. After an installer, put `~/.oska/bin` on it.

## By code

### Syntax: `E00xx` and `E01xx`

A syntax error is reported alone. Newlines end statements, and there is no `;`.

`E0005`, a `;` at the end of a line. The fix removes it.

```oska error=E0005
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("hi");
    Ok(())
}
```

`E0102`, a string interpolation that holds more than a name or a field path. Compute it with `let` first. The fix does it: it puts `let value = 1 + 2` on its own line before the statement and writes `{value}` in the hole. `oskac fix` applies it when the expression calls only pure functions. The fix is `maybe`, so read it and apply it by hand, when the expression may reach a capability or holds `?`, `return`, `break` or `continue`; when it sits in a `while` condition, on the right of `&&`, `||` or `implies`, or in an `else if` condition, where moving it changes when it runs; or when something earlier in the statement, such as a call, a `?`, arithmetic, a comparison or another hole, runs before it and could have an effect, leave early or change what it reads.

```oska error=E0102
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("total {1 + 2}")
}
```

`E0104`, a `let` or `var` without an initializer. Write `let x: Int = 0`.

```oska error=E0104
fn main() {
    let x: Int
}
```

`E0120`, fields or variants not separated by commas, even on separate lines. The fix inserts the comma.

```oska error=E0120
struct Point {
    x: Int
    y: Int
}
```

`E0143`, a comma after a `match` arm. Arms are one per line, with no commas. The fix removes it.

```oska error=E0143
fn flip(b: Bool) -> Int {
    match b {
        true => 1,
        false => 0
    }
}
```

`E0140`, an or-pattern such as `A | B`. This release has no or-patterns, range patterns, or `@` bindings (`E0141`, `E0142`). Write one arm for each.

```oska error=E0140
fn small(n: Int) -> Bool {
    match n {
        1 | 2 => true
        _ => false
    }
}
```

`E0001`, a character that is not part of the language, such as `$` or a backtick. A module wrapped in a Markdown fence gets `E0001` too, with a `machine` fix: `oskac fix` removes the fence's two lines. `E0002`, an unterminated string.

### Names and types: `E020x` and `E022x`

`E0200`, an unknown type. The fix suggests the closest declared name.

```oska error=E0200
fn shout(text: Strng) -> Int {
    1
}
```

`E0220`, a type mismatch. There are no implicit conversions, so convert explicitly.

```oska error=E0220
fn main() {
    let n: Int = "four"
}
```

`E0221`, an unknown name. The fix suggests the closest local, function, constant, or variant. A capability you did not declare is this error.

```oska error=E0221
fn main(io: Stdout) -> Result<(), IoError> {
    io.println(greeting)
}
```

`E0223`, an operator that does not apply to its operands. `+` works on numbers only, so build text by interpolation.

```oska error=E0223
fn join(a: String, b: String) -> String {
    a + b
}
```

`E0224`, the wrong number of arguments. `E0228`, an unknown method, variant, or associated function, with a "did you mean" fix. `E0227`, an unknown field.

```oska error=E0228
fn main() {
    let xs: List<Int> = List.new()
    let n = xs.length()
}
```

`E0233`, a type the checker cannot infer. Add an annotation.

```oska error=E0233
fn main() {
    let xs = List.new()
}
```

`E0265`, a type that does not implement a needed trait. A common case is interpolating a `Bool`, which has no `Display`. Use `if` and print a message for each case.

```oska error=E0265
fn main(io: Stdout) -> Result<(), IoError> {
    let ready = true
    io.println("ready: {ready}")
}
```

### Mutation and results: `E0229`, `E023x`, `E024x`

`E0229`, assigning to something that is not a `var`. The fix changes `let` to `var`.

```oska error=E0229
fn main() {
    let count = 0
    count = count + 1
}
```

`E0230`, calling a mutating method on a `let` binding.

```oska error=E0230
fn main() {
    let items: List<Int> = List.new()
    items.push(1)
}
```

`E0240`, a dropped `Result`. Handle it, propagate it with `?`, or discard it on purpose with `let _ = f()`.

```oska error=E0240
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("hi")
    Ok(())
}
```

`E0242`, `?` on a `Result` whose error type is not the function's, with no `impl From` to convert it. `E0243`, `?` in a function that does not return the same kind, such as an `Option` in a function returning `Result`. Convert with `.ok_or(err)?`.

```oska error=E0243
fn first(xs: List<Int>) -> Result<Int, String> {
    let head = xs.get(0)?
    Ok(head)
}
```

### Patterns: `E025x`

`E0253`, a `match` that is not exhaustive. The message lists the missing patterns, and the fix adds an arm for each, with `todo()` as its body.

```oska error=E0253
fn name(b: Option<Int>) -> String {
    match b {
        Some(n) => "some"
    }
}
```

`E0254`, an arm that can never match because an earlier one covers it. `E0250`, a pattern that names no variant, such as a misspelled `Nnoe`: an uppercase name in a pattern is always a variant.

### Capabilities: `E021x`, `E027x`, `E028x`

`E0210`, a struct that holds a capability but is not declared `cap`. The fix inserts `cap`.

```oska error=E0210
struct Logger { out: Stdout }
```

`E0211` and `E0212`, a `main` with a parameter that is not a built-in capability or `Args`, or a return type other than `()` or `Result<(), E>` with `E` implementing `Display`.

```oska error=E0211
fn main(name: String) {
}
```

`E0217`, a `main` that declares a directory or file capability (`Dir`, `DirRead`, `DirWrite`, `FileRead`, `FileWrite`). Only attenuation makes one, so declare `Fs`, `FsRead`, or `FsWrite` and call `restrict_to` or `restrict_to_file`.

```oska error=E0217
fn main(docs: DirRead) {
}
```

`E0273`, a call of `read_to_string`, `list_dir`, `write`, or `create_dir` on `Fs`, `FsRead`, or `FsWrite`. These only attenuate. The message shows the fix: narrow first, as in `fs.restrict_to("<root>").read_to_string(path)`.

```oska error=E0273
fn main(fs: FsRead) -> Result<(), IoError> {
    let _ = fs.list_dir(Path.new("."))?
    Ok(())
}
```

`E0270`, a closure that captures a capability passed where a plain `fn` is expected. Declare the parameter `cap fn`. `E0271`, forging a capability. `E0280`, a contract that calls a function with a capability. See [capabilities](capabilities.md). A contract in the wrong place or form is `E0218` (on a method of `impl Trait for Type`: move it to the trait), `E0219` (on `main`), or `E0282` (a `?` or `return` directly in the condition).

### Trust, sinks, and secrets: `E03xx`

`E0300`, untrusted text where trusted `String` is required. Check it with a validator, or vouch for it with `.assume_trusted()`, which is an audit site.

```oska error=E0300
fn open(name: String) -> Int {
    name.len()
}

fn main(args: Args) {
    let who = args.get(1).unwrap_or("x")
    let n = open(who)
}
```

`E0310`, a sink literal whose module is not imported. The fix inserts the `use`.

```oska error=E0310
fn query() {
    let q = sql"SELECT 1"
}
```

`E0341`, text where a sink literal is required. SQL cannot be built from text. `E0350`, `E0351`, and `E0352`, a `Secret` interpolated, compared with `==`, or printed. See [untrusted data and secrets](untrusted-data.md).

### Release builds: `E0216` and `E0293`

`oskac check --release`, the release check, rejects `dbg(...)` and `todo()`, and unused authority: a capability-bearing parameter that its function never uses (`E0296`), or a capability-bearing field of a `cap struct` that no code reads (`E0297`; see [capabilities](capabilities.md)):

```oska
fn main(io: Stdout) -> Result<(), IoError> {
    let n = dbg(1)
    let m: Int = todo()
    io.println("done")
}
```

```console cmd=check release stream=stderr
main.osk:2:13: error[E0216]: `dbg(...)` is not allowed in a release build (bytes 57..63)
    fix: remove `dbg`, keeping its argument
main.osk:3:18: error[E0293]: `todo()` is not allowed in a release build; finish this code first (bytes 81..87)
```

### Runtime: `E0370`, `E0371`, `E0380`, and `P` codes

These come from `oskac run` and `oskac test`, not from `oskac check`. The refusals have exit code 2. The panics have exit code 101, and under `oskac test` they fail only their own test. See [debugging](debugging.md#panics) for the panic table.

### The `wasm32` target: `E0437` and `E0438`

`oskac build --target wasm32` refuses a program whose `main` can reach a capability WASI 0.1 cannot give (`E0437`: `HostConnect`, `NetConnect`, `Net`, `NetListen`, `LoopbackListen`, `Spawn` or `Sched`), and one that computes on a secret integer (`E0438`) unless you pass `--allow-variable-time`. Both exit with 2 and write nothing. See [Building for WebAssembly](wasm32.md).

## Getting the explanation from the toolchain

`oskac explain <code>` prints the catalog entry for a diagnostic code offline: what it means, a program that fails with it, and the same program fixed. The documentation site has the same entry as one page per code at `/codes/E0300`, and all of them as data in `/codes.json`. See [the CLI reference](cli-reference.md#oskac-explain).

```sh
oskac explain E0300
```
