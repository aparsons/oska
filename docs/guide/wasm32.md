# Building for WebAssembly: `--target wasm32`

`oskac build --target wasm32` writes a core WebAssembly module from the same program that `oskac run` and the other targets take. A person or a CI job chooses the engine that runs it: `oskac` never runs a module, and `oskac run --target wasm32` does not exist ([ADR 0047](../adr/0047-wasm32-is-an-output-target-with-a-refused-capability-set.md)).

`wasm32` is a **target**, but not a supported platform: no `oskac` is released for it, and it has a **refused set**, capabilities that WebAssembly with WASI 0.1 cannot give. A program that can reach one does not build, under every flag. The rest of this page says what the module does, what is refused and why, and where it differs from the native targets.

Read this first:

- The host interface is **WASI 0.1**, the module `wasi_snapshot_preview1`. WASI 0.2 and the component model are a later spec.
- **Sockets and outbound HTTP, a JavaScript loader, threads, SIMD and garbage collection are not built.** They are also a later spec. WASI 0.1 can only accept a socket the host opened before the program started, so no program can connect or listen.
- **Constant time is not promised.** The engine compiles the module and decides how long an operation takes. A program that computes on a secret integer does not build unless you pass `--allow-variable-time`.
- A WebAssembly host can read the module's memory. A browser host can read all of it.

## Build a module

```oska
fn main(out: Stdout, args: Args) -> Result<(), IoError> {
    let name = args.get(1).unwrap_or("world")
    let total = scope |s| {
        let a = s.spawn(|| name.len())
        let b = s.spawn(|| 100)
        a.join() + b.join()
    }
    out.println("hello, {name}")?
    out.println("{total}")
}
```

The interpreter and every other target print this, and so does the module:

```console cmd=run -- Ada
hello, Ada
103
```

```sh
oskac build hello.osk --target wasm32
```

This writes `hello.wasm`, the file's stem or the package directory's name with `.wasm`, in the current directory; `-o out` names it instead. The module exports `memory` and `_start`. The same program built by the same `oskac` gives the same bytes on every host.

### The import list

The module imports only the WASI 0.1 functions that its code can reach, all from `wasi_snapshot_preview1`, sorted by name. The build prints that list, so you see the module's authority from the build alone, one line for each import:

```text
import wasi_snapshot_preview1.args_get
import wasi_snapshot_preview1.args_sizes_get
import wasi_snapshot_preview1.environ_get
import wasi_snapshot_preview1.environ_sizes_get
import wasi_snapshot_preview1.fd_write
import wasi_snapshot_preview1.proc_exit
```

With `--format=json` the output is one object, `{"output":"hello.wasm","imports":["wasi_snapshot_preview1.args_get",...],"diagnostics":[]}`. A host that grants less than the list names makes the module fail to instantiate. It never runs with a call missing.

Every module imports `args_get`, `args_sizes_get`, `environ_get` and `environ_sizes_get`, whether or not the program reads its arguments, because the runtime reads them when it starts.

### `--target all` leaves it out

`--target all` writes one executable for each supported platform and never includes `wasm32`, so a release build does not change. `oskac release` builds the same set as `--target all`, so it never holds a module either. Ask for `wasm32` by name.

## Run a module

Any engine for WASI 0.1 runs it. CI runs the differential corpus on one pinned, checksum-verified Wasmtime, so Wasmtime is the engine this page is held to; Node.js is the other engine the test suite uses.

With Wasmtime, `--dir` gives the module a pre-opened directory, and what follows the module is its arguments:

```sh
wasmtime run --dir . hello.wasm Ada
```

With Node.js, a short script does the same with `node:wasi`:

```js
import { WASI } from "node:wasi";
import fs from "node:fs";

const wasi = new WASI({
  version: "preview1",
  args: ["hello.wasm", ...process.argv.slice(3)],
  env: process.env,
  preopens: { "/data": "./data" },
  returnOnExit: true,
});
const { instance } = await WebAssembly.instantiate(
  fs.readFileSync(process.argv[2]),
  wasi.getImportObject(),
);
process.exitCode = wasi.start(instance);
```

Run it as `node run.mjs hello.wasm Ada`. Node prints an experimental warning for `node:wasi` unless you pass `--no-warnings`.

## What runs

A program that builds for `wasm32` does what it does on the other targets, with the same bytes of output and the same exit codes ([ADR 0014](../adr/0014-every-supported-platform-builds-and-runs-natively.md)). `oskac` refuses a program that the backend cannot compile yet with `E0390` here as elsewhere, such as a file with no `main` (`oskac build --target wasm32` has nothing to start from).

