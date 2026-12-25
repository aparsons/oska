# Oska

**An AI-first, secure-by-default programming language.**

**Install, docs and guides:** [oskalang.dev](https://oskalang.dev), and the [install guide](docs/guide/install.md) for the one-line installer.

**Support Oska:** [help build it on GoFundMe](https://www.gofundme.com/f/help-build-oska-a-safer-programming-language-for-ai), or see [Support Oska](docs/support.md). Giving is optional.

> Status: pre-alpha. Nothing here is stable; the language design is being worked out in [`docs/design.md`](docs/design.md), with key decisions recorded in [`docs/adr/`](docs/adr/).

## Why Oska?

Most code is increasingly written, reviewed, and refactored with the help of AI. Oska is designed for that world:

- **Secure by default.** No ambient authority: a function can only touch the filesystem, network, environment, or clock if it is explicitly handed a capability to do so. Memory safety, no nulls, no implicit conversions, and checked arithmetic are the baseline, not opt-ins.
- **AI-first.** The syntax is familiar, regular, and unambiguous, so it is easy for models to generate and for humans to verify. A function's capability parameters are its effects. Its `requires`/`ensures` contracts are part of the signature. A reviewer, human or model, can tell what a function *can* do without reading its body. There are no macros and no hidden control flow. Compiler diagnostics are available as structured JSON with suggested fixes.
- **Injection-proof by construction.** Untrusted input is tracked by type. The checker refuses untrusted text where it would change what a query, a page, a command or a path means: in `std.sql`, `std.html` and `std.proc`, and in filesystem and network capabilities. `std.html`, `std.json` and `std.mcp` run today, and every string `std.json` reads is untrusted; `std.sql`, `std.proc` and `std.llm` check but do not run yet. See [what works today](docs/guide/what-works-today.md).
- **Auditable.** Every capability a program uses is declared at its entry point, so "what can this program do?" has a short, checkable answer.

## A taste

```oska
// examples/hello.osk
fn main(io: Stdout) -> Result<(), IoError> {
    io.println("Hello from Oska!")
}
```

`main` only receives the capabilities it asks for. This program can write to stdout and nothing else.

## Running it

```sh
oskac check hello.osk       # type-check and print each function's authority
oskac run hello.osk         # check, then run
oskac test hello.osk        # run the file's test blocks
oskac build hello.osk       # compile to a native executable, ./hello
oskac build hello.osk --target macos-aarch64  # or for another platform (--target all: every one)
```

`oskac build` works on every host, for `--target linux-aarch64`, `linux-x86_64`, `macos-aarch64`, `macos-x86_64` or `windows-x86_64` from any of them: it writes the machine code and the executable itself, with no assembler or linker, and the same program gives the same bytes on every host. A Linux executable is static; a macOS one calls the system through `libSystem` and is ad-hoc signed ([signing for macOS](docs/guide/macos-signing.md)); a Windows one imports only from `kernel32.dll`, `ntdll.dll`, `bcryptprimitives.dll`, `iphlpapi.dll` and `ws2_32.dll`. On all five platforms `oskac run` and `oskac test` compile the program natively and run it, and `--interpret` selects the interpreter. A program the native backend cannot compile yet is an error on every platform (the parity gate). Both backends print the same output, reports and exit codes. `oskac release` builds for all five and signs the checksums with your SSH key ([releasing an application](docs/guide/releasing.md)). See [platform support](docs/guide/cli-reference.md#platform-support).

## A package

A program can be one file, or a package of modules:

```text
shopping/
  oska.toml          # [package] name = "shopping", version = "0.1.0"
  src/
    main.osk         # the entry module: use pkg.receipt
    receipt.osk      # pub(pkg) fn line(...)
    pricing/
      tax.osk        # use pkg.pricing.tax
```

Run `oskac check`, `oskac run` and `oskac test` in the package directory. Items are private to their module unless marked `pub(pkg)` or `pub`. See [packages and modules](docs/guide/packages.md) and [`examples/shopping`](examples/shopping).

## Repository layout

| Path | Contents |
|---|---|
| `crates/oskac` | The `oskac` compiler CLI |
| `crates/oska-syntax` | Lexer, parser, AST and formatter |
| `crates/oska-check` | Type checker and authority report (`oskac check`) |
| `crates/oska-run` | Interpreter (`oskac run --interpret`, and `oskac run` on hosts with no native backend) and its test runner |
| `crates/oska-native` | Native backend for Linux and macOS (aarch64 and x86_64) and Windows (x86_64): `oskac build`, and `oskac run` and `oskac test` on those hosts, with the runtime `std.rt` in Oska |
| `crates/oska-sys` | The only crate with `unsafe`: the interpreter's confined filesystem calls |
| `crates/oska-eval` | The evaluation harness for AI agents writing Oska; never released |
| `eval/` | The harness's task set ([how a task is written](eval/README.md)) |
| `examples/` | Example `.osk` programs and a multi-module package |
| `.claude-plugin/`, `plugins/oska/` | The Claude Code plugin marketplace entry and the `oska` skill ([the plugin](docs/guide/agent-guide.md#the-claude-code-plugin)) |
| `site/` | The source of oskalang.dev, built by an Oska program, including the API reference at `/api/` |
| `formal/` | Lean and TLA+ models of key properties |
| `docs/guide/` | Task guides: [quickstart](docs/guide/quickstart.md), [language tour](docs/guide/language-tour.md), [CLI reference](docs/guide/cli-reference.md), [agent guide](docs/guide/agent-guide.md), and more |
| `docs/design.md` | Language design notes |
| `docs/adr/` | Architecture decision records |
| `docs/research/` | Background research |
| `CHANGELOG.md` | Every release's notes, newest first |
| `GLOSSARY.md` | Oska's domain vocabulary |

## Building

The compiler is written in Rust (stable toolchain).

```sh
cargo build
cargo run -p oskac -- lex examples/hello.osk
cargo test
```

`scripts/check.sh` runs every check a change must pass, the same ones CI's test job runs. Its `cargo test` step runs in a private temporary directory and fails, naming the paths, if a test leaves anything in it.

## License

Apache-2.0. See [LICENSE](LICENSE).
