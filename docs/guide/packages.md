# Packages and modules

A program that outgrows one file becomes a **package**: a directory with an `oska.toml` and its modules under `src/`. One file is one module. `oskac check`, `run` and `test` work on the whole package, and every module is checked as one program.

A package can use other packages, its **dependencies**. They work offline only: `oskac` reads them from a local package cache and never fetches them. See [dependencies](#dependencies) and [what is not supported yet](#not-supported-yet).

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

`oska.toml` names the package. Its `[package]` table has a `name` (snake_case) and a `version` (`MAJOR.MINOR.PATCH`), and two optional keys: `oska`, the oldest `oskac` the package works with, and `edition`, the version of the prelude the package is written for:

```text
[package]
name = "shopping"
version = "0.1.0"
oska = "0.4.0"
```

`oska` is a minimum, never an exact pin: a newer `oskac` always accepts it. An older `oskac` refuses the package, from `check`, `run`, `test` and `build`, with `E0407`, which names both versions and how to install a newer one. (An `oskac` that predates the key reports it as an unknown key, `E0402`.) Versions are compared by [semver](https://semver.org) precedence, so `0.5.0-rc.1` is older than `0.5.0`. The key is manifest and tooling, not language: it changes which `oskac` may check a package, never what a checked program means.

`edition` is a year in a string, such as `edition = "2026"` ([ADR 0052](../adr/0052-a-prelude-type-name-can-be-shadowed-and-the-prelude-is-versioned-by-edition.md)). A change that can alter what existing code means, such as a new prelude trait or function, ships in a new edition, so a package that names its edition keeps its meaning. A manifest without `edition` means the current edition, `2026`. A value that is not a four-digit year, or not an edition this `oskac` knows, is `E0439`, which names the editions it knows. `oska.lock` records the edition of each package in the graph, so a package whose edition changes changes the lock.

A package names the packages it uses in `[dependencies]`; see [dependencies](#dependencies).

Any other key or table than `[package]`, `[dependencies]`, `[approved]`, `[crypto]` and `[[embed]]` (below) is an error (`E0402`). The manifest is a strict subset of TOML: tables, single-line strings, arrays of strings and comments.

`oska.toml` also takes `[[embed]]`, an array of tables: each entry is a `path`, and an optional `name` which defaults to the path's file name. `oskac build --embed <path>[=<name>]` (repeatable) adds the same kind of entry from the command line; the two combine into one list, and two assets sharing a name, from either source, is a build error. See [`oskac build`](cli-reference.md#oskac-build).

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

## Dependencies

A dependency is a package that another package uses. Dependencies work offline only in this release: `oskac` reads each one from the package cache on your disk, and it never uses the network. Fetching a package from git, tokens for private repositories and `oskac add` are a later spec. Until then, you put each package in the cache yourself. No code of a dependency runs while `oskac` resolves, verifies or builds it: a package has no build script and no install hook.

### Writing `[crypto]`

`[crypto]` sets the algorithm policy that `oskac check` holds the program to, and whether TLS offers the post-quantum hybrid:

```toml
[crypto]
policy = "default"
tls_hybrid = true
fips = false
```

`policy` is `default`, `cnsa-2.0` or `compat`. `default` refuses ML-KEM-512 and ML-DSA-44 (`E0458`); `cnsa-2.0` allows only ML-KEM-1024 and ML-DSA-87; `compat` allows every parameter set. Under `default` and `compat`, a quantum-vulnerable algorithm (X25519, Ed25519, ECDSA, RSA, ECDH P-256) is a note from 2031-01-01 and an error from 2036-01-01 (`E0459`); under `cnsa-2.0` the dates are 2027-01-01 and 2031-01-01. The check uses the system clock's date; `oskac check --today 2031-01-01` or the `OSKA_TODAY` variable gives another. No finding can be waived: change the profile, or the code.

`tls_hybrid` is `true` unless the manifest says `false`. With `false`, `TlsConfig.default()` does not offer X25519MLKEM768 and a handshake uses X25519 alone, which the policy dates. A value that is not one of these is `E0405`, and any other key in `[crypto]` is `E0402`. `fips` is `false` unless the manifest says `true`, or `oskac check --fips` is given. FIPS mode refuses X25519 used alone (`E0460`): a call that reaches X25519 with no ML-KEM beside it, or any call that reaches it through TLS when `tls_hybrid = false`. The hybrid X25519MLKEM768, ML-KEM-768 and ML-KEM-1024 pass. FIPS mode uses only approved algorithms, implemented in Oska. **Oska is not FIPS 140-3 validated**: it has no CMVP certificate, and the mode is a check, not a validation. `[crypto]` is the one table that takes a boolean.

### Writing `[dependencies]` and `[approved]`

A package names the packages it uses in `[dependencies]`, and approves the authority each may use in `[approved]`:

```text
[dependencies]
json = "github.com/acme/json@1.2.0"
fmt_v2 = "github.com/acme/fmt/v2@2.0.0"

[approved]
json = ["Fs", "Net"]
fmt_v2 = []
```

The key is the **alias**, the first name in `use json.x`. It is snake_case, and it is not `pkg` or `std` or the name of a module of the package (`E0408`). The value is the package URL, then `@`, then the minimum version, bare semver (`E0409`). The URL is a host and a path with no scheme and no `@`. A package at major version 2 or higher ends its URL with `/v<major>`, so a new major version is a new package path, and the version after `@` must match the suffix. Two major versions of one package can each have an alias.

Every dependency needs an entry in `[approved]` under its alias, and an `[approved]` entry with no dependency is an error (`E0415`). The array lists the capability kinds the dependency may use, in the same words as the `authority` of an [authority baseline](cli-reference.md#authority-baseline), such as `Fs`, `Net` and `Stdout`. A kind covers every kind it can be narrowed into, so `Fs` covers `FsRead`. `[]` means a pure package. Each manifest error names the key and the line, and has a fix where one can be said exactly; `oskac check --json` gives it.

### Using a dependency: `use <alias>.x`

`use json.parse` imports the file `src/parse.osk` of the dependency with the alias `json`, the same way `use pkg.parse` does for this package, and you reach its items as `parse.decode`. A brace group imports items by name:

```oska fragment
use json.parse.{decode, Value}

fn first(text: String) -> Value {
    decode(text)
}
```

`pkg`, `std` and an alias each have one meaning, so the first name of a `use` always says where a name comes from. Inside a dependency, `pkg` means that dependency. Only the `pub` items of a dependency can be used. A private item, a `pub(pkg)` item or a `pub(pkg)` method is `E0206`, with no fix. A dependency's own tests do not run. The authority report names a dependency's functions with a `package` tag, such as `[github.com/acme/json@1.2.0]`, and a diagnostic names its files by package, version and path, such as `github.com/acme/json@1.2.0/src/parse.osk`.

### Resolution: minimal version selection

`oskac check`, `run`, `test` and `build` resolve the whole graph of packages, the dependencies of the dependencies too, and check and run it as one program. For each package path, resolution picks the highest of the minimum versions that anything in the graph asks for. It never picks a newer release that nobody asked for, so the graph is the same on every platform and every run, and it needs no solver. A package that is not in the cache at that version is `E0420`, or `E0417` when the build reads it. A cycle of packages is `E0419`, and the message lists it. A cached package whose own `oska.toml` names another version than its directory is `E0421`.

### The package cache

The package cache is a directory that holds each package at each version it has. It is read-only for `oskac`: reading never writes it, so a read-only directory works, such as one mounted into CI. The location is, in this order:

1. `--package-cache=<dir>`.
2. The environment variable `OSKA_PACKAGE_CACHE`.
3. `packages` in the Oska home: `$OSKA_HOME/packages`, else `~/.oska/packages`.

A package is at `<cache>/v1/<url>/<version>/`. That directory holds `commit`, one line of 40 hex digits, and `files/`, the files of the package. The package cache is not the build cache (`OSKA_CACHE_DIR`), which `oskac` may empty at any time. `oskac` refuses a package in the cache that holds a symlink, a file that is not regular, a file with an execute bit or a path that leaves the package (`E0418`, `E0429`).

### The lockfile `oska.lock`

`oska.lock` is beside `oska.toml`. `oskac` writes it and you never edit it. It is JSON with `"format": 2` and one entry for each package in the graph, sorted bytewise by URL. The package itself is not listed. It has one key per line, two-space indent, LF line endings and a final newline, so it is the same on every platform and changes only when the graph changes:

```text
{
  "format": 2,
  "packages": [
    {
      "url": "github.com/acme/text",
      "version": "1.2.0",
      "edition": "2026",
      "commit": "0123456789abcdef0123456789abcdef01234567",
      "sha256": "4e5e226b2ca585b06c74fa3b31d86f37ad87afc9b7608e605dc4a90858ad8eba",
      "authority": []
    }
  ]
}
```

- `version` is the version that resolution picked.
- `commit` is the commit the package was fetched at, from the `commit` file in the cache.
- `sha256` is the SHA-256 of the canonical listing of the files of the package. The listing is the files sorted bytewise by path. For each file it holds the path, the mode, the length and the contents exactly as stored, so a line ending is never changed. The mode is `100644` for every file, so the hash is the same on Linux, macOS and Windows.
- `authority` is the authority of the package alone, sorted, counted over its `pub` items.

Each build checks the cached packages against `oska.lock`. A package whose contents or commit differ from its entry is `E0428`. A lockfile that is not valid is `E0426`, and one with another `format` is `E0427`: delete `oska.lock` and run `oskac check` to write it again. A lockfile from an earlier `oskac` is format 1, and format 2 added each package's `edition`. A package with no dependencies has no `oska.lock`.

A command that finds no `oska.lock`, or one that does not match the graph, writes it. When it cannot, the error is `E0436`. Review the change and commit the file.

### `--locked`

`--locked` never writes `oska.lock`. When the file would change, the command fails with `E0435`, which says what would change and how to write the file. `--locked` is the default when the environment variable `CI` is set and not empty. So commit `oska.lock`, and run once without `--locked` after you change a dependency.

```sh
oskac check --locked
oskac check --package-cache=/ci/packages
```

### `oskac audit`

`oskac audit` lists every package the package depends on, directly or not, with its version, its own authority and each approval that covers it. `--format=json` gives the same as one JSON object. It checks the package first, and it never writes `oska.lock` or the cache. See [`oskac audit`](cli-reference.md#oskac-audit).

```sh
oskac audit
oskac audit --format=json
```

### Approval covers the subgraph

The approval of a direct dependency covers its whole **subgraph**: that dependency and every package it pulls in. The authority of each package counts only its `pub` items, so a private or `pub(pkg)` function adds nothing. A narrowing, where a package needs less than before, passes, and `oska.lock` shows the lower authority.

A widening anywhere below an approved dependency fails the build with `E0430`. The message names the package, the kinds and the path of aliases from your dependency to it:

```text
app/oska.toml:9:1: error[E0430]: `github.com/acme/netio@1.0.0` has authority `Net` that the approval of `wire` does not cover (reached through wire -> netio); `[approved]` lists nothing for `wire`: review the package, then add the kinds to `wire` in `oska.toml`, or pin a version that does not need them
```

Here `wire` is your dependency, and `netio` is a package that `wire` uses. The package `netio` now needs `Net`, which the array for `wire` does not list. Ask whoever added `netio` to `wire` why it needs `Net`. If you accept it, add `"Net"` to the array of `wire` in `[approved]`. That change is a reviewed diff of `oska.toml`. If you do not, pin a version of `wire` that does not need it.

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

- **Fetching dependencies.** Nothing downloads a package. Fetching from git, tokens for private repositories and `oskac add` are a later spec ([ADR 0010](../adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md)); until then you fill the package cache yourself.
- **Path dependencies and a registry.** A dependency is a URL and a version from the package cache, never a path on disk ([ADR 0041](../adr/0041-a-dependency-approval-covers-its-subgraph-and-packages-come-from-a-cache.md)).
- **Re-exports.** `pub use` is `E0164`: a module's items can be imported only from the module that declares them.
- **Renaming.** There is no `use … as …`; see `E0208` above.
- **Glob imports.** `use` names modules and items explicitly.

Next: the [CLI reference](cli-reference.md) for how `check`, `run` and `test` take a package, and the [agent guide](agent-guide.md) for the machine-readable loop.