| What | How it runs |
| --- | --- |
| `Stdout` and `Stderr` | `fd_write` on descriptors 1 and 2. Standard streams are never a terminal. |
| `Stdin` | `fd_read` on descriptor 0, as `Stdin.read_line` and the other reads do. |
| `Args` | `args_get`. `args.get(0)` is the name the engine gives the module, such as the path you ran. |
| `Env` and `Secret` | `environ_get`. A host that passes no environment gives an empty one. |
| `Clock` | `clock_time_get`. |
| `Random` | `random_get`. |
| `Dir` and `File` capabilities, and `Fs`, `FsRead` and `FsWrite` | The directories the host pre-opened before the program started: see [files and directories](#files-and-directories). |
| `scope`, `spawn` and `join` | Tasks run one at a time, in spawn order, because WASI 0.1 has no threads. A program behaves the same, only slower. |
| Exit codes, panics and `IoError` text | As on the other targets: Oska's own exit codes, and the `IoError` text comes from Oska's own table, not from the host. |

### Files and directories

A program reads, writes, lists, renames and removes through `Dir` and `File` capabilities only beneath a directory the host pre-opened. The name the host gave it does not matter: a root such as `fs.restrict_to("/data")` must lie in a pre-opened directory, the longest match wins, and any other directory cannot be reached. Every path is opened one name at a time beneath the pre-opened descriptor. It never goes through a symlink, even on a host that follows one. `..` and absolute paths are refused as on every target ([ADR 0008](../adr/0008-file-access-goes-through-confined-capabilities.md)). The runtime's own confinement is a second layer, not a replacement for the engine's.

Give the module the directory when you run it, or it has none: `--dir <host path>` with Wasmtime, `preopens` with Node.

### Limits

- **Call depth.** A module stops with `P0021` after 50,000 nested calls, as the interpreter does. The engine must have a stack that holds that many calls, or it traps first: raise it with Node's `--stack-size`, or with Wasmtime's `-W max-wasm-stack=<bytes>`.
- **Memory.** Linear memory grows through `memory.grow` and stops at the engine's own limit, or at 4 GiB, the most a 32-bit module can address.
- **Steps and budget.** The backend honours a step limit and a memory limit as the interpreter does (`P0038`, `P0040`, [ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)), but `oskac build` has no flag that sets one: `--max-steps`, `--timeout`, `--max-output` and `--max-memory` belong to `oskac run`. A module that `oskac build` writes has none of them, and you stop it from outside, as you stop any module, with the engine's own limits (fuel, a timeout).

## What is refused

A program that can reach, from `main`, a capability of the refused set does not build. The check follows the calls that `main` can reach, not the modules a program links. So a program that links `std.http` and never calls it builds. A call through a trait counts every implementation of that method, and a closure's body counts where the closure is written. There is no flag that turns the refusal into a warning, and nothing fails at run time because a capability is missing.

The refused set is one table in `oska-check`, which the CLI reference prints and a test holds to the checker: [the `wasm32` refused set](cli-reference.md#the-wasm32-refused-set). It is `HostConnect`, `NetConnect`, `Net`, `NetListen`, `LoopbackListen`, `Spawn` and `Sched`, and with them the TLS client and `std.http`, which need a connect. In short:

| Capability | Why WASI 0.1 cannot give it |
| --- | --- |
| `HostConnect`, `NetConnect` | No call connects. |
| `Net` | Grants connecting and listening, and WASI 0.1 has neither. |
| `NetListen`, `LoopbackListen` | No call listens. A module can only accept a socket the host opened before it started. |
| `Spawn` (`std.proc`) | No call starts a process. |
| `Sched` (channels and `select`) | Needs threads, and WASI 0.1 has none. |

### `E0437`: a refused capability

The error names the capability, the call or parameter that needs it, the function that has it, and a fix. A program whose `dial` opens a connection:

```oska file=app.osk
fn dial(net: Net) -> Result<(), IoError> {
    let narrow = net.connect_only()
    let host = narrow.restrict_to("example.com", 80)
    let c = host.connect()?
    c.close()
    Ok(())
}

fn main(net: Net, io: Stdout) -> Result<(), IoError> {
    dial(net)?
    io.println("done")
}
```

builds and runs on the other targets. Here it is refused once for each capability it needs, in the order of the refused table:

```text
app.osk:10:5: error[E0437]: `--target wasm32` cannot honour the capability `HostConnect`: `dial`, which `main` reaches, needs it through its call `HostConnect.connect`. Opens a connection to a host, and WASI 0.1 has no call to connect. The TLS client and `std.http` need it. Fix: Do the network work in a native build, or hand the module its data on standard input or in a file. (bytes 247..256)
app.osk:10:5: error[E0437]: `--target wasm32` cannot honour the capability `NetConnect`: `dial`, which `main` reaches, needs it through its call `NetConnect.restrict_to`. Opens connections, and WASI 0.1 has no call to connect. Fix: Do the network work in a native build, or hand the module its data on standard input or in a file. (bytes 247..256)
app.osk:9:4: error[E0437]: `--target wasm32` cannot honour the capability `Net`: `main` needs it through its parameter `net`. Grants connecting and listening, and WASI 0.1 has neither. Fix: Do the network work in a native build, or hand the module its data on standard input or in a file. (bytes 191..195)
```

The exit code is 2 and nothing is written. The fix is to do that work in a native build, or to hand the module its data on standard input or in a file. If the checker cannot tell what a program needs, because a function or a type it names is not in the program, it refuses with `E0437` too and says that this is a compiler fault: report it.

### `E0438`: a secret integer

`oskac build --target wasm32` does not promise constant time. The guarantee of [ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md), which the native targets keep, needs `oskac` to see the machine code. Here the engine compiles the module, and its optimizer and its code generator decide how long an operation takes. So a program that can reach, from `main`, an operation on a secret integer (`Secret<U8>`, `Secret<U32>`, `Secret<U64>`, `Secret<Bool>`, or a read out of a `Secret<Bytes>`) is refused with `E0438`, one error for each function.

```oska
fn mix(a: Secret<U32>, b: Secret<U32>) -> Secret<U32> {
    a ^ b
}

fn main(out: Stdout) -> Result<(), IoError> {
    let m = mix(Secret.new(1), Secret.new(2))
    out.println("mixed")
}
```

```text
mix.osk:1:1: error[E0438]: `--target wasm32` does not promise constant time: `mix`, which `main` reaches, computes on a secret integer. The constant-time guarantee of ADR 0012 is not promised on this target, because the engine that runs the module compiles it, and its optimizer and its code generator decide how long an operation takes. Fix: Build for a native platform, or pass `--allow-variable-time` to build anyway, with the guarantee gone. (bytes 0..0)
```

`--allow-variable-time` lifts the refusal. It exists only for `--target wasm32`, and on any other command or target it is a usage error. With it the build succeeds and prints one note per function on standard error, in this text, with `--format=json` too:

```text
note: `mix`, which `main` reaches, computes on a secret integer; the constant-time guarantee is not promised for `--target wasm32` (--allow-variable-time)
```

```sh
oskac build mix.osk --target wasm32 --allow-variable-time
```

The flag changes whether `oskac` builds, never what it writes: the module has the same bytes. The backend's own check (`E0398`) still runs on the code it lowers, so no branch and no address in the module depends on a secret. The types still keep a secret out of text, branches, indexes, division and shifts.

What the flag gives up is the promise about the engine. A secret in linear memory is also visible to the host, whatever the types say; the runtime clears memory as it does elsewhere, and that protection ends at the engine. [Secrets and constant-time code](secrets.md) says what the native targets promise. See [secret integers on `wasm32`](cli-reference.md#secret-integers-on-wasm32).

## Accepted differences

Files on `wasm32` differ from the other targets in four ways, which [ADR 0047](../adr/0047-wasm32-is-an-output-target-with-a-refused-capability-set.md) accepts:

1. A root must lie in a directory the host pre-opened, and no component of its own path is followed if it is a symlink. The other targets follow the ones before the last.
2. A host may follow a symlink though `path_open` says not to (Node's WASI does). The runtime looks at each name without following it first, and the file it opens must be the one it looked at (the same device and inode); a host that honours the flag refuses in the open itself.
3. `DirWrite.with_lock` takes no lock, since WASI 0.1 has none. `DirWrite.sync()` returns `Ok` when the host answers `fd_sync` on a directory with `BADF`, `INVAL` or `NOTSUP`, as Wasmtime does, because no other call flushes a directory.
4. The interpreter's `FakeHost` words a directory asked for through a symlink as "a symlink", where `std.rt` and the interpreter on the real file system say "a symlink or not a directory".

Two more differences are not about files. Tasks run in spawn order, one at a time. A module's speed and its timing are the engine's.

## What is not built

These are a later spec, not a flag you can pass today:

- WASI 0.2 and the component model, and with them component imports and sockets.
- Sockets and outbound HTTP: a module cannot connect or listen, as [the refused set](#what-is-refused) says.
- A JavaScript loader for a browser.
- Threads.
- SIMD.
- Garbage collection.

A program that needs the network or a process runs as a native build, and a module can take its data on standard input or in a file.
