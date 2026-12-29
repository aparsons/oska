# Oska guides

Task-oriented guides for the `oskac` toolchain. Oska is pre-alpha. The latest release is **v0.6.0**, and these pages track `main`, which can be ahead of it: the [install guide](install.md) lists what changed in each release. The programs and outputs on these pages are checked against the real toolchain by `cargo test`.

## Start here

1. [Install](install.md): one-line installers for the latest release, or build from source.
2. [Quickstart](quickstart.md): write, check, run, and test a program.
3. [Language tour](language-tour.md): the syntax and types in one sitting.
4. [Packages and modules](packages.md): split a program into modules, with `oska.toml` and `use pkg.…`.
5. [What works today](what-works-today.md): which features check, which run, and where.

## Concepts

- [The prelude, shadowing and editions](prelude.md): a type you declare wins over a prelude type, what `edition` in `oska.toml` does, and which `std` module holds each moved type.
- [Capabilities and authority](capabilities.md): how a program's effects are visible in its signatures.
- [Untrusted data and secrets](untrusted-data.md): how Oska keeps injection and leaks out of programs.
- [Bytes and binary data](bytes.md): `Bytes`, endian reads and writes, the bitwise and wrapping integer operations, and untrusted bytes.
- [Maps](maps.md): the prelude's `Map<K, V>`, its insertion order, update and remove rules, key types, and limits.
- [Sets](sets.md): the prelude's `Set<T>`, its insertion order, `union`, `intersection` and `difference`, item types, and limits.
- [Dates, times and time zones](time.md): `std.time`, instants, durations, civil dates, named zones with gap and fold results, and RFC 3339.
- [Deques](deques.md): the prelude's `Deque<T>`, pushes and pops at both ends, `get`, and its limit.
- [Sorted maps and sets](sorted.md): `SortedMap<K, V>` and `SortedSet<T>`, ascending order, `first` and `last`, the `Ord` key rule, and cost.
- [Regular expressions](regex.md): `std.regex`, a pattern that cannot take exponential time, groups, replace and split, the error codes, and why a pattern must be trusted text.
- [Asking the checker](agent-queries.md): `oskac context`, `obligations`, `effects`, `explain-type` and `verify`, read-only questions an agent asks before and after it edits, and why `verify` says `incomplete` today.
- [Floats and std.math](floats.md): `Float`, the rules that pin every result, conversions, text, and the fast tier of `std.math`.
- [Hashing, HMAC and verifying SSH signatures](hashing-and-signatures.md): `std.sha2`, `std.hmac`, `std.ed25519`, `std.sshsig`, `std.ecdsa`, `std.rsa` and `std.p256`, and what their assurance is.
- [Certificates and the root store](x509.md): `std.x509`, which parses certificates, validates a server's chain against Mozilla's pinned roots and checks the host name.
- [Post-quantum cryptography](post-quantum.md): ML-KEM and ML-DSA, the hybrid TLS default, the `[crypto]` policy, `oskac crypto` and FIPS mode.
- [Typed records on disk: std.store](store.md): `std.store`, an embedded store of sealed, typed records with labels, typed queries, scan budgets and snapshots, and what it does not do.
- [Networking with host capabilities](networking.md): `HostConnect`, `Connection`, loopback listening, and how a test sees the network.
- [Certificates from an ACME CA](acme.md): `std.acme`, which issues and renews a certificate with HTTP-01 or DNS-01, keeps keys and certificates in one directory, supports External Account Binding, and what waits on the web services spec.
- [TLS 1.3](tls.md): `std.tls`, a TLS client written in Oska, and what it checks.
- [HTTPS GET](http.md): `std.http`, which fetches a file over TLS and returns an untrusted body.
- [Data classification](classification.md): `Classified<String, Confidential>`, sink ceilings, `Declassify`, and the known holes.
- [Secrets and constant-time code](secrets.md): secret integers, `Secret<Bytes>`, `ct_eq` and `ct_select`, and what the checker refuses.
- [Threat model](threat-model.md): what Oska guarantees, where each guarantee stops, the supply chain, and what the site trusts.

## Working with the toolchain

- [Testing with `oskac test`](testing.md)
- [Debugging: `dbg`, panics, and `--format=json`](debugging.md)
- [Profiling: where a program's steps go](profiling.md): `oskac profile`, steps and values per function, `--main`, the JSON report, and `--compare`.
- [The language server: `oskac lsp`](language-server.md): go to definition, find references, hover and outline in any editor that speaks LSP, and how to set up VS Code, Neovim, Helix, Zed, Emacs and Claude Code.
- [Troubleshooting](troubleshooting.md): by symptom and by diagnostic code.
- [CLI reference](cli-reference.md)
- [Style guide](style.md): the one canonical style `oskac fmt` writes, the 100-column width, and the comment rules.
- [Building for WebAssembly](wasm32.md): `oskac build --target wasm32`, what runs, the refused set, `E0437` and `E0438`, `--allow-variable-time`, and what is a later spec.
- [Releasing an application](releasing.md): `oskac release`, how your users verify a release, and Authenticode and Apple notarization as your own steps.
- [Signing and notarizing for macOS](macos-signing.md): what `oskac`'s ad-hoc signature does, and how to sign with a Developer ID and notarize.
- [The install receipt](install-receipt.md): what the installers record, and what each uninstaller does with it.
- [Agent guide](agent-guide.md): the check, fix, run, test, and authority loop, with machine-readable output.

## Examples

Each example page shows the program's source and its `oskac check` authority report.

- [hello](examples/hello.md)
- [capabilities](examples/capabilities.md)
- [an MCP server](examples/notes_server.md)
- [an inventory on std.store](examples/store_inventory.md)

## Reference

- [Design notes](../design.md), [checker notes](../checker.md), [runtime notes](../runtime.md), and the [AST reference](../ast.md).
- [Glossary](../../GLOSSARY.md) and the [decision records](../adr/).
