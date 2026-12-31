# What works today

Oska is pre-alpha, and not everything that checks runs yet. This page lists each feature and says whether `oskac check` accepts it, whether it runs, and where. Read it before you write code that has to run: a program can pass `oskac check` and still be refused by `oskac run`.

The columns:

- **Checks:** `oskac check` accepts a program that uses the feature.
- **Interpreter:** `oskac run --interpret` runs it. The interpreter runs on every host: Linux, macOS and Windows.
- **Native:** `oskac build` compiles it to an executable for Linux or macOS, on aarch64 or x86_64, or for x86_64 Windows (`--target`), from any host. On every supported platform, `oskac run` and `oskac test` compile natively too, and refuse what the native backend cannot compile yet (`E0390`). See [platform support](cli-reference.md#platform-support).
- **Platforms:** where a program that uses the feature runs today.

A **No** names the code `oskac` refuses the program with, before any of it runs. `E0370` and `E0371` mean the feature has no runtime yet, and `E0390` that the native backend cannot compile it yet. `oskac explain <code>` says more.

| Feature | Checks | Interpreter | Native | Platforms |
| --- | --- | --- | --- | --- |
| Core language: structs, enums, `match`, generics, closures, lists | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Traits and `impl` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Contracts: `requires` and `ensures` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Packages: `oska.toml` and `use pkg.…` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Dependencies: `[dependencies]`, `use <alias>.x`, `oska.lock`, `--locked`, `oskac audit` (offline only: from the package cache, no fetching from git) | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `test` blocks and `oskac test` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Stdout`, `Stderr` and `Args` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Env` and `Secret` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Clock` and `Random` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Budget` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Files: `Fs`, `FsRead`, `FsWrite`, and the directory and file capabilities | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Structured concurrency: `scope`, `spawn` and `join` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| Parallel tasks that capture no capability, and `par_map` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Approval` and `Approver` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Untrusted` text and `assume_trusted` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.html` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.json` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Map<K, V>` and `Entry<K, V>`, an insertion-ordered table | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Set<T>`, an insertion-ordered set | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `Deque<T>`, a line open at both ends | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `SortedMap<K, V>` and `SortedSet<T>`, collections in ascending key order | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.regex`, linear-time regular expressions | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.time`: instants, dates, time zones and RFC 3339 | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.mcp`: `Toolset`, `ToolSpec` and `ToolResult` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.mcp`: `serve` and `handle`, an MCP server over standard input and output | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |
| `std.sql` | Yes | No (`E0371`) | No (`E0371`) | None yet: checks only |
| `std.proc` and `Spawn` | Yes | No (`E0371`) | No (`E0371`) | None yet: checks only |
| `std.llm` | Yes | No (`E0371`) | No (`E0371`) | None yet: checks only |
| `Net`, `NetConnect` and `NetListen` | Yes | Yes | Yes | Every host; native on Linux, macOS and Windows |

`std.sql`, `std.proc` and `std.llm` check but do not run. Their signatures are complete, so `oskac check` enforces their rules today: untrusted text cannot reach a query or a command. A program that uses them is refused by `oskac run`, `oskac test` and `oskac build`. Plan around them: keep that code behind a function you can test without it, or wait for a release that runs it.

Parallel tasks and `par_map` run everywhere and give the same result. The interpreter runs them on worker threads. A native program runs them one at a time, in spawn order, except, on `main` (not yet in a release), on Linux x86-64 under `oskac run --workers=<n>` with a count above 1 ([run limits and workers](cli-reference.md#oskac-run)). Native parallel tasks on the other targets are Not built yet.

The network runs on both backends. A program connects through a host capability (`net.restrict_to(host, port).connect()`) and listens on the loopback address only; plain `test` blocks reach no network, and `t.net` fails every connect with one stable error. Both backends word every failure the same. A host is an IPv4 or IPv6 address or a DNS name, which both backends resolve with `std.dns`. `t.net_attempts()` runs on the interpreter only.

Within a feature that runs, a few constructs do not yet: the interpreter refuses them with `E0380`, and the native backend refuses them with `E0390`, an error on every platform, which `--interpret` works around. The [runtime notes](../runtime.md#native-builds) list what the native backend compiles, and [troubleshooting](troubleshooting.md) lists the known gaps.

The `wasm32` target is not a row of the table, because it is not a supported platform and `oskac run` has no such target. `oskac build --target wasm32` writes a WebAssembly module for WASI 0.1, never as part of `--target all`. What it runs and what it refuses, from [the guide](wasm32.md):

- Runs: `Stdout`, `Stderr`, `Stdin`, `Args`, `Env` and `Secret`, `Clock`, `Random`, and files and directories on the directories the host pre-opened. `scope`, `spawn` and `join` run one task at a time, in spawn order.
- Refused with `E0437`, under every flag: `HostConnect`, `NetConnect`, `Net`, `NetListen`, `LoopbackListen`, `Spawn` and `Sched` (channels and `select`), and with them the TLS client and `std.http`, when `main` can reach them.
- Refused with `E0438` unless you pass `--allow-variable-time`: an operation on a secret integer, because the constant-time guarantee is not promised on this target.
- Limits: the call depth limit (`P0021`) needs an engine stack that holds 50,000 nested calls. Linear memory stops at the engine's limit or 4 GiB, and `oskac build` takes no step or memory limit flag.
- Differences from the native targets, for files: see [accepted differences](wasm32.md#accepted-differences).
- Later spec: WASI 0.2, sockets, component imports, threads, SIMD and garbage collection.

`cargo test` holds this table to the toolchain: a small program for each row must check, run and build exactly as the row says.
