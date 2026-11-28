# How does Oska compare to other programming languages in terms of functionality? What is missing, what should come first, and how could it be AI-first and secure-by-default?

Date of access: 2026-11-28. Repo snapshot: `main` at `5a2f09a` (merge of PR #893). Statements marked "Inference:" are my conclusions, not a source's.

This note does not repeat [the design research](2026-11-ai-first-secure-language.md) (why capabilities, effects and contracts) or [the Rust-replacement note](2026-11-oska-replacing-rust.md) (a 2026-11-17 gap list; much of its "missing" list has since shipped: Float, Map, Bytes, JSON, files, TLS). It updates the inventory and adds a cross-language view.

## Summary

- Oska's security core is ahead of every mainstream language here: capability-only authority, a trust flag on text, secrets, authority baselines, unused-authority errors, and one behaviour on five native targets from one toolchain. Its general-purpose breadth is far behind: no dependencies, no formatter, no language server, no regex, no date/time, no set, no FFI, no WASM, no parallelism, and SQL and process spawning only type-check. ([what-works-today](../guide/what-works-today.md), [packages](../guide/packages.md))
- Inference: the ranking that follows is driven by one test: what blocks an agent from finishing a realistic task in Oska, and what is cheap because a capability or flag already exists.
- Recommended top 5, in order: (1) run `std.sql` and `std.proc`; (2) `oskac fmt` plus `oskac lsp`; (3) package dependencies with lockfile and authority approval; (4) `Set`, regex, date/time and the rest of the core data library; (5) static contract proving with an SMT solver, with `old()`.
- Open: I could not read the Swift Programming Language book, the Kotlin coroutines internals or the TypeScript soundness page (the first needs JavaScript; the others were summaries). Those matrix cells rest on the fetched page's partial text or are marked "(background)".

## 1. Inventory: what Oska has today

Each line cites the repo file that owns the claim.

**Language core**
- Structs, enums with data, exhaustive `match`, generics, traits with default methods, closures, `Option`/`Result`, immutable-by-default bindings. [design.md "Safety baseline", "Types and modules"](../design.md); [what-works-today](../guide/what-works-today.md).
- Traits: no associated types, no `dyn`, static dispatch only, orphan rule; no inheritance, overloading or higher-kinded types. [design.md "Traits in v0"](../design.md).
- No user macros, no hidden control flow. [ADR 0003](../adr/0003-no-user-defined-macros.md).
- Call-style constructors and enforced capitalization, so one spelling per construct. [ADR 0004](../adr/0004-call-style-constructors.md), [ADR 0005](../adr/0005-capitalization-is-enforced.md).
- Memory model: value semantics with reference counting; no raw pointers, lifetimes or shared mutable references. [ADR 0001](../adr/0001-value-semantics-with-reference-counting.md).
- Errors as values; `?` converts through an explicit `From`; panics are uncatchable; `unwrap`/`expect` refused. [design.md](../design.md), [CHANGELOG.md](../../CHANGELOG.md) (Option and Result methods).
- Checked 64-bit `Int` (overflow panics), sized ints with explicit conversions, wrapping and saturating ops. [design.md "Safety baseline"](../design.md).
- Ordering: `Ord` on ints, `Bool`, `String`, `Option`, `List`; sort methods. [ADR 0034](../adr/0034-ord-and-ordering-order-every-comparable-type.md), [GLOSSARY.md](../../GLOSSARY.md) "Ord".

**Data and numerics**
- `List<T>`, `Bytes`, `Range<T>`, `Path`, strings as UTF-8. [prelude.osk](../../crates/oska-check/src/prelude.osk); [bytes guide](../guide/bytes.md).
- `Map<K, V>`: insertion-ordered, fixed unseeded hash, entry limit. [ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md), [maps guide](../guide/maps.md). No map literal yet ([CHANGELOG.md](../../CHANGELOG.md), #591).
- `Float` with results pinned to the bit on every platform; `std.math`. [ADR 0027](../adr/0027-float-results-are-pinned-by-the-spec-on-every-platform.md), [floats guide](../guide/floats.md), [std/math.osk](../../crates/oska-check/src/std/math.osk).
- No `Set` type: `Set<` appears nowhere in the prelude or `std/map.osk` (grep, 2026-11-28).

**Effects, capabilities and trust**
- Capabilities are the effect system; a function without capability parameters is pure and deterministic. [ADR 0002](../adr/0002-capabilities-are-the-effect-system.md).
- Built-in capabilities: `Stdin/Stdout/Stderr`, `Fs` (attenuates to `FsRead`, `FsWrite`, `Dir*`, `File*`), `Net` (to `NetConnect`, `NetListen`, `HostConnect`, `LoopbackListen`), `Env`, `Clock`, `Random`, `Budget`, `Approver`, `Sched`, `Spawn`. [capabilities guide](../guide/capabilities.md), [prelude.osk](../../crates/oska-check/src/prelude.osk).
- `Sched` and `Spawn` are refused at run time (`E0370`). [capabilities guide](../guide/capabilities.md).
- Confined files: each path component opened beneath the previous handle; symlinks, reparse points and hard links refused. [ADR 0008](../adr/0008-file-access-goes-through-confined-capabilities.md), [threat-model](../guide/threat-model.md).
- Network narrowed by host; DNS stub resolver written in Oska. [ADR 0025](../adr/0025-network-access-goes-through-host-narrowed-capabilities.md), [ADR 0026](../adr/0026-name-resolution-is-an-oska-stub-resolver-and-windows-asks-iphlpapi-for-its-servers.md).
- Trust flag on text (`Untrusted<String>`); `E0300` when untrusted text reaches a structural position (query, command, path, host, HTML). [ADR 0006](../adr/0006-trust-is-a-flag-on-text.md), [untrusted-data guide](../guide/untrusted-data.md).
- `Secret<T>`: cannot be printed, interpolated or compared with `==`; `expose()` is an audit site; constant-time operations on secret integers. [untrusted-data guide](../guide/untrusted-data.md), [CHANGELOG.md](../../CHANGELOG.md) (secret integers).
- Classification (`Public < ... < Restricted`) with sink ceilings and a `Declassify` capability: decided in ADR 0029 ("Consequences" says the three backends need the behaviour); the [what-works table](../guide/what-works-today.md) has no row for it. Inference: decided, not yet running.
- Unused authority is a release-check error; no warning tier. [ADR 0016](../adr/0016-unused-authority-is-a-release-check-error.md).
- Authority baselines and grants: `oskac check --baseline`, `--update-baseline`, `--grant`; exit 3 when authority widens. [cli-reference](../guide/cli-reference.md).
- Budgets for model tokens and calls; `Approval` for human sign-off; `std.mcp` serves a `Toolset` over stdio. [capabilities guide](../guide/capabilities.md), [CHANGELOG.md](../../CHANGELOG.md).

**Contracts**
- `requires`/`ensures` on functions and trait methods, pure-only, checked at run time in every build including `--release`; panics `P0006`/`P0007`. [design.md "Contracts"](../design.md).
- `old(expr)` is planned (#92); static proof by SMT is "later". [design.md "Contracts"](../design.md).

**Concurrency**
- `scope`/`spawn`/`join`, no `async`/`await`; tasks currently run one at a time in spawn order; channels and `select` need `Sched` and are not built. [design.md "Concurrency", "Concurrency in v0"](../design.md).
- TLA+ models of scopes, shared counts and channels are model-checked before the build. [ADR 0019](../adr/0019-concurrency-is-model-checked-in-tla-before-it-is-built.md), [formal/tla/parallel-tasks.md](../../formal/tla/parallel-tasks.md).
- Lean model of Oska Core as the interpreter's reference. [ADR 0018](../adr/0018-oska-core-in-lean-is-the-reference-for-the-interpreter.md).

**Standard library (`std.*`, in Oska)**
- Ships and runs: `html`, `json`, `mcp`, `dns`, `http` (client GET), `tls` (1.3 client), `x509`, `sha2`, `hmac`, `hkdf`, `ed25519`, `x25519`, `ecdsa`, `p256`, `rsa`, `chacha20poly1305`, `aes128gcm`, `sshsig`, `math`. [crates/oska-check/src/std/](../../crates/oska-check/src/std/), [ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md).
- Check-only: `std.sql`, `std.proc` (`E0371`). [what-works-today](../guide/what-works-today.md).
- No HTTP server (listen is loopback-only), no regex, no date/time beyond `Clock.now_millis()` ([prelude.osk](../../crates/oska-check/src/prelude.osk) line 546-550), no CSV, no compression.
- Embedded typed store with labels: decided ([ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md)); not in the what-works table.

**Backends and builds**
- Native code generated by Oska's own backend with no assembler, linker or LLVM, for Linux and macOS (aarch64, x86_64) and Windows x86_64, cross-built from any host; same program gives the same bytes on every host. [README.md](../../README.md), [ADR 0011](../adr/0011-oska-generates-native-code-itself.md), [ADR 0014](../adr/0014-every-supported-platform-builds-and-runs-natively.md).
- Interpreter is the oracle; a parity gate refuses programs only one backend can run. [ADR 0007](../adr/0007-interpreter-runs-the-checked-program.md), [ADR 0014](../adr/0014-every-supported-platform-builds-and-runs-natively.md).
- Same step limit on every backend. [ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md).
- Stack canary and CFI landing pads; opt-in obfuscation. [ADR 0023](../adr/0023-compiled-programs-get-a-stack-canary-and-cfi-landing-pads.md), [ADR 0024](../adr/0024-oskac-build-obfuscate-is-an-opt-in-native-backend-pass.md).
- No WASM target; ADR 0011 rejected a WASM engine of its own. [ADR 0011](../adr/0011-oska-generates-native-code-itself.md).
- No FFI and no `unsafe`; later plan is WASM component imports, then C FFI, with manifest-declared `unsafe`. [design.md "Unsafe and FFI"](../design.md). `oska-sys` is the only Rust crate with `unsafe`. [ADR 0009](../adr/0009-oska-sys-is-the-only-crate-with-unsafe.md).

**Tooling**
- `oskac` commands: `lex`, `parse`, `check`, `run`, `test`, `build`, `release`, `fix`, `explain`, `doc`, `new`, `hook claude`, `cache`, `self`. No `fmt`, `lsp`, `audit`, `bench`, `repl`. [cli-reference](../guide/cli-reference.md) help block. (Audit sites are listed by `check`; docs that say `oskac audit` refer to that.)
- Diagnostics: stable codes, byte and line spans, `fix` with `machine`/`maybe` applicability, `--format=json`, panic frames. [cli-reference "Diagnostics"](../guide/cli-reference.md).
- AST export as JSON. [docs/ast.md](../ast.md).
- Tests: `test` blocks, `--filter`, snapshots (`--update`), coverage counted on every backend. [testing guide](../guide/testing.md), [ADR 0030](../adr/0030-coverage-is-counted-on-every-backend-from-one-table-of-lines.md).
- Docs: `oskac doc` offline, mirrored as `/api/` on the site. [cli-reference "oskac doc"](../guide/cli-reference.md).
- Agent integration: Claude Code post-edit and stop hooks, plugin skill, `oskac new` writes AGENTS.md and CLAUDE.md, an eval harness with 14 tasks across SQL injection, command injection, path traversal, SSRF, XSS and secret logging. [cli-reference "oskac hook"](../guide/cli-reference.md), `plugins/oska/`, `eval/tasks/`, [design.md "Evaluation"](../design.md).
- Language server: defined in the glossary, not in the CLI. [GLOSSARY.md](../../GLOSSARY.md) "Language server"; [oska-replacing-rust](2026-11-oska-replacing-rust.md) says #275 was `needs-triage` on 2026-11-17.
- Formatter: promised ("deterministic, with a single canonical style") but absent. [design.md "Toolchain"](../design.md); the language tour says "No formatter or package manager" ([language-tour.md](../guide/language-tour.md) line 424).
- Debugger, profiler, REPL: none; panics carry frames. [debugging guide](../guide/debugging.md).

**Packages and supply chain**
- Today: single package, modules, `pub(pkg)`; `[dependencies]` is `E0403`. [packages guide](../guide/packages.md) lines 5, 41, 123.
- Decided: git-URL packages, minimal version selection, lockfile with commit and SHA-256 and computed authority, no build scripts or install hooks, tokens as `Secret`. [ADR 0010](../adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md). Not built.
- Releases: five targets, `SHA256SUMS` signed with an SSH key, GitHub build attestation. [threat-model "The supply chain"](../guide/threat-model.md), [releasing guide](../guide/releasing.md).

## 2. Reference languages: what the primary sources say

Only claims I could trace to a fetched page are listed; the rest are marked.

- **Deno:** permissions off by default (`--allow-read`, `-write`, `-net`, `-env`, `-run`, `-ffi`), but "All code executing on the same thread shares the same privilege level", so no per-module least authority. [Deno security docs](https://docs.deno.com/runtime/fundamentals/security/).
- **Pony:** object capabilities, unforgeable references, no globals; the page calls that "necessary, but not sufficient" (the file system is still ambient) and says C-FFI can break the guarantee; concurrency uses actors plus reference capabilities. [Pony tutorial](https://tutorial.ponylang.io/object-capabilities/object-capabilities.html).
- **Koka:** infers and tracks effects in every function type; effect handlers; a function with no effect is total. [Koka book](https://koka-lang.github.io/koka/doc/book.html).
- **OCaml 5:** effect handlers do not provide effect safety; an unhandled effect raises `Effect.Unhandled` at run time. [OCaml manual](https://ocaml.org/manual/5.3/effects.html).
- **Dafny:** pre/postconditions, frame specs and termination metrics checked by a verifier built on Boogie and Z3; specs are erased in the executable; compiles to C#/.NET, Java, JavaScript, Go and C++. [Dafny reference](https://dafny.org/latest/DafnyRef/DafnyRef). I read the first 100,000 of 115,332 characters.
- **Ada SPARK:** the user guide states the goal of "flow analysis and formal verification of an implementation against a specification", and mixing proof with tests. It did not show Global/Depends in the part fetched. [SPARK guide](https://docs.adacore.com/spark2014-docs/html/ug/en/introduction.html). Eiffel was not fetched; its contracts are not in the matrix beyond "runtime" (background).
- **WASM component model:** a component interacts with the outside "only by calling its imports and having its exports called"; WIT interfaces and a canonical ABI give cross-language calls. WASI was not named on the fetched page. [Component model](https://component-model.bytecodealliance.org/design/why-component-model.html).
- **Unison:** definitions identified by hash of the syntax tree; no diamond dependency problem; abilities (effects) not explained on the page read. [Unison](https://www.unison-lang.org/docs/the-big-idea/).
- **Erlang/OTP:** supervisors and workers in a tree; behaviours `gen_server`, `gen_statem`, `gen_event`, `supervisor`. "Let it crash" and isolation not stated on the page. [Erlang design principles](https://www.erlang.org/doc/system/design_principles.html).
- **Rust:** `Cargo.lock` locks versions and makes builds reproducible; `--locked`/`--frozen` refuse to change it. [Cargo resolver](https://doc.rust-lang.org/cargo/reference/resolver.html).
- **Go:** minimal version selection is deterministic and "not stored in a lock file"; `-mod=readonly` is the default since Go 1.16; `go mod vendor`. The `go.sum` and checksum-database text was beyond the first 100,000 of 126,963 characters read. [Go modules reference](https://go.dev/ref/mod).
- **Zig:** explicit allocators, comptime generics, error unions, safety-checked illegal behaviour, C interop, WebAssembly (freestanding and WASI) and built-in `test` blocks. [Zig docs](https://ziglang.org/documentation/master/).
- **Python:** standard library has `json`, `sqlite3`, `hashlib`, `hmac`, `ssl`, `re`, `datetime`, `http.server`, `subprocess`, `pathlib`, `asyncio`, `unittest`, `pdb`, `venv`; profilers under `profiling`/`pstats`. [Python library index](https://docs.python.org/3/library/index.html).
- **TypeScript:** generics are first-class on the fetched page; union types, narrowing and unsound erasure are (background): that page did not say so. [TypeScript handbook](https://www.typescriptlang.org/docs/handbook/2/types-from-types.html).
- **Swift:** the book page needed JavaScript, so the structured-concurrency, actor and `Sendable` cells are (background). [Swift concurrency chapter](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/concurrency/).
- **Kotlin:** the coroutines guide says `async`/`await` are not keywords or stdlib, and builds on `kotlinx.coroutines`; platforms and structured concurrency cells are (background). [Kotlin coroutines](https://kotlinlang.org/docs/coroutines-guide.html).
- **Java:** no Java source was fetched (budget); Java cells are (background) and kept coarse.

## 3. Feature matrix

Key: Y = yes, in the language or its standard distribution; P = partial; N = no; B = (background, not verified from a fetched page); ? = not checked. Oska column is from section 1 (T = type-checks only).

| Feature | Oska | Rust | Go | Python | TS | Zig | Swift | Java/Kotlin | Deno | Pony/E | Koka/OCaml5 | Dafny/SPARK | WASM/WASI | Erlang | Unison |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Generics | Y | B | B | B | Y | Y | B | B | Y(TS) | B | B | B | N | N | B |
| Traits/interfaces | Y (static only) | B | B | B | B | N | B | B | B | B | B | B | WIT | behaviours | B |
| Sum types + exhaustive match | Y | B | N | B | B | Y (errors, enums) | B | B | B | B | B | B | N | B | B |
| Memory safety by default | Y (RC, no unsafe) | Y safe subset | B | B | B | P (checked in safe modes) | B | B | B | Y | B | B | Y (sandbox) | Y | B |
| Errors as values | Y | B | B | N | N | Y | P | N | N | B | Y (effects) | B | N | P | B |
| Async / parallel | P (scopes, sequential) | B | B | Y (asyncio) | B | B | Y | Y (coroutines lib) | B | Y (actors) | Y (handlers) | N | N | Y | B |
| Structured concurrency | Y (scopes) | N | N | N | N | N | Y (B) | P (B) | N | N | P | N | N | Y (supervision) | N |
| Effects in signatures | Y (capabilities) | N | N | N | N | N | N | N | N | P | Y Koka / N OCaml 5 | P (SPARK flow) | Y (imports) | N | Y (abilities) |
| Package manager | N (decided) | Y | Y | Y (pip, venv) | B | Y (B) | B | B | B | B | B | B | B | B | content-addressed |
| Lockfile / integrity | N (decided) | Y | go.sum (B) | P | B | B | B | B | B | B | B | B | B | B | hash IDs |
| Reproducible builds | Y (same bytes any host) | P (B) | B | N | N | B | B | B | N | B | B | B | B | N | Y (hashes) |
| FFI | N | Y | B | Y | N | Y (C) | Y | Y | Y (`--allow-ffi`) | Y (breaks caps) | B | B | imports | B | B |
| Native target | Y (5) | Y | Y | N | N | Y | Y | N (VM) | N | Y | B | via C#/Java/Go/C++ | N | N | N |
| WASM target | N | B | B | N | N | Y | B | B | n/a | N | B | N | Y | N | N |
| Formatter | N | B | B | N | N | B | N | N | B | N | N | N | n/a | N | N |
| LSP | N (#275 triage) | B | B | B | Y (B) | B | B | B | B | N | N | Y (B) | n/a | N | N |
| Test runner | Y | B | B | Y | N | Y (blocks) | B | B | B | N | N | N | N | N | N |
| Debugger | N | B | B | Y (pdb) | N | B | B | B | N | N | N | N | N | N | N |
| Profiler | N | B | B | Y (profilers) | N | N | N | B | N | N | N | N | N | N | N |
| REPL | N | N | N | Y | N | N | N | N | N | N | N | N | N | N | N |
| Doc generator | Y (`doc`) | B | B | B | N | N | N | N | N | N | N | N | N | N | N |
| Stdlib: HTTP server | N (loopback listen only) | N | B | Y (`http.server`) | B | B | B | B | B | B | B | B | N | B | B |
| Stdlib: JSON | Y | N | B | Y | Y | N | B | B | B | N | N | N | N | N | B |
| Stdlib: SQL | T (check only) | N | B | Y (sqlite3) | N | N | N | B | N | N | N | N | N | N | N |
| Stdlib: crypto | Y (hash, sign, AEAD, TLS client) | N | B | Y (`hashlib`, `hmac`, `ssl`) | N | B | B | B | B | N | N | N | N | B | B |
| Stdlib: time | P (`now_millis` only) | N | B | Y (`datetime`) | B | B | B | B | B | B | B | B | WASI | B | B |
| Stdlib: regex | N | N | B | Y (`re`) | B | N | B | B | B | N | N | N | N | B | B |
| Stdlib: fs, process | fs Y; process T | N | B | Y | N | B | B | B | gated | B | B | B | via WASI | B | B |
| Sandboxing / permissions | Y (per function, by type) | N | N | N | N | N | N | N | Y (per thread) | Y (per object) | N | N | Y (per import) | N | P |
| Taint / info flow | Y (trust flag); classification decided | N | N | N | N | N | N | N | N | N | N | P (SPARK flow, B) | N | N | N |
| Contracts | Y (runtime) | N | N | N | N | N | N | N | N | N | N | Y (static) | N | N | N |
| Static verification | N | N | N | N | N | N | N | N | N | N | N | Y | N | N | N |
| Structured output for tools | Y (JSON diagnostics, AST, fixes) | B | B | N | N | N | N | N | N | N | N | N | N | N | N |

Rows I filled with "N" for a language mean "not part of the language or its standard distribution as far as I know"; I did not verify most "N" cells against pages. Treat unverified "N" and "B" cells as hypotheses. Inference: the matrix is reliable for the Oska column and for the security and effects rows (verified), and indicative elsewhere.

## 4. Where Oska stands

Inference, from sections 1 to 3:

- **Ahead:** per-function (not per-thread) authority by type, versus Deno's per-thread flags ([Deno docs](https://docs.deno.com/runtime/fundamentals/security/)); a flow-checked trust flag no reference language has; unused-authority and baseline diffs as release gates; one pinned behaviour across five targets; structured diagnostics with machine fixes.
- **Level:** sum types, generics, traits, a test runner, an offline doc generator, errors as values, a TLS and crypto stack.
- **Behind (breadth):** dependencies, formatter, language server, regex, time, set, SQL and process at run time, server, parallelism, FFI, WASM.
- **Behind (assurance):** contracts run only at run time; Dafny and SPARK prove them statically ([Dafny](https://dafny.org/latest/DafnyRef/DafnyRef), [SPARK](https://docs.adacore.com/spark2014-docs/html/ug/en/introduction.html)).
- **Weak by Pony's own measure:** the Pony tutorial warns that removing globals is "not sufficient" and that FFI can break the guarantee ([Pony](https://tutorial.ponylang.io/object-capabilities/object-capabilities.html)). Oska's design.md already requires manifest-declared FFI; Inference: keep FFI later and gated.

## 5. Ranked missing features

Size: S under a week of agent work, M a few weeks, L a milestone (guesses; the 2026-11-17 note measured throughput, see [oska-replacing-rust](2026-11-oska-replacing-rust.md)). "Tracked" means named in a repo document, not an issue lookup.

| # | Feature | Why it matters | Size | Tracked? |
|---|---|---|---|---|
| 1 | Run `std.sql` and `std.proc` (a real engine and real spawn) | The README's headline claim (injection-proof) is only checked, never run; 4 of the 14 eval task classes (SQL, command) cannot run for real. | M | Partly: signatures done, `E0371`; [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md) and [data-stores note](2026-11-ai-first-data-stores.md) cover a store; `Spawn` refused `E0370` |
| 2 | `oskac fmt` and `oskac lsp` | One canonical style is promised in design.md; agents lose time on diff noise and on slow check loops; LSP gives type and authority on hover. | M | Promised in [design.md](../design.md); glossary defines the server; #275 per [oska-replacing-rust](2026-11-oska-replacing-rust.md) (stale, 2026-11-17); CHANGELOG mentions fmt and #662 |
| 3 | Dependencies, lockfile, authority approval | No third-party code at all today; decided in ADR 0010. | L | Decided, [ADR 0010](../adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md); `E0403` today |
| 4 | Core data library: `Set`, regex, date/time, CSV, map literal | Every comparable language ships these; scripts and CLIs hit them first. Python's list shows `re`, `datetime`, `json`, `sqlite3` as table stakes ([Python](https://docs.python.org/3/library/index.html)). | M each, S for Set | [math note](2026-11-math-and-data-science.md) covers `std.csv`, Rng, stats; Set, regex, time not found in ADRs; map literal #591 per CHANGELOG |
| 5 | Static contract proving, `old()` | Gap against Dafny/SPARK; "check, don't trust" for agent code. | L | `old()` is #92 and SMT "later" in [design.md](../design.md); gated on eval data |
| 6 | Parallel tasks and `Sched` channels | `scope` runs tasks one at a time; no speed-up. | L | Yes: [ADR 0019](../adr/0019-concurrency-is-model-checked-in-tla-before-it-is-built.md), TLA+ models in `formal/tla/` |
| 7 | HTTP server (and `std.acme`) | Services need it; loopback-only listen today. | L | Yes: [web-services note](2026-11-ai-first-web-services.md), [ACME note](2026-11-lets-encrypt-acme.md) |
| 8 | Classification flag running | A decided ADR with no row in the what-works table. | M | Yes: [ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md), [data-classification note](2026-11-data-classification.md) |
| 9 | WASM target and component imports | The only sanctioned FFI route per design.md; also a sandbox for untrusted code. | L | [design.md](../design.md); ADR 0011 rejects an own engine; [code-mode note](2026-11-code-mode.md) |
| 10 | Debugger, profiler, REPL | Present in Python; agents mostly use tests and traces. | M each | Not found. Debugger and REPL mentioned only in the Rust-replacement note (as gaps) |
| 11 | Associated types, `dyn` | Needed for iterators and plugin-like APIs; deliberately excluded in v0. | M | Excluded in [design.md](../design.md) |
| 12 | C FFI, `unsafe` | General replacement of Rust or Go; contradicts the default posture. | L | Later, gated: [design.md "Unsafe and FFI"](../design.md) |

Inference on the ordering: items 1 to 3 remove "cannot finish the task" blockers; 4 is cheap and wide; 5 matters for the AI-first claim but needs eval evidence first, as design.md's own gate says ("contested decisions are not finalized without benchmark data").

## 6. Top items, made AI-first and secure-by-default

All suggestions are Inference.

**1. Run `std.sql` and `std.proc`**
- AI-first: parameterised queries only (no string-built SQL in the type signature), so the generate-compile-fix loop needs one call shape; errors as stable codes with `fix`; deterministic in-memory test doubles for `test` blocks (design.md already plans these for the harness, [design.md "Evaluation"](../design.md)); results as typed rows, not strings.
- Secure: a `Sql` capability narrowed to one database and a table set, as `HostConnect` narrows a host ([ADR 0025](../adr/0025-network-access-goes-through-host-narrowed-capabilities.md)); `Spawn` narrowed to a fixed program path and a fixed argument shape; no shell; untrusted values only as bound parameters and arguments (`E0300` otherwise). `Spawn` off unless `main` names it. Output of a process is untrusted text.
- Eval: re-run the SQL, command-injection and SSRF tasks in `eval/tasks/` with real engines.

**2. `oskac fmt` and `oskac lsp`**
- AI-first: formatting that is a pure function of the AST (one output for one tree, using the exported AST in [ast.md](../ast.md)), idempotent, with `--check` and `--format=json` giving edits; the language server returns the same diagnostics, fixes and authority report as `check --format=json`, and adds a hover with a function's authority and contract. Token-efficient: a "signature and authority only" outline query for large files.
- Secure: the server is read-only and runs the checker only; it never executes a program or opens a dependency's build step (ADR 0010 has no build scripts, so there is nothing to run). It reads sources through a `Dir` capability for the workspace.
- Eval: how many fix iterations an agent needs with and without LSP hover on the existing eval tasks.

**3. Dependencies with lockfile and authority approval**
- AI-first: `oskac add <url>` that edits the manifest and prints the dependency's authority report and its `pub` API as JSON, so an agent decides from a small surface; MVS is deterministic without a SAT solver, which keeps resolution reproducible ([ADR 0010](../adr/0010-packages-are-git-urls-resolved-by-minimal-version-selection.md); Go's MVS is likewise deterministic and needs no lock file, [Go modules](https://go.dev/ref/mod)).
- Secure: the lockfile records commit, SHA-256 of a canonical file listing and computed authority, per ADR 0010; a widening of a dependency's authority is a reviewed diff using the existing baseline gate; no build scripts; tokens as `Secret`. Compare Cargo's `--locked`, which refuses lock changes ([Cargo](https://doc.rust-lang.org/cargo/reference/resolver.html)) and Unison's hash identity ([Unison](https://www.unison-lang.org/docs/the-big-idea/)): Inference: hash the file listing, as ADR 0010 does, and offer `--locked` as the CI default.
- Eval: "add a dependency that requests `Net`" must fail without an approval commit.

**4. Core data library (`Set`, regex, time, CSV)**
- AI-first: one obvious name per operation, methods on the type as `List` has them; `Set` follows `Map`'s insertion-ordered, unseeded design ([ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md)) so output is deterministic for diffing; regex as a linear-time engine with a pinned grammar, errors with byte offsets.
- Secure: regex without backtracking (no ReDoS) and with a size limit, as `std.json` runs "every limit on" ([json-parser note](2026-11-json-parser.md)); a match on untrusted text keeps the trust flag on captures; time as pure functions on an `Int` from `Clock`, with no ambient "now" (already true: `Clock` is a capability).

**5. Static contract proving**
- AI-first: the checker reports per contract "proved", "runtime-checked" or "counterexample", as JSON with the counterexample values, so an agent can repair against a concrete failing input; design.md already promises the proved/runtime report.
- Secure: proof is advisory and never removes a run-time check without an explicit flag, since a solver bug would otherwise open a hole (Dafny erases specs from the executable, [Dafny](https://dafny.org/latest/DafnyRef/DafnyRef); Oska keeps them in `--release`, [design.md](../design.md)). Inference: keep Oska's choice.

Items 6 to 12 in brief:
- Parallelism: deterministic `par_map` needs no capability and `Sched` is the only source of nondeterminism ([design.md "Concurrency"](../design.md)); the TLA+ models gate the build ([ADR 0019](../adr/0019-concurrency-is-model-checked-in-tla-before-it-is-built.md)). Erlang supervisors are the model for restarts ([Erlang](https://www.erlang.org/doc/system/design_principles.html)); Inference: add supervision only if services arrive.
- WASM: import-only components match capabilities one to one ([Component model](https://component-model.bytecodealliance.org/design/why-component-model.html)); each import would map to a capability parameter, and the authority report would list it.
- FFI last, per Pony's caution ([Pony](https://tutorial.ponylang.io/object-capabilities/object-capabilities.html)).

## 7. Recommended top-5 order, with dependencies

Inference throughout.

1. **Run `std.sql` and `std.proc`.** No dependency on the others. Unblocks the headline security claim and the eval tasks. `std.proc` needs the native `Spawn` runtime on five platforms (ADR 0013: system calls only in `std.rt`, [ADR 0013](../adr/0013-system-calls-only-in-std-rt.md)). The SQL engine can be the store of [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md) or a small subset; that choice is open.
2. **`oskac fmt`, then `oskac lsp`.** Depends on the AST export ([ast.md](../ast.md)); `fmt` first (S to M), since an agent diff and a lint hook gain at once; the server reuses the checker, so it follows the stable JSON diagnostics. Can run in parallel with 1.
3. **Dependencies and lockfile.** Depends on 2 only loosely (a formatter helps manifest edits); depends on the HTTPS GET client and git fetch, which exist in part ([ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md)), and on SHA-256 (shipped). Needs the authority baseline format to carry per-dependency entries.
4. **Core data library.** `Set` first (S, same design as `Map`), then date/time and regex. Depends on nothing; place it where a gap is hit, or in parallel with 3. Packages from 3 would let part of it live outside `std`, so do not fill this list ahead of 3 beyond Set and time.
5. **Static contract proving with `old()`.** Depends on `old()` (#92), on stable contract syntax, and on eval data showing agents benefit; design.md makes that a gate. Last of the five because it is the only one without a blocker an agent hits today.

Not in the top five, on purpose: parallelism (large, model-checked, no one is blocked by sequential tasks yet), a server (needs 1 and 4 first), WASM and FFI (large; against the grain until 3 exists).

## Open questions

- Whether #275, `oskac fmt` and the `Set` type have issues today: not checked (no GitHub API by instruction). The tracked column rests on repo documents, and the Rust-replacement note's tracker state is from 2026-11-17.
- Whether classification (ADR 0029) and the store (ADR 0040) run: the what-works table has no row for either; I did not run the toolchain.
- Java, Eiffel, E, WASI proper and OCaml's ecosystem were not read from primary pages; many "N" and "B" cells in section 3 are unchecked.
- The Go checksum-database text, Dafny's last 15,332 characters and the Swift book were not read.

## Sources

Repo (read 2026-11-28):
- [README.md](../../README.md), [GLOSSARY.md](../../GLOSSARY.md), [CHANGELOG.md](../../CHANGELOG.md), [docs/design.md](../design.md), [docs/ast.md](../ast.md)
- [docs/guide/](../guide/what-works-today.md): what-works-today, capabilities, untrusted-data, packages, cli-reference, language-tour, threat-model, testing, debugging, bytes, maps, floats
- ADRs 0001 to 0030, 0034, 0040 under [docs/adr/](../adr/)
- [crates/oska-check/src/prelude.osk](../../crates/oska-check/src/prelude.osk), [crates/oska-check/src/std/](../../crates/oska-check/src/std/), [formal/tla/parallel-tasks.md](../../formal/tla/parallel-tasks.md), `eval/tasks/`, `plugins/oska/`
- Other research notes: [ai-first-secure-language](2026-11-ai-first-secure-language.md), [oska-replacing-rust](2026-11-oska-replacing-rust.md), [index](index.md) (headlines), [math-and-data-science](2026-11-math-and-data-science.md), [ai-first-data-stores](2026-11-ai-first-data-stores.md), [ai-first-web-services](2026-11-ai-first-web-services.md), [data-classification](2026-11-data-classification.md), [json-parser](2026-11-json-parser.md), [code-mode](2026-11-code-mode.md), [lets-encrypt-acme](2026-11-lets-encrypt-acme.md)

External (16 fetched, 2026-11-28):
1. https://docs.deno.com/runtime/fundamentals/security/
2. https://tutorial.ponylang.io/object-capabilities/object-capabilities.html
3. https://koka-lang.github.io/koka/doc/book.html
4. https://ocaml.org/manual/5.3/effects.html
5. https://dafny.org/latest/DafnyRef/DafnyRef
6. https://docs.adacore.com/spark2014-docs/html/ug/en/introduction.html
7. https://go.dev/ref/mod
8. https://component-model.bytecodealliance.org/design/why-component-model.html
9. https://www.unison-lang.org/docs/the-big-idea/
10. https://www.erlang.org/doc/system/design_principles.html
11. https://doc.rust-lang.org/cargo/reference/resolver.html
12. https://ziglang.org/documentation/master/
13. https://docs.swift.org/swift-book/documentation/the-swift-programming-language/concurrency/ (page needed JavaScript; not quoted)
14. https://kotlinlang.org/docs/coroutines-guide.html
15. https://www.typescriptlang.org/docs/handbook/2/types-from-types.html
16. https://docs.python.org/3/library/index.html
