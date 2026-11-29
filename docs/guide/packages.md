# Packages and modules

A program that outgrows one file becomes a **package**: a directory with an `oska.toml` and its modules under `src/`. One file is one module. `oskac check`, `run` and `test` work on the whole package, and every module is checked as one program.

This page describes milestone 1 of packages. There are no dependencies yet; see [what is not supported yet](#not-supported-yet).

## Starting a package

`oskac new` lays a package out for you:

```sh
oskac new demo
oskac new shapes --lib
```

`oskac new demo` writes `demo/oska.toml`, `demo/src/main.osk`, which prints `Hello, world!` and has two tests, and the agent-setup `AGENTS.md` and `CLAUDE.md` (`--no-agent-files` leaves those out). With `--lib` it writes a library, `src/lib.osk`, with no `main`. The result passes `oskac check --release` and `oskac test` as written. `oskac new` refuses a name that is not snake_case and a directory that is not empty, and then writes nothing. See [`oskac new`](cli-reference.md#oskac-new).

A bigger package has this layout, which is also [`examples/shopping`](https://github.com/aparsons/oska/tree/main/examples/shopping):

```text
shopping/
  oska.toml
  src/
    main.osk
    receipt.osk
    pricing/
      tax.osk
```

`oska.toml` names the package. It has one table, `[package]`, with a `name` (snake_case) and a `version` (`MAJOR.MINOR.PATCH`), and an optional `oska`, the oldest `oskac` the package works with:

```text
[package]
name = "shopping"
version = "0.1.0"
oska = "0.4.0"
```

`oska` is a minimum, never an exact pin: a newer `oskac` always accepts it. An older `oskac` refuses the package, from `check`, `run`, `test` and `build`, with `E0407`, which names both versions and how to install a newer one. (An `oskac` that predates the key reports it as an unknown key, `E0402`.) Versions are compared by [semver](https://semver.org) precedence, so `0.5.0-rc.1` is older than `0.5.0`. The key is manifest and tooling, not language: it changes which `oskac` may check a package, never what a checked program means.

A package names the packages it uses in `[dependencies]`, and approves the authority each may use in `[approved]`:

```text
[dependencies]
json = "github.com/acme/json@1.2.0"
fmt_v2 = "github.com/acme/fmt/v2@2.0.0"

[approved]
json = ["Fs", "Net"]
fmt_v2 = []
```

The key is the **alias**, the first name in `use json.x`. It is snake_case, and it is not `pkg` or `std` or the name of a module of the package (`E0408`). The value is the package URL, then `@`, then the minimum version, bare semver (`E0409`). The URL is a host and a path with no scheme and no `@`. A package at major version 2 or higher ends its URL with `/v<major>`, so a new major version is a new package path, and the version after `@` must match the suffix. Every dependency needs an entry in `[approved]` under its alias, and an `[approved]` entry with no dependency is an error (`E0415`): the array lists the capability kinds the package may use, and `[]` means a pure package. Each error names the key and line, and has a fix where one can be said exactly; `oskac check --json` gives it. (`E0403`, which refused a `[dependencies]` table, no longer exists.) Fetching and building with dependencies come in later releases.

Any other key or table is an error (`E0402`). The manifest is a strict subset of TOML: tables, single-line strings, arrays of strings and comments.

`src/main.osk` is the entry module, and the only module that may declare `main` (`E0412`):

```oska fragment
use pkg.receipt
use pkg.pricing.tax

fn main(io: Stdout) -> Result<(), IoError> {
    let total = tax.with_tax(2000)
    io.println(receipt.line("Total", total))
}
```

Run the commands in the package directory, or give the directory as the path:

```sh
oskac check
oskac run
oskac test
```

On `examples/shopping`, `oskac run` prints `Total: 2400 cents`, and `oskac test` runs the tests of every module, each reported after its module, as `test receipt: a line shows its label and its amount ... ok`. A directory with no `oska.toml`, no `src/` or no module is `E0413`. Module file and directory names under `src/` must be snake_case, not keywords, not hidden, and not start with `pkg`, `std` or `main` (`E0410`), and `oskac` follows no symlinks, `oska.toml` included (`E0411`).

## Modules and `use pkg.…`

Every `.osk` file under `src/` is a module. `use pkg.a.b` imports the file `src/a/b.osk`. The first segment of a `use` says where a name comes from: `pkg` is this package, and `std` is the standard library. A path that starts with anything else is `E0294`.

A plain `use` binds the module's last segment, and you reach its items through that qualifier, such as `tax.with_tax`. A brace group imports items by name, with no qualifier:

```oska fragment
use pkg.shapes.{Square, area}

fn describe(s: Square) -> Int {
    area(s)
}
```

There are no glob imports, and no renaming: a `use` that binds a name the module already has, such as two modules both called `util`, is `E0208`. Move one of them, or import by brace group. A `use pkg.…` of a module that does not exist is `E0204`, a name the module does not declare is `E0205`, and modules that import each other in a cycle are `E0207`. In a single file, `use pkg.…` is `E0203`.

## Visibility: private, `pub(pkg)` and `pub`

Everything is private to its module by default. Two markers widen it:

| Marker | Visible to |
| --- | --- |
| none | its own module |
| `pub(pkg)` | every module of the package |
| `pub` | every module, and it is part of the package's API |

```oska fragment
pub(pkg) fn line(label: String, cents: Int) -> String {
    "{label}: {cents} cents"
}

fn helper() -> Int {
    1
}

pub fn version() -> String {
    "1"
}
```

Using a private item from another module is `E0206`, and its machine fix is to insert `pub(pkg) ` at the declaration, in the other file. The same holds below the item: a struct field needs its own `pub` to be read or built from another module, and an inherent method needs `pub(pkg)` or `pub` to be called. The module of an `impl` decides its methods' visibility.

Use `pub(pkg)` for what the package's modules share, and `pub` for what other code is meant to use. The authority report marks each `pub` function, and names every function with `pkg.` and its module path, so two modules can each have a `format`, and no name reads as a `std` one:

```text
fn pkg.main.main: Stdout (io)
fn pkg.pricing.tax.with_tax: pure
fn pkg.receipt.line: pure
```

A diagnostic's location is the file, from the current directory, such as `shop/src/other.osk:4:11: error[E0206]: ...` for `oskac check shop`.

## Libraries and programs

A package with a `src/main.osk` is a program. A package without one is a **library**: `oskac check` and `oskac test` work on it, and `oskac run` refuses it (`E0414`). In a library, mark the modules' entry points `pub`.

## Not supported yet

- **Dependencies.** `oska.toml` has no `[dependencies]`, so a package can import only `pkg` and `std`. They arrive in a later milestone ([ADR 0010](../adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md)).
- **Re-exports.** `pub use` is `E0164`: a module's items can be imported only from the module that declares them.
- **Renaming.** There is no `use … as …`; see `E0208` above.
- **Glob imports.** `use` names modules and items explicitly.

Next: the [CLI reference](cli-reference.md) for how `check`, `run` and `test` take a package, and the [agent guide](agent-guide.md) for the machine-readable loop.
