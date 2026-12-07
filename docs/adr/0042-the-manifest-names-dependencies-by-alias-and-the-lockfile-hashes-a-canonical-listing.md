# The manifest names dependencies by alias, and the lockfile hashes a canonical listing

- **Status:** Accepted (2026-11-28), for the dependencies and lockfile spec (#926). Amends [ADR 0010](0010-packages-are-git-urls-resolved-by-minimal-version-selection.md) and [ADR 0041](0041-a-dependency-approval-covers-its-subgraph-and-packages-come-from-a-cache.md). Amended on 2026-12-05 (spec #1041, ticket #1060): lockfile format 2 adds `edition`. See "Amendment: format 2 adds the edition" at the end.

ADR 0010 and ADR 0041 settle what the dependency system does. This record fixes the details that every later file and tool depends on, so that the build tickets do not decide them one by one: the manifest keys, the lockfile format, the canonical listing that is hashed, and where the package cache is. They are hard to change once a lockfile has been committed.

## Decision

- **Dependencies.** The manifest has a `[dependencies]` table and an `[approved]` table. The manifest subset has no dotted keys, inline tables or arrays of tables (ADR 0010), so a dependency is one string, and its approval is one array under the same key.

  ```toml
  [dependencies]
  json = "github.com/acme/json@1.2.0"     # alias = "<url>@<minimum version>"

  [approved]
  json = ["Fs", "Net"]                    # the authority approved for `json`
  ```

  The key is the **alias**: snake_case, and it is the first segment of `use json.x`. It must not be `pkg` or `std`, or the name of a module of the package. The value is the package URL, then `@`, then the minimum version, which is bare semver. The URL has no scheme and no `@`: it is a host and a path, such as `github.com/acme/json`, and the fetch spec decides which scheme to fetch it with. A package at major version 2 or higher ends its URL with `/v<major>`, so a new major version is a new package path (ADR 0010) and two majors can have two aliases. A version in `@` must match that suffix. The version tag in git is `v` and the version; that matters only to fetching.
- **Approval.** Every dependency needs an entry in `[approved]` with its own alias, and an `[approved]` entry with no dependency is an error. The array lists capability kinds in the same words as the `authority` of an authority baseline (`Fs`, `Net`, `Stdout`, and `cap fn` or `generic T` for those entries), so one reader serves both and a kind covers every kind it can be attenuated into. `[]` means a pure package. The approved authority covers the dependency's whole subgraph (ADR 0041): the union of the authority of every package reachable from it, counted over each package's `pub` API, must be covered by the array.
- **The lockfile.** `oska.lock` is beside `oska.toml`. It is JSON, written by `oskac` and never by hand, with `format` 1 and the list of packages sorted bytewise by URL. Each package has `url`, `version`, `commit`, `sha256` and `authority`. One key per line, two-space indent, LF line endings, a final newline, and nothing else in it, so the file is the same on every platform and changes only when the graph does (the baseline's rules). `authority` is the package's own authority, sorted, not the subgraph's. The root package is not listed.
- **The canonical listing.** The hash is the SHA-256 of the package's files, in this order and form. A file is a regular file below the package directory. The files are sorted bytewise by path. The path is relative, uses `/`, is UTF-8, and holds no NUL, no `..` and no empty or `.` segment. For each file the hashed bytes are: the path, a NUL, the mode, a NUL, the length of the contents in decimal, a NUL, and the contents exactly as stored. There is no timestamp, owner or line-ending change. An empty directory is not listed. A symlink, a reparse point, a device or any other file that is not regular is refused, not skipped.
- **The mode.** The mode is `100644`, and format 1 has no other. A package holds source and data and nothing runs from it (ADR 0010), so a file with an execute bit is refused where the file system shows the bit (Linux and macOS). Windows shows no bit, so the same package hashes the same on all five platforms, and a package with an executable file fails on the first Unix run. The mode stays in the listing so that a later format can use it.
- **The package cache.** The default directory is `packages` under the Oska home: `$OSKA_HOME/packages`, else `~/.oska/packages`. `OSKA_PACKAGE_CACHE` replaces it, and `--package-cache=<dir>` replaces both. A package is at `<cache>/v1/<url>/<version>/`, which holds `commit`, one line of 40 hex digits written by whatever fills the cache, and `files/`, the package's files. The listing covers `files/` only. The cache is not the build cache (`OSKA_CACHE_DIR`): that one may be evicted at any time, and a package must not be. Reading never writes the cache, so it can be read-only.
- **When the lockfile is written.** A command that finds no `oska.lock`, or one that does not match the graph, writes it, unless `--locked` is given. `--locked` refuses any change and is the default when `CI` is set.

## Why

A string for a dependency is the only form the strict subset has, and `url@version` is the form every other tool already uses. One array of kinds for approval means no new vocabulary, so the same code compares an approval, a baseline and a grant. Hashing length-prefixed records means two different sets of files cannot give the same bytes. A fixed mode keeps one lockfile working on all five targets (ADR 0014), which a real mode could not do on Windows. The cache lives beside the toolchain, not the evictable build cache, because a package fetched once must still be there when a build runs offline.

## Considered options

- **TOML for the lockfile.** Rejected: the subset has no arrays of tables, so each package would need an invented table name, and the file would not match the baseline's format.
- **A table per dependency** (`[dependencies.json]`). Rejected: it needs dotted headers, which the subset refuses (ADR 0010), and growing the subset for this would tempt more of TOML in later.
- **The real mode, from the file system.** Rejected: Windows has no execute bit, so the hash would differ by platform.
- **The cache in the build cache directory.** Rejected: eviction would delete packages that a later offline build needs.
- **Hashing a tar or zip of the package.** Rejected: archive bytes depend on the tool, the order and the time stamps, so the same files could give two hashes.

## Consequences

- `E0403` for a `[dependencies]` table is retired, and the new manifest and lockfile errors take codes beside `E0402`.
- Changing the listing, the mode or the lockfile layout means `format` 2 and an ADR. An `oskac` that reads a lockfile with another `format` refuses it and says so.
- The fetch spec fills `<cache>/v1/<url>/<version>/`, and must write `commit` and `files/` as this record says and nothing else.

## Amendment: format 2 adds the edition (2026-12-05)

Spec #1041, ticket #1060. ADR 0052 versions the prelude by edition, so the lockfile must say which edition each package was written for.

- Format 2 adds `edition` to each package, after `version`. The layout is the same in every other way. The hash, the mode and the canonical listing do not change.
- An `oskac` refuses a lock of format 1 with `E0427`. The message says to delete `oska.lock` and write it again.
- There is no migration code. A lock is written by `oskac` and never by hand, so writing it again costs one command. A format 1 lock has no edition to carry over.
- The rule in "Consequences" still holds: a change to the layout means a new `format` and an ADR.
