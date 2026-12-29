---
name: oska
description: Check, fix, run and test Oska code with oskac. Use when writing or changing Oska code, in .osk files or oska.toml.
paths: ["**/*.osk", "**/oska.toml"]
---

## Working with Oska

This project is written in [Oska](https://oskalang.dev), a language where a function can reach only the capabilities it is handed, and text from outside is tracked as `Untrusted`. The compiler `oskac` is built for this loop.

### Syntax card

No `;`: a line break ends a statement. A block's value is its last expression. A `let` cannot be assigned again; a `var` can. Types and variants start uppercase; functions, parameters and variables lowercase. Comments are `//`.

```oska
struct User { name: String, age: Int }

enum Shape {
    Circle { radius: Int },
    Rect(Int, Int),
    Empty,
}

impl User {
    fn greet(self) -> String {
        "hi {self.name}"
    }

    fn birthday(var self) {
        self.age = self.age + 1
    }
}

fn area(shape: Shape) -> Int {
    match shape {
        Shape.Circle(radius: r) => 3 * r * r
        Shape.Rect(w, h) => w * h
        Shape.Empty => 0
    }
}
```

`match` must cover every case. No commas between arms. Build values with calls: `User(name: "Ada", age: 36)`, `Shape.Rect(3, 4)`.

There are no exceptions and no `null`: use `Option<T>` and `Result<T, E>`. `?` returns a `None` or `Err` early. There is no `unwrap`: use `?`, `unwrap_or` or `match`. Ignoring a `Result` is an error; `let _ = f()` discards one.

```oska
fn sum(line: String) -> Result<Int, String> {
    var total = 0
    for part in line.split(",") {
        let n = part.trim().parse_int().ok_or("not a number")?
        total = total + n
    }
    Ok(total)
}

fn doubled(count: Int) -> List<Int> {
    var out: List<Int> = List.new()
    var i = 0
    while i < count {
        out.push(i)
        i = i + 1
    }
    out.map(|x| x * 2)
}

test "sums and doubles" {
    t.assert_eq(sum("1, 2"), Ok(3))
    t.assert_eq(doubled(2), [0, 2])
}
```

Loops are `for x in list`, `for i in 0..n` (without `n`) and `while`. A string hole holds only a name or a field path, such as `{user.name}`: compute with `let` first. `+` is for numbers only, so build text with holes. `len()` counts characters; also `trim`, `split`, `contains`, `starts_with`, `replace` and `parse_int`.

A function reads or writes the outside world only through capabilities in its parameters (the debug print `dbg`, refused by `--release`, aside), and `main` gets those it declares, such as `Stdout`, `Fs`, `Env` or `Net`. Narrow one before you pass it on. `Args` is plain input.

Text read from files, arguments, standard input or `env.get` is `Untrusted<String>`. A plain `String` is trusted, and untrusted text in its place is `E0300`. Check the text in a validator, and only there call `.assume_trusted()`.

```oska
struct FileName { raw: String }

fn file_name(raw: Untrusted<String>) -> Option<FileName> {
    if raw.is_empty() || raw.contains("/") { return None }
    Some(FileName(raw: raw.assume_trusted()))
}

fn show(io: Stdout, docs: DirRead, name: FileName) -> Result<(), IoError> {
    let text = docs.read_to_string(Path.from(name.raw))?
    io.println(text)
}

fn main(io: Stdout, fs: Fs, args: Args) -> Result<(), IoError> {
    let docs = fs.restrict_to("public").read_only()
    match file_name(args.get(1).unwrap_or("index.txt")) {
        Some(name) => show(io, docs, name)
        None => io.println("bad name")
    }
}
```

### The loop

1. Check: `oskac check <file.osk> --format=json`. Read `diagnostics`, and match on each `code`, not on the message.
2. Apply machine fixes: `oskac fix <file.osk>` applies every fix that is certain, checks again after each, writes each changed file once, and prints what it changed and which diagnostics remain. `oskac fix <file.osk> --dry-run` shows the diff and writes nothing. It never applies a fix whose `applicability` is `maybe`, and applies one that is `placeholders`, such as the `todo()` arms of `E0253`, only with `oskac fix <file.osk> --placeholders`: read what it did and fill them in. Do not apply fixes by hand with the bytes of their `edits`.
3. Fix the rest by hand, one diagnostic at a time. `oskac explain <code>` explains a code offline, with an example and its fix. `oskac explain <code> --format=json` says the same as JSON.
4. Run: `oskac run <file.osk> -- args`. It compiles the program natively and runs it, on Linux, macOS and Windows. A program the native backend cannot compile yet is refused with `E0390`; `oskac run --interpret` runs it on the interpreter. Output, reports and exit codes are the same on both. If a native result looks wrong, compare with `oskac run --interpret` and report any difference as a bug.
5. Test: `oskac test <file.osk>` (native or interpreted, as `run`). Add a test for every behavior you add.
6. Compare the authority: `oskac check <file.osk> --baseline=authority.json` compares what each function can reach with the project's committed baseline (see below), and lists the functions that gained a capability, the new audit sites, and the functions that stopped being pure. It exits with exit code 3 when authority widened. Without a baseline, save the report before you change anything (`oskac check <file.osk> --format=json > before.json`) and compare with `oskac check <file.osk> --baseline=before.json`. The authority report is in `functions` and `audit` of `oskac check <file.osk> --format=json`.
7. Before you finish, `oskac check <file.osk> --release`, the release check, must pass: no `dbg(...)`, no `todo()`, and no unused authority, a capability-bearing parameter that its function never uses (`E0296`) or a capability-bearing `cap struct` field that no code reads (`E0297`). Remove such a parameter or field rather than use it for show; `oskac fix <file.osk> --release` removes an unused parameter from `main`. It also rejects a vacuous contract: a `requires` or `ensures` clause that is constant (`E0361`) or compares a value with itself (`E0362`), an `ensures` that never uses the result (`E0363`), and `requires` clauses that contradict each other (`E0364`). Write what the function promises.
8. Format: `oskac fmt <file.osk>` rewrites a file into the one canonical style (no options; `oskac fmt` with no file formats a package's `src/` and `tests/`), and `oskac fmt --check` lists what is not formatted and exits 1. Run it before you commit. It refuses a file that does not parse, and a comment it cannot place without changing which code it describes (inside an expression, say): move that comment to its own line above the statement, or to the end of the line.

### Ask the checker

Five read-only commands answer a question without you writing code and reading the errors. Each takes `--json` and works on a program that has errors; none writes a file.

- `oskac context <file.osk> --function <name>` (or `--at <line>:<col>`): what is in scope there, with types: parameters, locals, the module's items, the prelude and `std` names, the capabilities held, the contracts that apply and each `todo()` with the type it must give.
- `oskac obligations <file.osk>`: what is still open before `oskac check <file.osk> --release` passes, each with a span and a next step. An entry with `needs_human` set is for the user: do not apply a repair for it.
- `oskac explain-type <Type> [file.osk]`: what a type is, its fields, methods and traits, whether it is a capability, and how trust and classification flow through it. It is not `oskac explain <code>`, which explains a diagnostic code.
- `oskac effects <file.osk> [--function <name>]`: the authority of the program or of one function, as the authority part of `oskac check <file.osk> --format=json`.
- `oskac verify <file.osk> [--baseline=authority.json]`: one verdict on whether the program is ready. A part that did not run is `not-run`, and the verdict is then `incomplete`, never `ok`: `verify` takes no base for the guard (run `oskac check --guard <base>` for that), so a program that passes everything else is `incomplete` (exit code 0).

### The authority baseline

`authority.json` is the program's authority baseline: a saved record of its authority, committed with it and reviewed in any change that edits it. `oskac check <file.osk> --update-baseline=authority.json` writes it, and only when the program has no diagnostics. CI runs `oskac check <file.osk> --baseline=authority.json`. There is no flag that lets a widening pass: approving one is a reviewed change to `authority.json`.

### Layout

A program is one `.osk` file, or a package: an `oska.toml` (`[package]` with a `name` and a `version`) and modules under `src/`, where `src/main.osk` is the entry and `use pkg.a.b` imports `src/a/b.osk`. For a package, run `oskac check`, `oskac run` and `oskac test` in its directory, with no file. Items are private to their module until marked `pub(pkg)` (the whole package) or `pub` (its API); when `E0206` offers a fix, it adds that marker. A package can list `[dependencies]` and approve their authority in `[approved]`, read offline from the package cache; nothing fetches them yet. There are no re-exports or import renaming yet. `oskac build <file.osk>` (or `oskac build` in a package) writes an executable, on any host, that runs without `oskac`: for the host's platform (`linux-aarch64` where the host has no backend), or with `--target` and `linux-aarch64`, `linux-x86_64`, `macos-aarch64`, `macos-x86_64` or `windows-x86_64` for another one (`--target all` writes all five, named `<name>-<platform>`, into the `-o` directory); `-o out` names it.

### Rules

- Do not widen authority to make an error go away: do not add capabilities to `main`, and do not call `.assume_trusted()` or `.expose()` without saying why. Prefer a narrower capability, such as `fs.read_only()` or `fs.restrict_to("dir")`.
- Anything from files, arguments, standard input, or the environment is `Untrusted`. Check it before you use it.
- Never write a secret into a source file, a test, or a log.
- Binary data is `Bytes`, not `String`. Keep key material in a `Secret` (`Secret<Bytes>`, `Secret<U32>`): compare it with `ct_eq` or `constant_time_eq` and choose with `ct_select`, because the checker refuses a secret as a condition, an index, a divisor, a shift amount or an ordering.
- Do not refresh a committed baseline to make the gate pass without telling the user why. Updating it is the approval of a wider authority, and that is the user's decision.
- Say in your summary when the authority report changed.

### Where to read more

- Index for agents: https://oskalang.dev/llms.txt (the documentation in one file: https://oskalang.dev/llms-full.txt).
- Every error code, with an example and its fix: https://oskalang.dev/codes.json, or one code at https://oskalang.dev/codes/E0300.
- Agent guide: https://oskalang.dev/guide/agent-guide.md.
- Packages and modules: https://oskalang.dev/guide/packages.md.
- Binary data and key material: https://oskalang.dev/guide/bytes.md and https://oskalang.dev/guide/secrets.md.
- How this `oskac` was installed: `oskac self info --format=json` (offline; it reads the install receipt).
- Whether an update exists, and whether this binary is the published one: `oskac self check --format=json` (it changes nothing). To update a managed install: `oskac self update`; `oskac self update --rollback` goes back one version. Use these, not an ad-hoc download.
  For an install that is not managed, run the installer again (its `--check --json` asks and installs nothing): https://oskalang.dev/install.sh or https://oskalang.dev/install.ps1.
