# CLI reference

`oskac` is the Oska compiler and runner. This page is checked against `oskac --help` when the documentation is tested: every command and flag in the help text appears here, and nothing else does.

```help
oskac - the Oska compiler

USAGE:
    oskac lex <file.osk> [--format=json]   Print the tokens in a source file
    oskac lex --tables                     Print the lexer's keyword, operator
                                           and literal tables as JSON
    oskac parse <file.osk> [--format=json] [--recover]
                                           Print the syntax tree of a source
                                           file; --recover also prints the
                                           tree of a file with syntax errors,
                                           with an error node for each broken
                                           item
    oskac check [path | -] [--format=json] [--release] [--no-cache] [--today DATE]
                [--fips] [--locked] [--package-cache=<dir>]
                [--baseline=<file> | --update-baseline=<file> | --grant=<file>
                | --guard <base>]
                [--policy=<file>] [--policy-key=<public-key>]
                                           Type-check a source file, a package
                                           directory (the current one with no
                                           path), or one module on standard
                                           input (-), and report each
                                           function's authority; compare it
                                           with a saved baseline or an
                                           authority grant (exit code 3 when
                                           it goes past), or write a baseline;
                                           or report what is less
                                           checked than a git
                                           revision (--guard, exit code 3).
                                           With a policy key (policy.pub in the
                                           Oska home, or --policy-key), verify
                                           the signed authority policy and exit
                                           3, `unauthorized`, for a program it
                                           does not cover, with --guard too.
                                           run, build, release and profile
                                           --main do the same and take --policy
                                           and --policy-key, and test
                                           --integration is always refused
    oskac run [path | -] [--format=json] [--interpret] [--no-cache]
              [--policy=<file>] [--policy-key=<public-key>]
              [--locked] [--package-cache=<dir>]
              [--grant=<file>] [--max-steps=<n>] [--timeout=<ms>]
              [--max-output=<bytes>] [--max-memory=<bytes>] [--workers=<n>]
              [-- args...]
                                           Check a source file, package or
                                           module on standard input (-) and,
                                           if it has no diagnostics and stays
                                           within the --grant, run it:
                                           natively on aarch64 and x86_64
                                           Linux and macOS and x86_64
                                           Windows, on the interpreter
                                           elsewhere or with --interpret; stop it with
                                           P0038 after the steps --max-steps
                                           gives, with P0039 after the
                                           milliseconds --timeout gives, or
                                           with P0041 before it writes more
                                           than the bytes --max-output gives
                                           to stdout and stderr together,
                                           and with P0040 once its values
                                           take more than --max-memory bytes
    oskac test [path] [--format=json] [--integration] [--interpret] [--no-cache]
               [--locked] [--package-cache=<dir>]
               [--filter <substring>] [--seed=<n>] [--workers=<n>] [--update]
               [--coverage] [--coverage-lcov=<path>]
                                           Run the test blocks in a source file
                                           or package, natively or interpreted
                                           as `run` does; with --filter, only
                                           those whose names contain the
                                           substring; with --seed, the seed
                                           of `t.sched`, which orders the
                                           tasks of a `scope(t.sched)`; with
                                           --update, write new and changed
                                           snapshots; with --coverage, end the
                                           text report with each function's
                                           share of lines run and the lines
                                           that never ran; --coverage-lcov=<path>
                                           also writes an LCOV tracefile
                                           there (it implies --coverage)
    oskac profile [path] [--format=json] [--filter <substring>]
                  [--main [--grant=<file>]] [--max-steps=<n>] [--timeout=<ms>]
                  [--max-output=<bytes>] [--max-memory=<bytes>]
                                           Run the tests of a source file or
                                           package on the interpreter, with
                                           the fake clock, random source and
                                           hosts of `oskac test`, and report
                                           the steps each function takes and
                                           the values it makes, as a table or
                                           JSON: the same on every run and
                                           platform. Counts and names only,
                                           never a value of the program. With
                                           --filter, only the tests whose
                                           names contain the substring; with
                                           --main, profile `main` instead,
                                           with the real capabilities and
                                           within the --grant, as `run` does
    oskac profile --compare <before.json> <after.json> [--format=json]
                                           List the functions whose steps or
                                           values made changed most between
                                           two saved profiles, in numbers and
                                           percent; refuses profiles of two
                                           schema versions; never fails on a
                                           difference
    oskac build [path] [-o out] [--target <platform>|all|wasm32] [--format=json]
                [--no-cache] [--locked] [--package-cache=<dir>]
                [--allow-variable-time]
                [--embed <path>[=<name>] ...] [--embed-compress]
                [--embed-encrypt=<key-source>] [--embed-obscure]
                                           Check a source file or package and,
                                           if it has no diagnostics, compile it
                                           to an executable for the platform
                                           (by default the host's when it has a
                                           backend, else linux-aarch64), or for
                                           every platform with a backend into
                                           the -o directory; with --target
                                           wasm32, a WebAssembly module, which
                                           refuses a program that computes on
                                           a secret integer unless
                                           --allow-variable-time says the
                                           constant-time guarantee is not
                                           promised. --embed (repeatable) and
                                           oska.toml's [[embed]] table each add
                                           a named embedded asset, merged into
                                           one list (a shared name is a build
                                           error); --embed-compress,
                                           --embed-encrypt (env:<VAR> or
                                           file:<path>, required) and
                                           --embed-obscure apply to every
                                           embedded asset in the build
    oskac release [path] --version <X.Y.Z> --key <ssh-key>
                  [-o dir] [--format=json] [--no-cache]
                  [--locked] [--package-cache=<dir>]
                                           Build a source file or package for
                                           every platform into one directory
                                           (by default <name>-v<X.Y.Z>), with
                                           a SHA256SUMS signed by the SSH key
    oskac policy sign [file] --key <ssh-key> [--format=json]
                                           Sign the canonical form of an
                                           authority policy (default
                                           oska-policy.json) with the SSH
                                           Ed25519 key; writes <file>.sig
    oskac policy verify [file] [--policy-key <public-key>] [--format=json]
                                           Verify the policy's signature with
                                           the public key (default policy.pub
                                           in the Oska home), and refuse a
                                           version lower than the last accepted
    oskac policy canonical [file]          Print the canonical form that is
                                           signed
    oskac audit [path] [--format=json]     List each dependency of a package
                                           with its version, its authority and
                                           the approval that covers it
    oskac fix [path] [--dry-run] [--placeholders] [--release] [--format=json]
                                           Apply the machine fixes to a source
                                           file or package, checking again
                                           after each (as the release check
                                           does, with --release), and write
                                           each changed file once
    oskac fmt [path | -] [--check] [--format=json]
                                           Rewrite a source file, or every
                                           .osk file under src/ and tests/ of
                                           a package, into the one canonical
                                           style, and list each changed file;
                                           --check changes nothing and exits
                                           1 if a file differs; - formats
                                           standard input to standard output
    oskac context [path] --function <name> | --at [file:]<line>:<col> [--json]
                                           List what is in scope in a function,
                                           or at a position in it (only the
                                           names in scope there):
                                           its parameters and locals with their
                                           types, the module's items and
                                           imports, the prelude and std names
                                           it can use, the capabilities it
                                           holds with their ceilings, and the
                                           contracts that apply; read-only,
                                           works on a program with errors
    oskac obligations [path] [--json]      List what is still open before
                                           check --release passes: each todo()
                                           with its type, each unused
                                           capability, each missing match arm,
                                           each with a span and a next step;
                                           empty when the release check passes
    oskac explain-type <Type> [path] [--json]
                                           Say what a type is: its definition,
                                           fields or variants, methods and
                                           traits, whether it is a capability,
                                           and how trust and classification
                                           flow through it; works on prelude,
                                           std and your own types, and a typo
                                           gives the closest names; read-only
    oskac effects [path] [--function <name>] [--json]
                                           Print the authority of the program
                                           or of one function: the same JSON
                                           as the authority part of check
                                           --format=json; read-only
    oskac crypto [path] [--baseline=<file> | --update-baseline=<file>]
                 [--today DATE]
                                           Print the crypto report of the
                                           program: a CycloneDX CBOM of each
                                           algorithm and parameter set its
                                           code reaches, with call sites, NIST
                                           level, quantum status and the
                                           policy's verdict; compare it with a
                                           saved report (exit code 3 on any
                                           change) or write one
    oskac verify [path] [--baseline=<file>] [--json]
                                           One verdict on whether this is ready:
                                           the release check, the authority
                                           baseline, the contract counts and
                                           the tests, each with its status and
                                           the next command; exit codes of
                                           check (3 for a widening)
    oskac explain <code> [--format=json]   Explain a diagnostic code, offline
    oskac doc [module | item] [--format=json]
                                           Print the API reference of the
                                           prelude and the std modules,
                                           offline, or of one module
                                           (std.sql) or item (List.push)
    oskac new <name> [--lib] [--no-agent-files] [--format=json]
                                           Lay out a new package in the
                                           directory <name>: oska.toml,
                                           src/main.osk (src/lib.osk with
                                           --lib), and the agent-setup
                                           AGENTS.md and CLAUDE.md
    oskac hook claude --event=post-edit [--format=json]
                                           Check what Claude Code just edited,
                                           reading its hook input on standard
                                           input; exit 2 hands diagnostics back
    oskac hook claude --event=stop [--format=json] [targets...]
                                           Run the release check and the tests
                                           before Claude Code may finish; exit
                                           2 blocks it with what failed
    oskac lsp                              Run the language server: LSP 3.17 over
                                           standard input and output, until the
                                           editor shuts it down or closes its
                                           input; reads files and writes none
    oskac cache info [--format=json]       Report the build cache, which check,
                                           run, test and build reuse unchanged
                                           results from: its folder, entries,
                                           size, limit, hits and misses
    oskac cache clean [--format=json]      Empty the build cache
    oskac self info [--format=json]        Report this installation: version,
                                           platform, executable, Oska home and
                                           install receipt
    oskac self uninstall [--format=json]   Remove this managed install, as the
                                           installer's uninstall does
    oskac self check [--format=json] [--no-identify]
                                           Ask oskalang.dev whether a newer
                                           release exists, verified against the
                                           pinned release key, and whether this
                                           binary is the published one; with
                                           self update, the only commands that
                                           use the network
    oskac self update [--version X [--allow-downgrade] | --rollback]
                      [--keep-previous] [--format=json]
                                           Replace this managed install with
                                           the latest verified release, or
                                           with release X; an older release
                                           needs --allow-downgrade. --rollback
                                           goes back one version.
                                           --keep-previous keeps the replaced
                                           binary for this update only
    oskac --version [--format=json]        Print the version
    oskac --help                           Print this help
```

`lex` and `parse` take exactly one source file, `explain` a code, and `doc` at most one module or item name. `check`, `run`, `test`, `build`, `release` and `fix` take a source file, a package directory, or nothing, which means the package in the current directory. A package is a directory with an `oska.toml` (`[package]` with a `name` and a `version`) and its modules under `src/`; every `.osk` file there is a module, `main` is allowed only in `src/main.osk`, and a package without that file is a library, which `run`, `build` and `release` refuse. A directory without `oska.toml` is an error (`E0413`). A file inside a package is handled alone, with a hint to run the command on the package. A command line is parsed like this:

- A flag may come anywhere before `--`. Anything else is a positional argument.
- Everything after `--` belongs to the program being run, and only `oskac run` uses it.
- `--target <platform>`, or `--target=<platform>`, is for `oskac build` only: any other command given it prints the usage text to standard error and exits with 2.
- `--version <X.Y.Z>` and `--key <file>` (or `--version=<X.Y.Z>` and `--key=<file>`) are for `oskac release` only (`--version <X.Y.Z>` is also taken by `oskac self update`): any other command given `--key` or `--version=` prints the usage text to standard error and exits with 2. `--version` alone, with no command, prints `oskac`'s own version.
- Any `--format=` value other than `json` means the default, human-readable output.
- An unknown flag is treated as a positional argument, so the command is not recognized. `oskac` then prints the usage text to standard error and exits with 2. Running `oskac` with no arguments does the same.
- A file that cannot be read prints `error: cannot read <path>: <reason>` to standard error and exits with 1, even with `--format=json`.

## Flags

| Flag | Used by | Effect |
| --- | --- | --- |
| `--format=json` | every command | Machine-readable output. See [output formats](#output-formats). |
| `--json` | every command | The same as `--format=json`. |
| `--function` | `context` | `--function <name>`: the function to describe, named as the authority report names it, or the end of that name when it is unambiguous (`main` for `pkg.main.main`). Also written `--function=<name>`. Required by `context` unless `--at` is given; any other command refuses it as a usage error. |
| `--at` | `context` | `--at [file:]<line>:<column>`: the position to describe instead of a function, both counted from 1, the column in characters; `file` is needed only for a package of several files. Also written `--at=<position>`. `context` takes `--function` or `--at`, not both; any other command refuses it as a usage error. |
| `--release` | `check`, `fix` | Run the release check: reject `dbg(...)` (`E0216`), `todo()` (`E0293`) and unused authority, a capability-bearing parameter its function never uses (`E0296`) or a capability-bearing `cap struct` field no code reads (`E0297`), and vacuous contracts: a constant clause (`E0361`), a comparison of a value with itself (`E0362`), an `ensures` that never uses the result (`E0363`), or `requires` clauses that contradict each other (`E0364`). `oskac fix --release` checks the same way, so it applies the release check's `machine` fixes too, such as removing an unused parameter of `main`. The other commands accept the flag and ignore it. |
| `--baseline=<file>` | `check`, `crypto` | Compare the program's authority with the [authority baseline](#authority-baseline) in `<file>`, and exit with 3 when it widened. `oskac crypto` takes it too, for the [crypto baseline](#oskac-crypto). Any other command refuses it as a usage error. |
| `--update-baseline=<file>` | `check`, `crypto` | Write the program's [authority baseline](#authority-baseline) to `<file>`, only when there are no diagnostics. Not with `--baseline`; any other command refuses it as a usage error. `oskac crypto` writes its crypto baseline the same way. |
| `--grant=<file>` | `check`, `run`, `profile --main` | Compare the program's authority with the [authority grant](#authority-grant) in `<file>`, and exit with 3 when it goes past it; `run` then runs nothing. Not with `--baseline` or `--update-baseline`; a repeated flag, an empty file name, or the flag on any other command is a usage error (exit code 2). |
| `--guard=<base>` | `check` | Report what is [less checked](#weakening-guard) than the git revision `<base>`, and exit with 3 when anything is. Also written `--guard <base>`. Not with `--baseline`, `--update-baseline`, `--grant` or standard input; a missing or repeated value, or the flag on any other command, is a usage error (exit code 2). |
| `--integration` | `test` | Also run the tests marked `#[integration]`, on the real operating system. |
| `--workers=<n>` | `run`, `test` | The most worker threads for tasks, a positive whole number. It beats `OSKA_WORKERS`, which beats the number of cores; `--workers=1` runs every task in order. A zero, a value that is not a whole number or a repeated flag is a usage error (exit code 2); the flag on any other command prints the usage text. |
| `--seed=<n>` | `test` | The seed of every test's `t.sched`, a whole number. It chooses the order of the tasks of a `scope(t.sched)`, so the same seed gives the same order; the default is a fixed value. A test that used `t.sched` reports its seed: a line `seed: n (run again with --seed n)` under its failure, and `"seed":n` after `failure` in the JSON report. A seed that is not a whole number or is given twice is a usage error (exit code 2); the flag on any other command prints the usage text. |
| `--filter=<substring>` | `test`, `profile` | Run only the tests whose names contain `<substring>`, case-sensitive. Also written `--filter <substring>`, unless the substring starts with `--`. The others are neither run nor reported as tests, and the report says how many were filtered out. A filter that matches no test is an error (exit code 1). A missing or empty substring or a repeated flag is a usage error that says which, `error: --filter ...` on standard error (with `--format=json`, `{"ok":false,"error":"usage","message":"--filter ..."}` on standard output); the flag on any other command prints the usage text. Either exits with 2. |
| `--update` | `test` | Write each snapshot that `t.assert_snapshot` finds missing or different, instead of failing the test, and list what was written. It never deletes a snapshot. Any other command given it is a usage error (exit code 2). See [snapshots](testing.md#snapshots). |
| `--allow-variable-time` | `build --target wasm32` | Build a program that computes on a secret integer, which is otherwise refused with `E0438`. The module is the same, and `oskac` prints one note per function on standard error. The constant-time guarantee is not promised on this target; see [secret integers on `wasm32`](#secret-integers-on-wasm32). Any other command or target takes it as a usage error. |
| `--allow-downgrade` | `self update` | With `--version X`, install release `X` even if it is older than the installed `oskac`; the action is `downgraded`. Without `--version`, or on any other command, it is a usage error (exit code 2). See [`oskac self`](#oskac-self). |
| `--rollback` | `self update` | Go back exactly one version, to the receipt's `previous_version`, by downloading and verifying that release like an install, or from the copy `--keep-previous` kept if the update checker finds its SHA-256 is the recorded one. The action is `downgraded` and the JSON `source` is `downloaded` or `kept`. Without a recorded previous version it fails with `no_previous_version`. Not with `--version` or `--allow-downgrade`; on any other command it is a usage error (exit code 2). See [`oskac self`](#oskac-self). |
| `--keep-previous` | `self update` | Keep a copy of the binary this update replaces, beside the live one, for this update only: the receipt records its version, path and SHA-256 from the release's signed `SHA256SUMS` (`kept_previous` in the JSON). The next update or rollback discards the copy unless it passes `--keep-previous` again; `oskac self uninstall` and the installer's `--uninstall` remove it. A binary that is not the published release is not kept. Any other command given it is a usage error (exit code 2). See [`oskac self`](#oskac-self). |
| `--no-identify` | `self check` | Skip the comparison of the running `oskac`'s SHA-256 with the release's signed `SHA256SUMS`, and the two extra downloads it needs; `identity.state` is `skipped`. Any other command given it is a usage error (exit code 2). See [`oskac self`](#oskac-self). |
| `--event=post-edit`, `--event=stop` | `hook` | The event the hook handles. It is required. |
| `--interpret` | `run`, `test` | Run on the interpreter, on Linux, macOS and Windows too, where the program is otherwise compiled and run natively. See [platform support](#platform-support). The other commands accept the flag and ignore it. |
| `--coverage-lcov=<path>` | `test` | Count lines as `--coverage` does (it implies `--coverage`) and write an LCOV tracefile to `<path>`, for tools such as `genhtml` and coverage services. For each file a section of `TN:`, `SF:`, an `FN:<line>,<name>` and `FNDA:<count>,<name>` per function, `FNF:`, `FNH:`, a `DA:<line>,<count>` per line, `LH:`, `LF:` and `end_of_record`, as the `geninfo` man page lays them out. `SF:` is the file as the report names it: relative to the working directory for a file, to the package for a package. An empty path is a usage error (exit code 2) before any test runs. The file is written through a temporary `<path>.<pid>.tmp` beside it and renamed, and a package with no modules is an error (exit code 2) that writes nothing. A `--filter` that matches no test is an error (exit code 1) that writes nothing. A function starts at its first coverable line and its count is that line's hits. Control characters in names and paths are escaped, so no name can start a line or a record. `oskac` writes the file; if it cannot, the exit code is 2. `std` functions are left out. |
| `--coverage` | `test` | Count the lines the tests run and end the text report with a `coverage:` summary: for each function, `ran/total lines run (percent%)` and the lines that never ran, then, for each file, the same share summed over its functions, then a total. A function no test calls shows 0 lines run, a test that panics keeps the lines it ran before it stopped, and `std` functions are left out. With `--format=json` the report gains a `"coverage"` object after `"snapshots"`: `{"functions":[{"name","file","lines_run","lines_total","never_ran":[line,...],"lines":[{"line","hits"}]}],"files":[{"file","lines_run","lines_total"}],"total":{"lines_run","lines_total"}}`. `--filter` counts only the tests that ran (the text report's last line and the JSON `filtered` say how many it left out), and `#[integration]` tests count only with `--integration`. It counts natively on every host that runs tests natively (Linux, macOS and Windows), with the same report as `--interpret`. A program the checker refuses gives its diagnostics and no summary. Without the flag the output is unchanged and no counter is added. |
| `--target=<platform>` | `build` | Build for this platform, named as release assets name `oskac` builds (`linux-aarch64`, ...), or with `all` for every platform with a backend. Also written `--target <platform>`. Any other command given it is a usage error (exit code 2). See [`oskac build`](#oskac-build). |
| `--embed=<path>[=<name>]` | `build` | Add `<path>`'s bytes as an embedded asset named `<name>` (its file name with no `<name>`). Repeatable. Also written `--embed <path>[=<name>]`. Combines with `oska.toml`'s `[[embed]]` table into one list; two assets sharing a name, from the flags, the manifest, or a mix, is a build error. Any other command given it is a usage error (exit code 2). See [embedding an asset](#oskac-build). |
| `--embed-compress` | `build` | Compress every embedded asset in the build. Any other command given it is a usage error (exit code 2). |
| `--embed-encrypt=<key-source>` | `build` | Encrypt every embedded asset in the build, with a key read once from `<key-source>`: `env:<VAR>` (that one environment variable) or `file:<path>` (that one file). Required when the flag is given; a missing or malformed key source is a build error. Any other command given it is a usage error (exit code 2). |
| `--embed-obscure` | `build` | Obscure every embedded asset in the build with a key compiled into the binary; raises the cost of a casual scan, never a substitute for `--embed-encrypt`'s externally supplied key. The two flags compose. Any other command given it is a usage error (exit code 2). |
| `--version=<X.Y.Z>` | `release` | The release's version: `X.Y.Z`, or `X.Y.Z-<pre>` such as `1.2.0-rc.1`. Also written `--version <X.Y.Z>`. See [`oskac release`](#oskac-release). |
| `--key=<file>` | `release`, `policy` | The SSH private key that signs the release's `SHA256SUMS`, or, for `policy sign`, the authority policy. Also written `--key <file>`. Any other command given it is a usage error (exit code 2). |
| `--policy-key=<file>` | `check`, `run`, `build`, `release`, `profile --main`, `test --integration`, `hook claude --event=stop`, `policy` | The public key a policy's signature is checked with, instead of `policy.pub` in the Oska home. Also written `--policy-key <file>`. Any other command given it is a usage error (exit code 2). |
| `--policy=<file>` | `check`, `run`, `build`, `release`, `profile --main`, `test --integration`, `hook claude --event=stop` | The signed [authority policy](#policy-enforcement) to enforce, instead of `oska-policy.json`. An empty or repeated flag, or the flag on any other command, is a usage error (exit code 2). |
| `--check` | `fmt` | Change nothing: list the files that are not formatted and exit 1 if there are any. The other commands accept the flag and ignore it. |
| `--dry-run` | `fix` | Print the diff the fixes would make, and write nothing. The other commands accept the flag and ignore it. |
| `--placeholders` | `fix` | Also apply fixes whose applicability is `placeholders`, such as `E0253`'s `todo()` arms. The other commands accept the flag and ignore it. |
| `--max-steps=<n>` | `run`, `profile` | Stop the program with `P0038` (exit code 101) after `<n>` steps: calls of functions, methods and closures written in Oska, and loop back-edges ([ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)). Natively and on the interpreter alike, at the same step. The value is a whole number above 0; anything else, a repeated flag, or the flag on any other command is a usage error (exit code 2). See [run limits](../runtime.md#run-limits). |
| `--timeout=<ms>` | `run`, `profile` | Stop the program with `P0039` (exit code 101) after `<ms>` milliseconds of wall-clock time, also while it waits for input, within a tolerance of 100 ms. Natively, `oskac` stops its own child process, only that one, and prints the report itself, with exit code 101, never `128 + n`. The value is a whole number above 0; anything else, a repeated flag, or the flag on any other command is a usage error (exit code 2). See [run limits](../runtime.md#run-limits). |
| `--max-output=<bytes>` | `run`, `profile` | Stop the program with `P0041` (exit code 101) before it writes more than `<bytes>` bytes to standard output and standard error together. The value is a whole number above 0; anything else, a repeated flag, or the flag on any other command is a usage error (exit code 2). See [run limits](../runtime.md#run-limits). |
| `--max-memory=<bytes>` | `run`, `profile` | Stop the program with `P0040` (exit code 101) before its values (texts, lists, structs, enum values, closures) take more than `<bytes>` bytes, net of those it let go of. The backends may stop at different points. The value is a whole number above 0; anything else, a repeated flag, or the flag on any other command is a usage error (exit code 2). See [run limits](../runtime.md#run-limits). |
| `--main` | `profile` | Profile `main` with its real capabilities, within the `--grant` and run limits, instead of the tests. Not with `--filter`. Any other command given it is a usage error (exit code 2). See [`oskac profile`](#oskac-profile). |
| `--compare` | `profile` | `oskac profile --compare <before> <after>` lists what changed between two saved profiles. See [`oskac profile`](#oskac-profile). |
| `--tables` | `lex` | `oskac lex --tables` prints the lexer's keyword, operator and literal tables as JSON and takes no file. See [`oskac lex`](#oskac-lex). |
| `--recover` | `parse` | Print the tree of a file with syntax errors too, with an `error` node for each broken item, the errors on standard error and exit code 0. See [`oskac parse`](#oskac-parse). Any other command given it is a usage error (exit code 2). |
| `--lib` | `new` | Lay out a library: `src/lib.osk` and no `main`. Any other command given it is a usage error (exit code 2). |
| `--no-agent-files` | `new` | Leave out `AGENTS.md` and `CLAUDE.md`. Any other command given it is a usage error (exit code 2). |
| `--locked` | `check`, `run`, `test`, `build`, `release`, `audit` | Never write `oska.lock`. A command that finds no `oska.lock`, or one that does not match the dependency graph, writes it unless `--locked` is given; with it the command fails with `E0435`, which says what would change and how to write the file. `--locked` is the default when the environment variable `CI` is set and not empty. A lockfile that is current is left alone. Any other command refuses the flag as a usage error (exit code 2). |
| `--package-cache=<dir>` | `check`, `run`, `test`, `build`, `release`, `audit` | Read dependencies from the package cache in `<dir>`. It beats `OSKA_PACKAGE_CACHE`, which beats `packages` in the Oska home (`$OSKA_HOME/packages`, else `~/.oska/packages`). Reading never writes the cache, so a read-only directory works, such as one mounted into CI. An empty value, a repeated flag, or the flag on any other command is a usage error (exit code 2). |
| `--no-cache` | `check`, `run`, `test`, `build`, `release` | Neither read nor write the [build cache](#oskac-cache). Any other command refuses it as a usage error (exit code 2). |
| `--today` | `check`, `crypto` | Hold the program to the algorithm policy of `[crypto]` as of the date after it (such as `--today 2031-01-01`), not the system clock's. The `OSKA_TODAY` variable does the same. Any other command refuses it as a usage error. |
| `--fips` | `check` | Also hold the program to FIPS mode, as `[crypto] fips = true` does: X25519 used alone is `E0460`. Oska is not FIPS 140-3 validated. Any other command refuses it as a usage error. |

## `oskac lex`

`oskac lex <file.osk>` prints the tokens of a source file, one per line, as `start..end` byte offsets and the token. It is a debugging aid, and the exact text of a token line is not a stable interface. With `--format=json`, a lexical error is printed as a diagnostic object on standard output. Exit code 0 on success, 1 on a lexical error.

`oskac lex --tables` prints the lexer's own tables as JSON: `keywords`, `constants` (`true` and `false`), `operators`, `delimiters`, `separators` and `literals` (the comment prefix, the string quote and the escape characters). It takes no file, reads none and writes none. The editor grammars in `editors/` are generated from it, and CI fails when the committed copy in `editors/tables/` is stale: run `editors/generate-tables.py` to refresh it.

## `oskac parse`

`oskac parse <file.osk>` prints the syntax tree as indented text. With `--format=json` it prints the documented AST export, described in the [AST reference](../ast.md). A parse error is printed as one diagnostic object on standard output with `--format=json`, or as text on standard error. Exit code 0 on success, 1 on a parse error. With `--recover` a file with syntax errors is printed too: each broken top-level item is an `error` node with its `span`, each syntax error is a line on standard error, and the exit code is 0 (see [Recovering from syntax errors](../ast.md#recovering-from-syntax-errors)).

## `oskac check`

`oskac check [path | -] [--format=json] [--release] [--today DATE] [--baseline=<file> | --update-baseline=<file> | --grant=<file> | --guard <base>]` parses and type-checks one file, every module of a package, or one module read from [standard input](#source-from-standard-input), against the prelude and reports each function's authority. Exit code 0 when there are no diagnostics, otherwise 1; with `--baseline` or `--grant`, 3 when the program checks but its authority widened or goes past the grant; with `--guard`, 3 when the program checks but the [weakening guard](#weakening-guard) reports something.

With `--format=json` the check object ends with `verdict`, which says what the exit code says, so a caller branches on one value: `ok` (exit code 0), `diagnostics` (1), `widened` (3, every way the [authority baseline](#authority-baseline) or [authority grant](#authority-grant) comparison fails), `weakened` (3, the [weakening guard](#weakening-guard) reports something) or `unauthorized` (3, the [authority policy](#policy-enforcement) does not cover the program; it wins over `widened` and `weakened`). See [output formats](#output-formats).

`oskac check` also holds the program to the algorithm policy of the `[crypto]` table of `oska.toml` ([packages](packages.md#writing-crypto)). It compares against the system clock's date; `--today DATE` (such as `2031-01-01`) or the `OSKA_TODAY` variable gives another, for a reproducible run.

Human-readable output:

- Diagnostics go to standard error, one per line, as `file.osk:1:8: error[E0210]: message (bytes 7..13)`: the file, then the line and column where the span starts. A diagnostic with a fix is followed by an indented `fix: ...` line.
- The authority report goes to standard output: one line per function and method, each followed by its attenuations (indented), then one line per audit site.

```oska
fn double(n: Int) -> Int {
    n * 2
}

fn vouch(name: Untrusted<String>, io: Stdout) -> Result<(), IoError> {
    io.println(name.assume_trusted())
}
```

```console cmd=check
fn double: pure
fn vouch: Stdout (io)
main.osk:6:16: audit: assume_trusted (bytes 126..147)
```

The line `fn vouch: Stdout (io)` names each capability and the parameter that supplies it. A `cap fn` parameter appears as `cap fn (name)`, and a parameter of a bounded type parameter `T` as `generic T (name)`. A parse error is reported alone, with no authority lines. Terms are in the [glossary](../../GLOSSARY.md). The checker's behavior and its full code table are in the [checker notes](../checker.md).

### Authority baseline

An **authority baseline** is a saved record of a program's authority, meant to be committed with the program and reviewed in any change that edits it. `oskac check --update-baseline=authority.json` writes it, only when the program has no diagnostics, as `oskac fix` writes a file: to a new file beside it that then replaces it in one step, and never through a symlink at that path. It holds `format` (1), the `oskac` version that wrote it, and the report without places: each function's `name`, `authority` and `pure`; audit sites counted per function and kind; and attenuations counted per function, method, kinds and root. A function's `authority` here also has `cap fn` for a `cap fn` parameter and `generic T` for a parameter of a bounded type parameter `T`. Everything is sorted, with no spans or paths, LF line endings and a final newline, so the file is the same on every platform and changes only when authority does.

`oskac check --baseline=authority.json` compares the program's report with the baseline, which may also be a saved `oskac check --format=json` report of a program with no diagnostics. Functions are matched by name, so a rename is one function removed and one added. A built-in kind covers every kind it can be attenuated into: `Fs` covers `Dir`, `DirRead` and `FileRead`, among others. The gate fails, with exit code 3, when:

- a function's authority gained an entry that none of its old entries covers (*widened*);
- a function that was pure is not (*became impure*);
- a function or method has more audit sites of a kind than before (*new audit site*);
- an added function reaches a kind that no entry of any function in the baseline covers.

A function outside a `test` with a new `.assume_trusted()` is also listed as *widened*, gaining `assume_trusted` (`+assume_trusted`), beside its `new_audit_sites` entry ([ADR 0079](../adr/0079-trust-assertions-need-approval-and-std-has-validators-and-approvals-come-from-a-trusted-channel.md)). So under a [policy](#policy-enforcement) it needs a new signature. Sites are counted per function: replacing one trust assertion with another in the same function changes no count.

Narrowing, removals, attenuation changes, an added function within the program's existing authority, and anything in a test block are reported and never fail. There is no flag that lets a widening pass: approving one means updating the baseline in the same change, so the approval is a reviewed diff. On its own that approval is **advisory**: whoever can write the program can write the baseline. With no policy key, every authority report (`--baseline`, `--update-baseline` and `--grant`) says so: a warning on standard error, and `"policy": {"status":"advisory"}` in the JSON report. [Policy enforcement](#policy-enforcement) makes the approval one that only a key holder can give. With diagnostics, `check` exits with 1 and compares nothing, since a refused program's report is incomplete. An unreadable or malformed baseline, a `format` other than 1, a file with neither a `format` nor the `diagnostics` of a saved report, a saved report with diagnostics, or two functions of one name in either report is an `error:` and exit code 1. So is a baseline that `--update-baseline` cannot write. Then nothing was compared, so with `--format=json` no check object is printed: standard output is empty and there is no `verdict`.

In the human output a `baseline:` section follows the authority report, one line per change, those that fail the gate first, each marked with what it gained (`+`) or lost (`-`):

```text
baseline: authority.json
  widened fn main: +Net
  added fn notes: DirRead
```

With `--format=json`, the check object gains `authority_diff`, just before `verdict`, which stays last:

```json
"authority_diff": {
  "baseline": "authority.json",
  "baseline_oskac": "0.3.0",
  "widened": [{"function":"main","gained":["Net"]},{"function":"shout","gained":["assume_trusted"]}],
  "narrowed": [{"function":"notes","gained":["DirRead"],"lost":["Fs"]}],
  "became_impure": [{"function":"total"}],
  "added": [{"function":"fetch","authority":["NetConnect"],"pure":false,"new_kinds":["NetConnect"]}],
  "removed": [{"function":"load","authority":["DirRead"],"pure":false}],
  "new_audit_sites": [{"function":"shout","kind":"assume_trusted","count":1}],
  "removed_audit_sites": [],
  "new_attenuations": [{"function":"main","method":"read_only","source":"Dir","result":"DirRead","root":null,"count":1}],
  "removed_attenuations": [],
  "fails": true
}
```

`verdict` is `widened` exactly when `fails` is `true`.

`baseline_oskac` is the version that wrote the baseline, or `null` for a saved report; when it differs from the running `oskac`, the human output says so, since a new release can change what the report records. `added` lists, in `new_kinds`, the entries no baseline function covers. Each `count` is how many sites were added or removed.

### Weakening guard

`oskac check --guard <base> [path]` compares the file or package with the same path in the git revision `<base>`, such as `main` or `HEAD`, and reports what makes it less checked. It needs `git` on `PATH`. It reads the sources as they are committed in `<base>` and as they are in the working tree, and compares:

| `kind` | Meaning |
| --- | --- |
| `test_removed` | A `test` of the base has no test of the same name, and no test with the same body, in the tree. |
| `test_renamed` | The same body is now a test of another name (`new_name`). |
| `assertions_lost` | A test has fewer calls of `t.assert`, `t.assert_eq`, `t.assert_ne`, `t.assert_snapshot` and `t.fail` in its body than in the base (`before` and `after`). |
| `test_marked_integration` | A test is newly marked `#[integration]`, so `oskac test` skips it unless given `--integration`. |
| `contract_removed` | A `requires` or `ensures` condition of a function, method or trait method of the base is gone or was rewritten (`clause`, `text`). |
| `contract_trivial` | The condition is gone and the function now has a `true` one. |
| `contract_disjunct` | The condition is now one side of an `\|\|` (`now`). |
| `contract_count_lower` | The tree has fewer `requires` and `ensures` clauses than the base (`before`, `after`). |
| `new_audit_site` | An item of a module has an audit site it did not have in the base (`call`): a call of `assume_trusted`, `expose`, `lower` or a store opened by mode, a `scope(sched)` (`scope_sched`), or a `scope` with no `Sched` that spawns (`scope_in_order`, also when such a scope was edited). Outside a `test`, also an item with an audit site that was edited in any way: what it trusts or exposes may differ. A method named `scope` is none. |
| `approved_grown` | An entry of `oska.toml [approved]` is new or gained a kind (`gained`). Package directories only. |

A test that moved to another module of the package is no weakening. A contract condition is split at its `&&`s and compared as tokens, so adding a condition, splitting a clause in two and renaming the result of `ensures` are no weakening; a function renamed with the same contracts is matched. Any other rewrite of a condition is flagged, also a stronger one. With `--format=json` the check object has a `weakening` array before `verdict`, empty when there is nothing to report; each entry has `kind`, the `name` of the test, function or `[approved]` alias, and its `path` in the base (for `new_audit_site`, the path that calls it now; both are empty for `contract_count_lower`). The human report ends with a `weakening against <base>:` section.

The check is syntactic: it counts assertion calls, and does not judge what they check or whether they run. It does not follow a condition into the function it calls, and it finds audit sites by name without type-checking, so your own method named `expose` or `lower` is counted too, as is a `scope` whose spawned tasks hold no capability. Audited calls moved to another module count as new. It does not report an assertion made weaker in place, such as `t.assert(true)`, one inside a branch that is never taken, such as `if false { ... }`, or one after an early `return`. An assertion moved into a helper function counts as lost. A base that cannot be compared (no such revision, no `.osk` file at the path, a file that does not parse) is an `error:` and exit code 1. With diagnostics, nothing is compared. There is no flag that lets a weakening pass; only a [signed policy](#approving-a-flagged-change) does.

With a [policy key](#policy-enforcement) configured, `--guard` runs beside the policy, never instead of it. The report has the `weakening` array and the `policy` object, and both `error:` lines when both fail; the exit code is 3 if either does, with `verdict` `unauthorized` when the policy refuses the program and `weakened` when only the guard reports. A base that cannot be compared is exit code 1, or 3 and `unauthorized`, with no `weakening` array, when the policy also refuses the program.

**The guard flags any edit of a function that holds an audit site** (outside a `test`), also one that makes it safer. Without a [policy key](#policy-enforcement) there is no way to approve it: `oskac check --guard` keeps exiting with 3 until `<base>` holds the edited function.

#### Approving a flagged change

A legitimate refactor can be flagged. A person approves it in the signed policy, so this needs a [policy key](#policy-enforcement) and a package directory:

1. Run `oskac check --guard <base> --format=json .` and read the change. With a policy configured, each `weakening` entry ends with an `id`, a hash of the entry and of the code before and after.
2. Copy each entry you approve, the whole object, into the `permit_weakening` array of `oska-policy.json`.
3. Raise `version` and run `oskac policy sign oska-policy.json --key <key>`.

A permitted entry stays in the report, marked `"permitted":true`, and the exit code is 0 when every entry is permitted and the policy covers the program. A further edit of the same test or function, or deleting a function whose stripped contracts were approved, changes the `id`, so the approval does not cover it. A policy that does not verify permits nothing. A `new_audit_site` outside a `test` needs no entry: the policy's `baseline` must already cover the site, or the result is `unauthorized`. The baseline does not record sites in a `test`, so one there needs its entry. Remove the entries in the next version you sign after the change merges: until then they would also permit the identical change made again.

### Authority grant

An **authority grant** ([glossary](../../GLOSSARY.md)) is the most authority an embedder allows one piece of code, such as a snippet a model wrote, to have for one run. The embedder writes it; it is not committed with the code, and `oskac` never writes or updates it. `--grant=<file>` reads it on `check` and on `run`. A grant has the authority baseline's format (format 1), so an embedder can write one by hand or from a saved `oskac check --format=json` report, and it is compared by the [authority baseline](#authority-baseline)'s rules:

- A grant that lists only `main` limits the whole program: an added function that reaches a kind no grant entry covers goes past it, as an added function does against a baseline, so the embedder need not know the snippet's other function names. In a package, functions are named by module (`pkg.main.main`), as in its report.
- A new audit site that the grant does not list, such as an `assume_trusted` on text the code did not write, goes past it, although no function gains a capability.
- A program that goes past its grant exits with 3 and `verdict` `widened`. There is no `--update-grant` and no flag that lets a program pass its grant: only the embedder changes it.
- With diagnostics, nothing is compared and the exit code is 1. An unreadable or malformed grant is an `error:` with exit code 1, as for a baseline, and nothing runs.

The output is the baseline's, with `grant` in place of `baseline`: a `grant:` section in the human output, and `"grant": "<file>"` and `grant_oskac` in place of `baseline` and `baseline_oskac` in the JSON `authority_diff`.

`oskac run --grant=<file>` checks the program against the grant before it runs anything, on either backend, and for a file, a package or a module on [standard input](#source-from-standard-input) (`oskac run - --grant=grant.json`). The program is checked once, and that check decides both the comparison and what runs. A program past its grant is not run: the exit code is 3, and standard error has the human `grant:` section followed by the `error:` line, or with `--format=json` one JSON object on one line, `{"authority_diff":{...},"verdict":"widened","error":"..."}`, with the error's text in `error`.

## `oskac run`

`oskac run <file.osk | -> [--format=json] [--interpret] [--grant=<file>] [--max-steps=<n>] [--timeout=<ms>] [--max-output=<bytes>] [--max-memory=<bytes>] [-- args...]` checks the file, or the module read from [standard input](#source-from-standard-input), and, when it has no diagnostics and stays within its [authority grant](#authority-grant) if one is given, runs `main` on the real operating system: compiled natively on aarch64 and x86_64 Linux and macOS and x86_64 Windows, on the interpreter elsewhere or with `--interpret` (see [platform support](#platform-support)). `args.get(0)` in the program is the file's path, the package directory as given, or `<stdin>` for a module read from standard input, on either backend, and the arguments after `--` follow it unchanged. `run` takes no `--target`: it runs on the host, and `oskac run --target wasm32` does not exist (see [Building for WebAssembly](wasm32.md)).

- The program's own output goes to standard output and standard error as it runs.
- A refused program's diagnostics, or the panic that stopped the program, go to standard error after that output: as `check` prints diagnostics, or as one JSON object per line with `--format=json`.
- The exit code is the program's, or 3 when the program goes past its `--grant` and was not run.
- `--max-steps=<n>` stops the program, with the panic `P0038` and exit code 101, at the step past `<n>`: a call of a function, method or closure written in Oska, or a loop going back for its next iteration. It stops at the same step natively and on the interpreter. See [run limits](../runtime.md#run-limits).
- `--timeout=<ms>` stops the program, with the panic `P0039` and exit code 101, once it has run for `<ms>` milliseconds of wall-clock time, waiting for input included, within a tolerance of 100 ms. A timeout is not deterministic: where the program stops differs from run to run. See [run limits](../runtime.md#run-limits).
- `--max-output=<bytes>` stops the program, with the panic `P0041` and exit code 101, at the write that would take what it wrote to standard output and standard error together past that many bytes; that write writes nothing. See [run limits](../runtime.md#run-limits).
- `--max-memory=<bytes>` stops the program, with the panic `P0040` and exit code 101, before its values take more than that many bytes, net of those it let go of. Each backend counts in its own way, so the two may stop at different points. See [run limits](../runtime.md#run-limits).

| Exit code | Meaning |
| --- | --- |
| `0` | `main` returned `Ok` or `()`, or the reader of the program's standard output went away (a closed pipe, as in `oskac run app.osk \| head -1`): the program ends quietly at the write that finds out. On standard error, or with any other failure, such as a full disk, the write is an `IoError`. `oskac`'s own output ends the same way. |
| `1` | The checker refused the program, or `main` returned `Err`. The runtime prints `e.to_string()` to standard error. |
| `2` | The program uses something that cannot run yet: `E0370`, `E0371`, `E0380`, or natively `E0390` (`--interpret` runs it). Nothing ran. |
| `3` | The program's authority goes past its [authority grant](#authority-grant) (`--grant`). Nothing ran. |
| `101` | The program panicked. |
| `128 + n` | A native program was killed by signal `n`, as a shell reports it, such as `143` for `SIGTERM`. A signal only a fault raises, such as `SIGSEGV`, is also reported as `E0392`. A closed pipe is not a signal on either backend: see exit code `0`. |

See [debugging](debugging.md) for panics and the [runtime notes](../runtime.md) for every runtime code.

### Source from standard input

A bare `-` as the path makes `check` and `run` read one module from standard input to its end, as an embedder pipes a snippet: `oskac check - < snippet.osk`, `oskac run - -- a b < snippet.osk`. The result is what the same bytes in a file give, with `<stdin>` as the file's path in diagnostics, panics and the JSON `path`, so the output never names a temporary file.

- An empty standard input is an empty module. Standard input that is not UTF-8 is the error a file that is not UTF-8 gives: `error: cannot read <stdin>: stream did not contain valid UTF-8`, exit code 1.
- A program run with `run -` has `<stdin>` as `args.get(0)`, with the arguments after `--` following it. Its own standard input is closed: a read gets end of file at once, on either backend, since `oskac` has read the program from it.
- The [build cache](#oskac-cache) keys the module by its bytes, as it keys a file, so a second `check -` of the same snippet is a hit with the same output.
- `-` is a path only for `check`, `run` and [`fmt`](#oskac-fmt): `lex`, `parse`, `test`, `build` and `fix` refuse it as a usage error (exit code 2).

### Workers

With `--interpret`, a task that captures no capability may run on another thread (ADR 0046). A native run, the default, starts no worker threads and runs every task in spawn order, unless `--workers=<n>` gives a count above 1 on Linux x86-64: then a task that captures no capability may run on one of at most `n` worker threads (parallel tasks on the other native targets are Not built yet, and `oskac test` runs every task in order natively). The native count is never the number of cores or `OSKA_WORKERS`: only the flag asks for it. An interpreted run starts at most `--workers=<n>` worker threads, else `OSKA_WORKERS` when it is a positive whole number, else one per core; one worker runs every task in order on one thread. A run with `--max-steps`, `--max-memory` or `--timeout` starts none, so a limit cannot be got around by a thread and the count of steps is the same every time.

## `oskac test`

```text
oskac test [path] [--format=json] [--integration] [--interpret] [--no-cache]
           [--locked] [--package-cache=<dir>]
           [--filter <substring>] [--seed=<n>] [--workers=<n>] [--update]
           [--coverage] [--coverage-lcov=<path>]
```

`--filter <substring>` (or `--filter=<substring>`) runs only the tests whose names contain the substring, case-sensitive, on either backend. Only the name is matched, not a package test's module. The tests it leaves out are not run and not listed; the summary ends with `, N filtered out`, and the JSON report has `"filtered":N` after `skipped`. A filter that matches no test runs nothing and exits with 1, so a typo is never a passing run: it prints ``error: no test name contains `<substring>`; N tests filtered out`` to standard error, or with `--format=json` one object on standard output, in the shape of the other commands' JSON errors: `{"ok":false,"error":"no_test_matches","message":"no test name contains `<substring>`; N tests filtered out","filter":"<substring>","filtered":N}`. A program with no tests at all says so instead: ``error: the program has no tests, so the filter `<substring>` matches none``, or `{"ok":false,"error":"no_tests","message":"the program has no tests, so the filter `<substring>` matches none","filter":"<substring>","filtered":0}`. A missing or empty substring or a repeated `--filter` is a usage error, exit code 2: `error: --filter ...` on standard error, or with `--format=json` `{"ok":false,"error":"usage","message":"--filter ..."}` on standard output.

`--update` writes the snapshots of `t.assert_snapshot(value)`: each one missing or different from the value is written to `snapshots/<test-file>/<test-name>.snap`, under the package's directory or beside a single file, instead of failing its test with `P0014`. It never deletes a snapshot. The human report lists each written under `snapshots written:`, as `new <path>` or `changed <path>` from the current directory, and the summary ends with `, N snapshots written`; the JSON report has `"snapshots"` (below). Without `--update`, a missing or different snapshot fails its test with `P0014`, whose message shows the difference and names `oskac test --update`. See [snapshots](testing.md#snapshots).

| Exit code | Meaning |
| --- | --- |
| `0` | No test failed. Skipped tests do not count. |
| `1` | A test failed, the checker refused the file, or `--filter` matched no test. |
| `2` | A usage error, such as a `--filter` with no substring, or the file uses something that cannot run yet (`E0371`, `E0380`, or natively `E0390`). No test ran. |

## `oskac profile`

`oskac profile [path] [--format=json] [--filter <substring>] [--main [--grant=<file>]] [--max-steps=<n>] [--timeout=<ms>] [--max-output=<bytes>] [--max-memory=<bytes>]` checks a file or package and reports where its steps and values go, from its tests on the interpreter, or with `--main` from a run of `main`. `oskac profile --compare <before.json> <after.json> [--format=json]` compares two saved profiles. The numbers are counts, the same on every run and platform; see the [profiling guide](profiling.md).

- The tests run as `oskac test` runs them (fake clock, seeded random, fake hosts); `#[integration]` tests do not run. A package with no tests prints ``error: the program has no tests to profile; use `--main` to profile `main` `` and exits with 1; a `--filter` that matches none is the same error as for `test`.
- `--main` runs `main` with real capabilities under the same `--grant` and run limits as `oskac run`, and prints the profile as the last output. A grant it goes past exits with 3 and runs nothing.
- The human output is a table of functions sorted by steps and a table of the costliest call sites; names are escaped. `--format=json` prints the report described in the guide, `version` 1.
- `--compare` refuses two profiles of different schema versions (exit code 1) and exits 0 for any difference. A profile never fails a build.

| Exit code | Meaning |
| --- | --- |
| `0` | The profile was printed, whatever the tests or `main` did. |
| `1` | The file was refused by the checker, the package has no tests, or `--compare` was given unreadable or mismatched profiles. |
| `2` | A usage error. |
| `3` | `--main` was refused: the program goes past its `--grant`. |

## `oskac build`

`oskac build [path] [-o out] [--target <platform>|all|wasm32] [--format=json] [--allow-variable-time]` checks a file or package as `check` does and, when it has no diagnostics, compiles it to a static executable for a target platform. Building works on every host and writes the same bytes on each. The executable is the file's stem, or the package directory's name, in the current directory; `-o out` names it instead.

- `--target` names the platform as release assets name `oskac` builds: `linux-aarch64`, `linux-x86_64`, `macos-aarch64`, `macos-x86_64` or `windows-x86_64`. Every platform has a backend; an unknown name is refused with `E0393`, which lists the names. A Windows executable's name ends with `.exe`. Without `--target`, the build is for the host's platform when it has a backend, else for `linux-aarch64`.
- `--target wasm32` writes a WebAssembly module, `<name>.wasm`, and prints one `import wasi_snapshot_preview1.<name>` line for each WASI 0.1 function it imports (with `--format=json`, `{"output":"<path>","imports":[...],"diagnostics":[]}`). It is a target, not a supported platform, and `oskac run --target wasm32` does not exist: `oskac` never runs a module. A program that can reach a capability of [the refused set](#the-wasm32-refused-set) is refused with `E0437`, and one that computes on a secret integer with `E0438` unless `--allow-variable-time` is given. `oskac build` takes no run-limit flags for it. See [Building for WebAssembly](wasm32.md).
- `--target all` writes one executable for each platform with a backend (never `wasm32`), named `<name>-<platform>` (such as `hello-linux-aarch64`), into the directory `-o` names, or the current one.
- Success prints nothing, or `{"output":"<path>","diagnostics":[]}` with `--format=json` (`{"outputs":["<path>",...],"diagnostics":[]}` with `--target all`).
- A refused program's diagnostics go to standard error as `check` prints them, or to standard output as `{"output":null,"diagnostics":[...]}` with `--format=json`.
- The native backend has a few [known gaps](../runtime.md#native-builds). A program that reaches one is refused with `E0390` before a file is written, never compiled wrongly; `oskac run` and `oskac test` refuse it the same way, and `--interpret` runs it on the interpreter.
- The executable needs nothing else to run: no `oskac`, and on Linux no C library (a macOS executable uses only `libSystem`, which every Mac has). Run directly, it reports a panic as `oskac run` does (human-readable only), and `args.get(0)` is the path it was run as, such as `./hello`, where `oskac run` reports the source file's path.

| Exit code | Meaning |
| --- | --- |
| `0` | The executable was written. |
| `1` | The checker refused the program, or the executable could not be written (`E0391`). |
| `2` | The program uses something the native backend cannot compile yet (`E0371`, `E0390`), the backend's code would depend on a secret (`E0398`, a bug in `oskac`), `--target wasm32` is asked for a program that needs a capability of the refused set (`E0437`) or that computes on a secret integer, without `--allow-variable-time` (`E0438`), or `--target` names a platform it cannot build for (`E0393`, `E0394`). |

See the [runtime notes](../runtime.md#native-builds) for the codes.

### Secret integers on `wasm32`

`oskac build --target wasm32` does not promise constant time ([ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md) says what the native targets promise). The engine that runs the module compiles it, and the engine's optimizer and code generator decide how long an operation takes; `oskac` never sees that code. So a program that can reach, from `main`, an operation on a secret integer (`Secret<U8>`, `Secret<U32>`, `Secret<U64>`, `Secret<Bool>`, or a read out of a `Secret<Bytes>`) is refused with `E0438`, one error per function, and nothing is written. Only code that `main` can reach counts: a function that is never called does not.

`--allow-variable-time` lifts the refusal. It exists only for `--target wasm32`, and any other use is a usage error. With it the build succeeds and `oskac` prints one note per function on standard error, in this text, with `--format=json` too:

```text
note: `mix`, which `main` reaches, computes on a secret integer; the constant-time guarantee is not promised for `--target wasm32` (--allow-variable-time)
```

What is promised, with or without the flag:

- The module is the same bytes. The flag changes whether `oskac` builds, never what it writes.
- The backend's own check (`E0398`) still runs on the code it lowers: no branch and no address in the module depends on a secret, so the module is as safe as a module can be before the engine sees it.
- The types still keep a secret out of text, branches, indexes, division and shifts, as for every target.

What is not promised:

- Constant time. A WebAssembly engine may compile a secret operation into code whose time depends on its value.
- That a secret stays hidden from the host. A WebAssembly host can read the module's linear memory, and a browser host can read all of it, so a secret held in memory is visible to it. The runtime clears memory as it does elsewhere, and that protection ends at the engine.

### The `wasm32` refused set

`oskac build --target wasm32` (ADR 0047) refuses a program that can reach, from `main`, a capability below, under every flag. Linking `std.http` or another module that uses one is not enough: only a call that `main` can reach counts. The error is `E0437`; it names the capability, the call that needs it and a fix. [Building for WebAssembly](wasm32.md) says what else the target does. The table is the checker's own (`oska_check::wasm_refusal::REFUSED`), and a test fails when this page and the checker differ.

| Capability | Why it is refused | Fix |
| --- | --- | --- |
| `HostConnect` | Opens a connection to a host, and WASI 0.1 has no call to connect. The TLS client and `std.http` need it. | Do the network work in a native build, or hand the module its data on standard input or in a file. |
| `NetConnect` | Opens connections, and WASI 0.1 has no call to connect. | Do the network work in a native build, or hand the module its data on standard input or in a file. |
| `Net` | Grants connecting and listening, and WASI 0.1 has neither. | Do the network work in a native build, or hand the module its data on standard input or in a file. |
| `NetListen` | Accepts connections, and WASI 0.1 has no call to listen. | Serve in a native build, or read the request from standard input. |
| `LoopbackListen` | Listens on the loopback address, and WASI 0.1 has no call to listen; it can only accept a socket the host opened before the program started. | Serve in a native build, or read the request from standard input. |
| `Spawn` | Starts a process (`std.proc`), and WASI 0.1 has no call that starts a process. | Run the other program from a native build, or do its work in Oska. |
| `Sched` | Needs threads for channels and `select`, and WASI 0.1 has none. | Use a native build for channels and `select`. |

## `oskac release`

`oskac release [path] --version <X.Y.Z> --key <ssh-key> [-o dir] [--format=json]` builds a file or package for every platform into one directory and signs the result, in the format `oskac`'s own releases use. The directory, `<name>-v<X.Y.Z>` in the current directory unless `-o` names it, must not exist yet. It holds:

- one executable per platform, named as `oskac build --target all` names them: `<name>-linux-aarch64`, `<name>-linux-x86_64`, `<name>-macos-aarch64`, `<name>-macos-x86_64` and `<name>-windows-x86_64.exe`;
- `SHA256SUMS`, whose first line names the release, `# <name>-release v<X.Y.Z>`, followed by one `sha256sum` line, `<sha256>  <file>`, per executable, sorted by file name;
- `SHA256SUMS.sig`, the signature `ssh-keygen -Y sign` writes with your key, in the namespace `<name>-release`.

The first line puts the name and the version under the signature, so a signed release cannot be passed off as another one. `oskac` builds and hashes the release itself and runs your `ssh-keygen` to sign it, so a key with a passphrase asks for it as `ssh-keygen` does. The name (the file's stem or the package directory's name) must be ASCII letters, digits, `.`, `-` and `_`, starting with a letter or digit. The version, the key and the name are checked before anything is built, and every platform is built before anything is written; the signature is checked with `ssh-keygen -Y check-novalidate` once written; if writing, signing or that check fails, the directory is removed, so a failed release never leaves an unsigned one behind. How your users check a release, and how to add Authenticode or Apple notarization, is in [Releasing an application](releasing.md).

- Success prints nothing, or with `--format=json` one object: `{"directory":"<dir>","name":"<name>","version":"<X.Y.Z>","files":[{"path":"<dir>/<file>","sha256":"<hex>"},...],"checksums":"<dir>/SHA256SUMS","signature":"<dir>/SHA256SUMS.sig","namespace":"<name>-release","diagnostics":[]}`.
- A refusal prints its diagnostics as `check` does, or `{"directory":null,"diagnostics":[...]}` with `--format=json`.

| Exit code | Meaning |
| --- | --- |
| `0` | The release was written and signed. |
| `1` | The checker refused the program, the directory could not be written or already exists (`E0391`), the key is missing, is not an SSH signing key, or could not sign (`E0396`), or the program's name cannot name a release (`E0397`). |
| `2` | The version is missing or is not `X.Y.Z` (`E0395`), or the program uses something the native backend cannot compile yet (`E0371`, `E0390`), or the backend's code would depend on a secret (`E0398`, a bug in `oskac`). |

## `oskac policy`

`oskac policy sign [file] --key <ssh-key>`, `oskac policy verify [file] [--policy-key <public-key>]` and `oskac policy canonical [file]` sign and check an **authority policy** ([ADR 0078](../adr/0078-authority-policy-is-signed-by-a-human-key-and-a-guard-reports-weakening.md)). `file` is `oska-policy.json` in the current directory unless named. A project with no policy key is advisory: nothing here is needed to run `check`, `run` or `build` as before.

- A policy is a JSON object with a `project` (a non-empty string: the package name in the `oska.toml` it covers), a `version`, a whole number from 0 up, and whole numbers (no fractions, exponents or signs) everywhere else. Its **canonical form** is compact JSON in UTF-8 with object keys in byte order and one final line feed, so line ends, indentation and key order do not matter and every platform signs the same bytes. `policy canonical` prints it.
- `policy sign` signs the canonical form with your Ed25519 key by running your `ssh-keygen` (so a key with a passphrase asks for it), in the namespace `oska-policy`, and writes `<file>.sig`. It is the only command that reads a private key (to check it is one, then hands the path to `ssh-keygen`). The signature is written to a temporary file and renamed, so an existing `<file>.sig` is replaced whole. A file that is not a valid policy, a key that is missing or is not a private key, or a failed signing writes nothing and exits with 1.
- `policy verify` checks `<file>.sig` with `std.sshsig`, run by `oskac` itself, against a public key from `--policy-key` or `policy.pub` in the Oska home (`OSKA_HOME`, else `.oska` in the user's home). The default location is outside the workspace, so an agent that writes files cannot swap it; `--policy-key` accepts any path you give it, so give one outside the workspace. It never reads a private key. The last accepted version is remembered per verifying key (its fingerprint) and `project`, not per file path, so an old signed policy copied elsewhere is refused too. It exits with 1 and says why when the key is missing, the policy is unsigned, the file or the signature changed, or the key is not the one that signed.
- The version only goes up: the Oska home remembers the highest version accepted for each verifying key and `project` (`policy/<hash of the key's fingerprint and the project>.version`), and a signed policy with a lower version is refused. The same version and a higher one are accepted; accepting a higher one raises the record. Delete that file to forget it.

With `--format=json`, a refusal is `{"ok":false,"error":"<kind>","message":"..."}` on standard output (kinds: `unreadable`, `invalid_policy`, `key_missing`, `not_a_private_key`, `not_a_public_key`, `unsigned`, `bad_signature`, `wrong_key`, `rollback`, `ssh_keygen`, `unwritable`, `no_home`, `state`, `internal`), and a success is `{"ok":true,"policy":...,"version":N,...}`. A wrong command line exits with 2.

### Policy enforcement

`oskac check`, `run`, `build` and `release` and `profile --main` enforce the policy, and `test --integration` is refused, when a **policy key** is configured: `policy.pub` is in the Oska home, or `--policy-key` or `--policy` is given. With none, they are as before and nothing is enforced; the result of a `--baseline` comparison is **advisory**.

A command other than `check` asks the policy after the program checks and before anything runs or is written, on either backend and with a cached executable too. A refusal is exit code 3 with the same `error: unauthorized: ...` line and `; the program was not run`, `nothing was built` or `nothing was released`, after the diff on standard error. With `--format=json` it is one object with `policy` and `verdict`: on standard error for a run (with `error`), and on standard output for `build` (`"output":null`) and `release` (`"directory":null`). With `--grant`, the [authority grant](#authority-grant) must also be within the policy's `baseline` (and its `grant`, if it signs one); a wider one is `unauthorized`, also for `check`. The run is still limited by the grant.

**`test --integration` is always refused** under a policy key: exit code 3, `error: unauthorized: ...`, no test runs, even when the program is within the policy (with `--format=json`, `{"ok":false,"error":"unauthorized","message":...,"verdict":"unauthorized"}` on standard output). Integration tests use real capabilities (`t.fs`, `t.net`, the clock), and the policy compares no authority of a `test` block, so it cannot cover them. A finer rule, which compares what `test` blocks use, is a follow-up. Until then, run integration tests where no policy key is configured.

**No cached executable** is used under a policy key: `run`, `test`, `build` and `release` neither read nor write native entries of the build cache, since whoever can write the cache folder could plant one. A command without policy flags knows of a key only by `policy.pub` in the Oska home.

**Not gated:** `test` and `profile` without `--integration` or `--main`, which give the program only stand-in capabilities; `verify`, whose tests are such a `test` run; the post-edit hook; and an executable already built, which carries no policy.

The policy's `baseline` key holds what a person approved: an [authority baseline](#authority-baseline), as `--update-baseline` writes it. The program is compared with it by the baseline's rules. A policy without the key approves nothing. To approve a change:

```sh
oskac check --policy=oska-policy.json --update-baseline=approved.json   # read it: this is what you approve
# put its contents under "baseline" in oska-policy.json, set "project" to the
# package name in oska.toml, and raise "version"
oskac policy sign oska-policy.json --key ~/keys/oska-policy
```

A policy covers one **project**. Its signed `project` must equal the package `name` in the `oska.toml` of the checked package directory; otherwise the result is `unauthorized`. A single file and standard input have no name, so no policy covers them: with a key configured they are always `unauthorized`, also a file that is part of a package. Check the package directory instead. (A package without a `name` does not pass `check` at all.) **One gap remains:** the name is in `oska.toml`, which an agent can edit, so an agent that renames the package can still borrow another project's policy that carries that name and is signed with the same key. Use one key per project to prevent this.

The policy file is `--policy=<file>`, else `oska-policy.json` in the package directory, or in the current directory when a file or standard input is checked. A program the verified policy covers passes as before. Otherwise the exit code is 3 and `verdict` is `unauthorized`, standard output shows the diff to sign (a `baseline:` section against the policy), and standard error says why. With `--format=json` the report has a `policy` object just before `verdict`: `status` is `verified` (with `file`, `project`, `version`, `key` and `key_file`) or `unauthorized` (with `file`, `reason`, `widenings` and `sign`, the [authority diff](#authority-baseline) from what is approved to the program).

Beside `project`, `version` and `baseline`, a policy may hold four fields that limit the program, [`permit_weakening`](#approving-a-flagged-change) and [`guard_base`](#the-stop-gate-under-a-policy-key). Changing what any of them covers needs a new signature, and every command that asks the policy says what is past it (in `reason` with `--format=json`). A field of the wrong shape is `unauthorized`.

```json
"approved": {"wire": ["Net"]},
"grant": { "format": 1, "functions": [], "audit": [], "attenuations": [] },
"ceilings": {"HostConnect": "Internal"},
"protected": [{"path": "tests/limits.osk", "sha256": "<64 hex digits>"}]
```

- `approved`: the kinds each dependency's entry in `oska.toml [approved]` may name. A kind covered by a signed one passes. **A policy without the field refuses every approved kind**, so a package with dependencies needs it.
- `grant`: an [authority grant](#authority-grant). The program must stay within it, and so must a `--grant` file given to the same command.
- `ceilings`: the highest classification a function or `[approved]` may name for `HostConnect` and `Connection` (a `Connection` with no entry takes `HostConnect`'s), whatever `baseline` says. Without it, only the baseline bounds a ceiling.
- `protected`: files of the package that must stay byte for byte what was signed. A path is relative to the package directory, written with `/`, and names a regular file. A missing file, a path outside the package, or a symlink at any part of it is refused. The refusal of a changed file names its current `sha256`; `sha256sum <file>` gives the same. The bytes are those in the working tree, so fix line endings in `.gitattributes` if you check on Windows too.

A policy with a top-level field other than `project`, `version`, `baseline`, these four, `permit_weakening` and `guard_base` is refused by `policy sign`, `verify` and `canonical` and by every command that asks the policy, so a misspelled field does not silently sign nothing.

A refusal by one of the four names the field to edit and the edit, on standard error and, with `--format=json`, in `policy.sign_fields` (an array of `field` and `change`); `policy.widenings` lists what is past them too.

It fails closed. A policy that is missing, unsigned, changed after signing, signed by another key or older than one accepted before makes every check `unauthorized`, even of a program that widens nothing, and no flag turns a configured key off. So a key in the Oska home means every project checked by that user needs a signed policy. A key or a rollback state directory (`policy/` in the Oska home) inside the workspace, directly or through a link, is refused, and so is one that cannot be resolved. The workspace is the current directory, the checked directory, a repository or package that holds either, and whatever sits directly in any directory above either (so `--policy-key=../own.pub` is refused with no `.git` or `oska.toml`). The home directory and the file system's root are excepted. So keep the key in the Oska home, or in a directory of its own that is not above the project. What this cannot detect: a key elsewhere that the agent can write, such as in a sibling directory of a project with no `.git` above both, directly in the home directory, or anywhere else your user account can write. A check result is never taken from the build cache.

The gate is only as strong as the key's custody and the command that runs it: keep the private key where the agent's tools cannot read it, and run the check, with its environment (`OSKA_HOME`, `HOME`) and flags, from a place the agent cannot edit, such as CI. `--grant`, `--baseline` and [`--guard`](#weakening-guard) still apply beside the policy. The baseline rules do not fail on a changed attenuation root: a broader one, such as `restrict_to("data")` changed to `restrict_to("/")`, is listed in the diff but does not widen the authority, so **the policy does not catch it**. Review `new_attenuations` yourself.

**Audit sites are signed by their text.** With a policy, `--update-baseline` adds `digests` to each audit entry: the SHA-256 of the function, method or item that holds each site (its tokens and line breaks, not its comments). Under a policy key, a site outside a `test` whose item is not the one signed is `unauthorized` (`changed_audit_sites` in the diff), even though its count did not change, and so is one signed with no digest: write the baseline with `--policy` (or with `policy.pub` in your Oska home). Any edit of such a function needs a new signature. **Only the item that holds the site is digested**: changing a helper that validates for it, a caller of it or a `const` it uses is not detected, even when that changes what reaches the site. Baselines with no `digests` still read, and `--baseline` and `--grant` compare counts only.

#### Key custody, rollback and the advisory label

- **Custody.** Keep the private key where the agent's tools cannot read it: another machine or an offline drive, with a passphrase. A security-key (`sk-ssh-ed25519`) key is not supported. Do not leave it unlocked in an SSH agent that the coding agent can reach, since it could then sign through it. Copy only the public key to the machines that verify.
- **Replacing a key.** Keys do not expire and there is no revocation list. If a key may be stolen, make a new one, sign the policy again and replace `policy.pub` (or `--policy-key`) everywhere.
- **Rollback.** The record of the highest accepted version is in the Oska home of the machine that verifies. A machine with no record, such as a fresh CI runner, accepts any older signed version.
- **Advisory.** With no policy key configured nothing is enforced. A `--baseline`, `--update-baseline` or `--grant` result (of `check`, `run` or `profile --main`) is labelled `advisory`: it informs a reviewer and stops nobody who can write the files. `verify --baseline` asks no signed policy, so it is always advisory.

The [threat model](threat-model.md#approvals-the-signed-policy-and-the-guard) says what these controls do not cover.

## `oskac audit`

`oskac audit [path] [--format=json]` lists every package the package in `path` (the current directory with none) depends on, directly or not, with its version, its own authority (counted over its `pub` items, as the lockfile records it) and each approval that reaches it: the `[approved]` array of every direct dependency whose subgraph holds the package, and whether that array covers its authority. It checks the package first, as `oskac check` does, and refuses with the diagnostics, such as a widening below an approved dependency (`E0430`), when there are any. The cached packages are verified against `oska.lock` (`E0428`), and `audit` never writes the lockfile or the cache. A package with no dependencies prints `no dependencies`. It then lists each `Declassify.lower` call of the package (ADR 0029), as `path:line:column in `function`: lower`, under `declassification sites:`; the JSON has them in a `declassifications` array. Each lowers a classification, so review each one.

```text
github.com/acme/netio@1.0.0
  authority: Net
  approved by `wire`: Net (covers)
github.com/acme/wire@1.0.0
  authority: pure
  approved by `wire`: Net (covers)
```

With `--format=json` it prints one JSON object on one line, `{"dependencies": [...]}`, each entry with `package` (the URL), `version`, `authority` (sorted kinds, `[]` for a pure package) and `approvals`, a list of `{"alias", "approved", "covers"}`. Exit code 0 when it lists them, 1 when the package is refused, 2 for a usage error, such as a file instead of a directory.

## `oskac fmt`

`oskac fmt [path] [--check] [--format=json]` rewrites a source file, or every `.osk` file under `src/` and `tests/` of a package (the current directory with no path), into the one canonical style. It lists each file it changed on standard output, one path per line. `target/` and dependencies are not looked at.

- `--check` changes nothing and lists the files that are not formatted. Exit code 0 when all are formatted, 1 when some are not.
- `oskac fmt -` reads one module on standard input and writes the formatted text to standard output (with `--check`, nothing is written and the exit code says whether it was formatted). `--format=json` is a usage error with `-`.
- A file with a syntax error is refused with the diagnostics `oskac check` prints, and left untouched. A file the formatter cannot format, a symlink (a file, or a directory under `src/` or `tests/`) and a file that cannot be read are refused too. Exit code 2 when any file is refused, whatever else happened.
- A file is written to a new file beside it that then replaces it in one step, as `oskac fix` writes, and never through a symlink. When the write fails the original is untouched.
- `--format=json` prints one line: `{"check": <bool>, "formatted": [paths], "unchanged": [paths], "refused": [{"path", "error", "diagnostics"}]}`. With `--check`, `formatted` lists the files that are not formatted.

## `oskac fix`

`oskac fix [path] [--dry-run] [--placeholders] [--release] [--format=json]` applies the fixes that are safe to apply automatically to a file or package, as `check` takes them. With `--release` each check is the release check, so the release check's `machine` fixes are applied too, such as removing `dbg` (`E0216`) and an unused parameter of `main` (`E0296`). It checks the program, applies the fix of the first diagnostic, in the order `check` reports them, whose applicability is `machine`, checks again, and repeats until no such fix is left. With `--placeholders` it applies `placeholders` fixes too, such as `match` arms whose body is `todo()`, which compile but are left to fill in. It never applies a `maybe` fix or a suggestion. It stops early when a fix leaves its own diagnostic in place, which it then undoes, or after 100 rounds.

The fixes are made in memory. At the end, each changed file is written once, replacing the old file in one step. Nothing is written, and the command says which rule refused it in an `error:` line on standard error, when:

- a fix edits a file that is not one of the checked program's, the file itself or the package's modules and manifest, or its edits overlap or fall outside the file;
- the fixed program would still hold text the parser cannot read (a syntax error, ADR 0066): a fix is written only if the file parses clean after it, so a file that stays broken, with a fix available elsewhere in it, is left byte-identical;
- a file is a symlink, or is reached through one: no file is read or written through a symlink;
- a file changed on disk while `oskac fix` ran;
- the fixed program's authority is wider than the starting program's, by the rules of the [authority baseline](#authority-baseline): a function gained a capability, a function stopped being pure, a new function reaches a capability no function did, or an audit site was added. The starting program is compared once every module parses, since a module that does not parse has no authority report. So a fix applied before every module parses is never checked for widening, by this rule or any other: only the fixes after that point, and the program they leave, are compared with the starting authority.

Two short windows remain in the write. A file is re-read to see whether it changed on disk, then replaced in a later step, so an edit made in between is lost. On Windows the file is looked at by path and then renamed, so a change between those two steps is not caught either. Neither window is closed; a file you edit while `oskac fix` runs may lose the edit.

Human-readable output: one line per applied fix on standard output, as ``app.osk:2:24: fixed E0005: remove `;` ``, then with `--dry-run` a unified diff of each file, and the diagnostics that remain on standard error as `check` prints them.

| Exit code | Meaning |
| --- | --- |
| `0` | No diagnostic remains. |
| `1` | Diagnostics remain, a file cannot be read, or writing was refused. |
| `2` | Usage error. |

## `oskac hook`

`oskac hook claude --event=post-edit` is the check-on-edit hook for Claude Code, so that the hook runs the same on Linux, macOS and Windows with no shell script. Claude Code's settings call it after an edit, and it reads the hook's JSON from standard input: `tool_input.file_path`, and `cwd` to resolve a relative path.

- For a `.osk` file or an `oska.toml`, it checks what `oskac` finds for the file as `check` does, without `--release`: a module of a package is checked with its package, and any other file alone. Any other file is ignored, with no check. A file is never read through a symlink: a `.osk` file that is one is refused with `E0411`, as a symlink in a package is.
- With no diagnostic it prints nothing. With diagnostics it writes to standard error one line each, `path:line:column: error[CODE]: message`, at most 20, then `and N more`, then, when some have a `machine` fix, how many and the `oskac fix` command that applies them. Paths are written from `cwd`.
- With `--format=json` it writes one JSON object on one line instead: `event` (`"post-edit"`), `target`, `diagnostics` (at most 20, each in the shape `check --format=json` gives it, with `line`, `column`, `severity`, `url` and `fix`), `more` (how many were left out), `machine_fixes`, and `fix_command` (the `oskac fix` command, or `null` when no diagnostic has a `machine` fix).
- It reads its input and the program's files, writes no file, starts no program and opens no network connection. The one exception is [the Stop gate under a policy key](#the-stop-gate-under-a-policy-key), which runs `git` and records the accepted policy version in the Oska home.

`oskac hook claude --event=stop [targets...]` is the Stop gate: Claude Code's settings call it when the agent tries to finish, and the agent cannot finish while the release check or a test fails. It reads `cwd` from the hook's JSON.

- The targets are the ones named, each a path from `cwd`, such as a package directory or a `.osk` file. With none, it takes the package in `cwd` if that is one; otherwise every package, and every `.osk` file outside a package's `src/`, beneath `cwd`, skipping hidden directories and following no symlink. Name the targets in the hook's settings when a project holds `.osk` files that are broken on purpose.
- For each target it runs `oskac check --release` and, when that is clean, `oskac test` without `--integration`, on the interpreter and in-process: a test gets only stand-in capabilities, so the gate never touches the real file system, clock or network.
- With any diagnostic or failed test it writes to standard error one line each (`path:line:column: error[CODE]: message`, and `test <name>: path:line:column: error[CODE]: message` for a test), at most 20 of each per target, then `and N more`, and exits with 2. It blocks on every attempt to finish.
- With a [policy key](#policy-enforcement) configured, the gate also asks the policy and runs the weakening guard: see [the Stop gate under a policy key](#the-stop-gate-under-a-policy-key).
- A target it cannot check blocks too: a named target that is not there, a directory beneath `cwd` it cannot read, or a `.osk` file that is a symlink (`E0411`). Each is an `error:` line, every other target is still checked, and the gate exits with 2. It never lets the agent finish on what it could not check.
- With `--format=json` it writes one JSON object on one line instead: `event` (`"stop"`), `targets` (each target that blocks, with `target`, `diagnostics` in the shape `check --format=json` gives them, `more`, `failed_tests`, each a `name` and its `failure` as a diagnostic, and `more_failed_tests`), and `errors` (what could not be read).
- A test run that the interpreter refuses (`oskac test` exits with 2: the program uses something the interpreter cannot run yet) does not block. The gate exits with 0 and tells the user, in a `systemMessage` on standard output, and the agent is told nothing.
- The settings give it a `timeout` in seconds, so that a slow suite cannot stall every turn.

The published settings, `https://oskalang.dev/agent-setup/claude-settings.json`, run each command as `oskac` by name with arguments only: no script and no shell syntax, so the same line works in whichever shell Claude Code uses, on Linux, macOS and Windows. `oskac` must be on `PATH`. The old `.claude/hooks/oska-check.sh` fell back to `$OSKA_HOME/bin/oskac`; the command has no such fallback, so add the installer's `bin_dir` to `PATH` before you enable a hook. A project that saved the script earlier can keep it: the published copy is now one line that calls `oskac hook claude --event=post-edit`.

| Exit code | Meaning |
| --- | --- |
| `0` | Nothing to report. For the Stop gate, also a test run the interpreter cannot run yet, told to the user only. |
| `2` | Diagnostics, handed back to the agent: Claude Code shows standard error to it. For the Stop gate, it blocks the agent from finishing, as does a target it cannot read. |
| `1` | Malformed input, an unknown event, or, after an edit, a file that cannot be read: one `error:` line. Claude Code treats `1` as non-blocking. |

### The Stop gate under a policy key

With a [policy key](#policy-enforcement) configured (`policy.pub` in the Oska home, or `--policy-key` or `--policy` on the hook's command), `oskac hook claude --event=stop` also, for each target that checks clean:

- compares it with the signed policy, as `oskac check` does, and blocks an `unauthorized` one;
- runs the [weakening guard](#weakening-guard) against `guard_base` of that policy and against `HEAD`, and blocks on every entry `permit_weakening` does not permit;
- when it searches for targets itself, searches from the top of the repository of `CLAUDE_PROJECT_DIR` and of `cwd` (with no `CLAUDE_PROJECT_DIR`, the outermost and the nearest repository around `cwd`; the home directory is never one), not from `cwd` alone, which follows the agent's `cd`, and finds the packages beneath a package too. Named targets are paths from `CLAUDE_PROJECT_DIR` when it is set;
- when it searches for targets itself, blocks for a package (an `oska.toml`) that `guard_base` holds beneath the project and that is gone or hidden, and, with no target left, for a repository whose history has Oska source there.

It runs `git` with no transport allowed, no lazy fetch, no hooks and no file system monitor, so the repository's configuration cannot make it run a command; a partial clone that lacks an object of the base blocks.

`guard_base` is the full id (40 or 64 lowercase hex digits) of a commit a person reviewed, such as `git rev-parse main` gives. It is in the signed policy because whoever can write the workspace can commit and move any ref, but cannot sign another id. A branch name or a short id is refused, and so is a policy without the field: the gate blocks. Raise it when you sign the next version, after reviewing what changed since, and drop the `permit_weakening` entries it covers. The base needs `git`, a repository whose work tree is the directory that holds `.git` (a `core.worktree` elsewhere is refused), and the package's sources in that commit, so a new package blocks until a person signs a base that holds it.

**What it cannot detect:**

- A test or contract added after `guard_base`, then removed **and committed**. Only `HEAD` and `guard_base` are compared.
- A package added after `guard_base` and removed whole.
- History rewritten in `.git/objects` where no base is read: the guard hashes every commit, tree and blob of a base again and refuses one that does not match its id, but the search of all refs for Oska source (with no target left) reads history unhashed.
- Everything removed together with the repository (`.git`), which leaves the gate nothing to compare with. With named targets, a missing one still blocks.
- Sources and the policy removed, with the only commits that held them made unreachable, for example by moving to an orphan branch, deleting the old refs and expiring the reflogs. With no policy left, the gate does not know `guard_base`, and no ref or reflog shows that there was Oska source, so it finds nothing to check.
- A hook that does not run: whoever can edit the hook's settings, `PATH` or environment can turn it off. Run `oskac check --guard` in CI too.

With no key the gate is as described above, runs no guard, and approves nothing.

## Platform support

| Host | `oskac run`, `oskac test` | `oskac build` |
| --- | --- | --- |
| aarch64 Linux | Native: compiled, then run | aarch64 Linux executable |
| x86_64 Linux | Native: compiled, then run | x86_64 Linux executable |
| Apple silicon macOS | Native: compiled, then run | aarch64 macOS executable |
| Intel macOS | Native: compiled, then run | x86_64 macOS executable |
| x86_64 Windows | Native: compiled, then run | x86_64 Windows executable (`.exe`) |
| Any other | Interpreter | aarch64 Linux executable |

On every supported platform, `run` and `test` compile the program as `build` does, for the host, and run the executable, which is 40 to 120 times faster on program logic, such as loops, lists and calls (see the [benchmark](../design.md#native-backend-benchmark)). `--interpret` runs the interpreter instead, to compare the backends when a native result looks wrong. A program the native backend cannot compile yet is an error, not an interpreter run (the parity gate). Either way the output, the reports and the exit codes are the same: the two backends are held to it by the differential suite.

- The executable is written to a new private directory under the temporary directory (`TMPDIR`, else `/tmp`): a random name, created with mode `0700`, never reused, so no other user can replace or read it. It is removed as soon as the program has started, or for `test` once every test has run.
- The parity gate: a program the native backend cannot compile yet is refused with `E0390`, as `build` refuses it, with the same diagnostic and exit code 2, and nothing runs. With `--format=json`, `run` prints it as one JSON object on stderr, and `test` in its report on stdout, `{"tests":[],"diagnostics":[...]}`. For `test`, the diagnostic is at the construct in the test that the backend refuses, since `build` compiles no tests. `--interpret` still runs it on the interpreter. A program the interpreter cannot run either, such as one that imports a module with no runtime (`E0371`), gets the interpreter's refusal.
- If the executable cannot be written or started, for example because the temporary directory is mounted `noexec`, the command fails with `E0391`. Set `TMPDIR` to another directory or use `--interpret`.
- On Linux, the glibc build and the musl build of `oskac` (see [the two Linux builds](install.md#the-two-linux-builds)) behave the same in every row of the table, and build the same bytes. The musl build compiles, and runs the interpreter, more slowly; the executables it builds run at the same speed.
- A macOS executable is ad-hoc signed by `oskac`: it runs on a Mac, but Gatekeeper refuses it after a download. To distribute one, sign it with your Developer ID and notarize it: see [Signing and notarizing for macOS](macos-signing.md).

## `oskac new`

`oskac new <name>` lays out a new package in the directory `<name>`, under the current directory, so that nobody writes the layout from memory:

- `oska.toml`, with `name = "<name>"` and `version = "0.1.0"`;
- `src/main.osk`, a `main` that prints a greeting, with two tests; or, with `--lib`, `src/lib.osk`, a `pub` function and its test, and no `main`;
- `AGENTS.md` and `CLAUDE.md`, the [agent-setup](agent-guide.md#files-for-agents) templates the site publishes, byte for byte. They are built into `oskac`, so `oskac new` works offline. `--no-agent-files` leaves both out.

The package passes `oskac check --release` and `oskac test` as written, and a program's `main` uses the one capability it takes, `Stdout`, so it starts with no unused authority. In the package, `oskac run` prints `Hello, world!`.

`<name>` must be a valid package name, as the manifest's `name` is: snake_case, lowercase letters and digits in words joined by single underscores, starting with a letter. The directory may not exist yet, or be empty; anything else is refused. A refusal writes nothing and exits with 1, printing `oskac new: <reason>` to standard error, or `{"ok":false,"error":"<code>","message":"..."}` with `--format=json`, where the code is `invalid_name`, `not_empty` (a directory with something in it), `exists` (a file, or a symlink, in the way) or `io` (the file system refused). Each file is created new, never written over one that is there, and an empty directory is looked at again just before the first file is written. If the file system refuses a write partway through, `oskac new` removes the files and directories it made in that run, and never anything that was there before, then refuses with `io`.

On success it prints the files it wrote and exits with 0. With `--format=json` it prints `{"ok":true,"directory":"demo","files":["oska.toml","src/main.osk","AGENTS.md","CLAUDE.md"]}`, the files in the order they were written, relative to the directory. No name, or more than one, is a usage error (exit code 2): it prints the usage text to standard error, or `{"ok":false,"error":"usage","message":"..."}` with `--format=json`.

## `oskac self`

`oskac self info [--format=json]`, `oskac self check [--format=json] [--no-identify]` and `oskac self uninstall [--format=json]` ask `oskac` about its own installation, check it against the signed release index and remove it, without the installer. They read the [install receipt](install.md#the-install-receipt) in the Oska home (`~/.oska`, or `OSKA_HOME`). `info` and `uninstall` make no network connection; `self check` and `self update` are the only commands that do, to `https://oskalang.dev` only, and `oskac` uses the network for nothing else. The [install guide](install.md#update-with-oskac-self-update) has the managed-install rule, rollback, every error code and the residual risks.

`oskac self check` reports the installed and the latest version and whether the running binary is a genuine release, verified against the release key built into `oskac`. It exits 0 whether or not an update exists. It installs, replaces and deletes nothing; its only write is raising the receipt's `index_serial` after a verified check, and it raises the receipt found in the Oska home even when the running binary is not the managed one (the serial memory is shared). `--no-identify` skips the comparison of the binary's SHA-256 with the release's signed `SHA256SUMS`. The JSON fields, the identity states and the error codes are in [Check with `oskac self check`](install.md#check-with-oskac-self-check). `oskac self update [--version X [--allow-downgrade]]` replaces this `oskac` with the latest release, or with release `X`, after the update checker has verified the signed index, the `SHA256SUMS` signature, the binary's SHA-256 and the version the new binary reports, and only on a managed install (one the installer put in place and recorded in the receipt, at the path of the running `oskac`); any other install is refused with `unmanaged_install` before any network use. It prints `updated`, `current` or `downgraded` (`--format=json`: `ok`, `action`, `from`, `to`, `index_serial`, `site`, `warnings`, and `source` with `--rollback` (`downloaded` or `kept`) and `kept_previous` with `--keep-previous` (`{"version","path","sha256"}`, or `null` when nothing was kept)). A release older than the installed one is refused with `downgrade_refused` unless `--version X --allow-downgrade` names it. `oskac self update --rollback` goes back exactly one version, to the receipt's `previous_version`: with no kept copy it downloads that release from oskalang.dev and verifies it exactly like an install, and reports `downgraded` with `"source":"downloaded"`. `--keep-previous` keeps the binary an update replaces, for that update only, and records its version, path and SHA-256 (from the signed `SHA256SUMS`) in the receipt's `kept_previous`; a rollback from it has the update checker re-hash the file and uses it only if that is the recorded SHA-256 (`"source":"kept"`), otherwise it ignores the copy, warns, and downloads. A failure leaves the installed `oskac` and the receipt as they were. Any other `self` command or flag is a usage error (exit code 2); with `--format=json` it prints `{"ok":false,"error":"usage","message":"..."}`.

`self info` prints the version, the platform (on Linux with the build, `gnu` or `musl`), the canonical path of the running executable, the Oska home and the receipt. With `--format=json` it prints one object: `version`, `platform`, `linux_build` (`"gnu"` for the glibc build or `"musl"` for the musl build, from the target `oskac` was compiled for; `null` on macOS and Windows), `executable`, `oska_home` (`null` with no home), `receipt` (the receipt as parsed, with every field it has, or `null` when there is none or it cannot be read), `receipt_error` (why it cannot be read, else `null`), `receipt_matches` and `digest_checked`. `receipt_matches` is `true` when the receipt's `version` is this `oskac`'s and it lists this executable as a `binary`, by path. `digest_checked` is always `false`: `oskac` does not check the receipt's SHA-256 digests, so it identifies its install by path and version only. It exits with 0.

`self uninstall` applies the rules of the installer's [`--uninstall`](install.md#uninstall) in this process. [The install receipt](install-receipt.md) defines them, for every kind of entry and for each of the three uninstallers. It checks every entry of the receipt before it removes anything, against the places this platform's installer writes each kind, and refuses the whole uninstall if one is elsewhere, or of a kind that installer never writes. Then:

- `binary` and `record` entries (files directly in the Oska home or its `bin` directory) are removed only when the receipt matches this `oskac`, as `self info` reports; otherwise they are skipped and listed in `kept`, and the rest of the uninstall goes ahead. As `oskac` checks no digest, it removes only what it can show unchanged otherwise: the running `oskac` itself, the `version` file while it holds the receipt's version, and the receipt. Any other `binary` or `record` is kept, for the installer's `--uninstall` to remove.
- `hook_script` and `hook_settings` entries (what `install.sh --hook` wrote into a project: the post-edit settings, or the old shell hook from an earlier installer) are removed only if they are byte for byte the published hook files this `oskac` carries; a changed file, or one from another release, is kept. Settings the installer did not create are kept, with a hint to remove the hook from them by hand.
- `profile_line` and `user_path_entry` entries (what `--add-to-path` did) are left to the installer's `--uninstall`: `path_hint` says what to remove, or to run it.
- On Windows the running `oskac.exe` cannot be deleted, so it is moved into the temporary directory and listed under `pending`, with the path it was moved to: delete that file once `oskac` has exited.

Then it removes `bin` and the Oska home if they are left empty, and it never touches `~/.config/oska`. With `--format=json` it prints `{"ok":true,"action":"uninstalled","removed":[...],"kept":[...],"pending":[...],"path_hint":null}`, where each `pending` entry is `{"path":"...","moved_to":"...","note":"..."}`. A refusal removes nothing and exits with 1, printing `{"ok":false,"error":"<code>","message":"..."}` with `--format=json`: `not_installed` (no receipt, or no Oska home) or `unsafe_path` (an entry outside the places the installer writes its kind, of a kind this platform's installer does not write, in a `.config/oska` directory, with `..`, or through a symlink, or a receipt it cannot read).

## `oskac lsp`

`oskac lsp` runs the language server: the Language Server Protocol, version 3.17, over standard input and output, for an editor or a coding agent. It takes no argument and no flag, and it answers until the client sends `shutdown` and `exit`, or closes its input. See the [language server guide](language-server.md) for what it answers and how to set up an editor, including the signed VS Code extension (`oska-vscode.vsix`) and the tree-sitter grammar for Helix and Neovim.

- It reads the files of the packages the client opened, and the client's unsaved text, and writes no file. It opens no network connection, starts no program and never runs the code it reads.
- Standard output holds protocol messages and nothing else. Standard error may hold a short note.
- `initializationOptions` of `{"diagnostics": false}` turns off the diagnostics the server publishes; every other answer stays.

| Exit code | Meaning |
| --- | --- |
| `0` | The client sent `shutdown` and then `exit`, or closed the input. |
| `1` | The client sent `exit` with no `shutdown` before it. |
| `2` | A usage error: `oskac lsp` takes no argument. |

## `oskac cache`

`oskac check`, `run`, `test` and `build` keep their results in a build cache, and reuse a result whose inputs are unchanged instead of checking or compiling again. A reused result is the same as a fresh one: the same output, byte for byte, the same diagnostics and authority report, with `--format=json` too, and the same exit code. The cache is on by default and prints nothing of its own.

- **What is kept.** For `check`, what it printed and its exit code. For `run`, `test` and `build`, the executable the native backend built for each target; the check before it still runs. A refusal (`E0390`), a check with `--baseline`, `--update-baseline` or `--grant`, and a program run on the interpreter are not kept.
- **What makes a miss.** Any change to a module, the manifest, the set of modules, the path the program was named by, the target, an output flag (`--format`, `--release`), or the `oskac` executable itself: the key includes the SHA-256 of the running `oskac`, so a development build never reuses another build's results.
- **Where.** One cache per user, shared across projects and worktrees: `OSKA_CACHE_DIR` if set, else `$XDG_CACHE_HOME/oska` or `~/.cache/oska` on Linux, `~/Library/Caches/oska` on macOS, and `%LOCALAPPDATA%\oska\cache` on Windows.
- **Integrity.** Each entry is written to a temporary file and renamed into place, so concurrent runs never see half an entry, and it carries the SHA-256 of its contents, checked on every read: a damaged entry is a miss, and is rebuilt. Symbolic links in the cache are never followed. On Linux and macOS a cache folder that is a symbolic link, is owned by another user, or is writable by its group or others is refused: `oskac` prints `warning: running without the build cache: <reason>` to standard error and carries on without it.
- **Size.** At most 1 GiB, or `OSKA_CACHE_LIMIT` bytes; the least recently used entries are removed after each write.
- **Off.** `--no-cache` on one command, or `OSKA_CACHE=off` for all of them.

`oskac cache info [--format=json]` prints the cache folder, whether it is used (and why not), its entries, their size, the limit, and the hits and misses counted since it was last cleaned. With `--format=json` it prints `{"location":"...","used":true,"reason":null,"entries":3,"size":49709,"limit":1073741824,"hits":2,"misses":2}`. It makes nothing and exits with 0. `oskac cache clean [--format=json]` removes every entry and the counts, and prints `removed <n> entries (<bytes> bytes) from <folder>`, or `{"location":"...","removed":3,"bytes":49709}`; it leaves a refused folder alone and exits with 1. Any other `cache` command is a usage error (exit code 2).

## `oskac --version` and `oskac --help`

`oskac --version` prints `oskac` and the version on one line, such as `oskac 0.5.0`, then the release of the time zone data that `std.time` uses on a second line, such as `zone data 2026e` (the text `time.zone_data_version()` returns), and `oskac --help` prints the text at the top of this page. Both also answer to the short forms `-V` and `-h`. With `--format=json`, `--version` prints a JSON object instead: `{"name":"oskac","version":"0.5.0","zone_data":"2026e"}`.

## Output formats

### Diagnostics

Every message about a program has one shape, whichever command produced it:

```json
{"code":"E0210","message":"...","path":"app.osk","span":{"start":7,"end":13},"line":1,"column":8,"end_line":1,"end_column":14,"severity":"error","url":"https://oskalang.dev/codes/E0210","fix":{"message":"declare it `cap struct`","edits":[{"span":{"start":0,"end":0},"replacement":"cap "}],"applicability":"machine"},"related":[],"suggestions":[]}
```

- `code` is stable. Tools should match on it, never on `message`. Codes starting `E00` are lexical, `E01` syntax, `E02` and `E03` the checker (except `E037` and `E038`, runtime refusals, and `E039`, build and release), and `E04` mostly packages. `P` codes are panics.
- `path` is the file the diagnostic is in: package-relative in a package, as given on the command line for a single file.
- `span` is a range of UTF-8 byte offsets, `start` included and `end` excluded.
- `line` and `column` are where `span` starts, and `end_line` and `end_column` where it ends, all 1-based and counting characters, as the human output's `path:line:column` does. They describe `span` and never replace it. A diagnostic about the run rather than a place in a file (`E0391`, `E0392`) has no `path`, and none of these four.
- `severity` is `error`, or `note` for a message that refuses nothing, such as the native backend handing a program to the interpreter.
- `url` is the code's page on the documentation site.
- `fix` is present when the checker offers a repair. Each edit replaces the bytes of `span` with `replacement`, in the diagnostic's file, or in the file the fix's own `path` names when it has one. Apply the edits of one fix from the end of the file to the start, so earlier offsets stay valid. A fix can be absent, and when it is, the repair needs judgment.
- `applicability` says how safe a fix is to apply without reading it: `machine` when it is certainly right, `maybe` when it is probably what was meant but a guess, such as the closest name to an unknown one, and `placeholders` when the program checks afterwards but code is left to write, such as `match` arms whose body is `todo()`. Each code's fix has one applicability, or a rule that picks it by the situation the fix is offered in, which `oskac explain` and the code's page give; a diagnostic's `fix` always says which it is. The human output marks the uncertain ones as `fix (maybe):` and `fix (placeholders):`.
- `related` lists other places the diagnostic is about, each with a `message`, `path`, `span`, `line` and `column`, such as a name's first definition, the trait's declaration of a method, or the module an import looked in. It is filled only where the checker knows the place, and is often empty.
- `suggestions` is where repairs that are plausible but uncertain go, in the shape of a `fix` with the applicability `maybe`. No tool applies them automatically. It is empty for every code today.
- `frames` and `frames_omitted` come last, on a panic (`P` codes) only. `frames` is the call stack at the panic, innermost first: each frame is `{function, path, span, line, column}`, the function that was running and where it was, which for the first frame is the panic's own `span` and for each other the call it made. A function is named as code in its module names it; a closure as `<closure in f>`, after the function it is written in; the body of a test as `test "name"`. A frame that cannot be placed in a file has `path`, `line` and `column` `null`. At most 20 frames are listed, and `frames_omitted` counts the rest, so the report of runaway recursion (`P0021`) stays short. Native code and the interpreter report the same frames. The one exception is `P0021` when the interpreter's own host stack runs out before calls nest 50,000 deep, which can happen in a debug build of `oskac`: then its `frames_omitted` counts fewer frames left out. The human output lists them under the panic's line, one `    at function (path:line:column)` each, then `    ... n more frames` when some were left out.

The format only grows. No field is renamed, retyped or given a new meaning, a code whose diagnostics have no `fix` gains one only by a recorded decision (a spec or an ADR), and any other new uncertain repair goes into `suggestions`, never into `fix`. A consumer must accept values of `severity` and `applicability` that are not listed here, and fields it does not know.

### `check --format=json`

One object on standard output, produced even when there are diagnostics:

```json
{
  "diagnostics": [ ... ],
  "functions": [
    {"name":"vouch","authority":["Stdout"],"via":[{"param":"io","capabilities":["Stdout"]}],"pure":false}
  ],
  "audit": [
    {"function":"vouch","kind":"assume_trusted","span":{"start":126,"end":147}}
  ],
  "attenuations": [
    {"function":"main","method":"restrict_to","span":{"start":88,"end":112},"source":"FsRead","result":"DirRead","root":"docs"}
  ],
  "contracts": [],
  "contract_counts": {"runtime-checked":0,"proved":0,"counterexample":0},
  "verdict": "ok"
}
```

- `diagnostics`, in source order.
- `contracts`: each `requires` and `ensures` clause, with its function, `kind`, `span` and `status`; `contract_counts` counts them by status. The statuses are `runtime-checked`, `proved` and `counterexample`. Only `runtime-checked` is produced today; the other two are reserved for a prover that does not exist yet. A trait's contracts are listed once, on the trait method. See the [checker report](../checker.md).
- `functions`: one entry per function and method, in source order. `name` is the function's name, `Type.method` for a method of an inherent `impl`, or `<Type as Trait>.method` for one of `impl Trait for Type`, with a generic trait's arguments, as in `<AppError as From<IoError>>.from`, and a generic type's arguments, as in `<Pair<Int> as Show>.show`; in a package `pkg.` and the module path come first, as in `pkg.util.text.shout` or `pkg.main.main`, and a method is named by its type's module. No two entries share a name. `"pub":true` marks a function declared `pub`. `authority` lists the built-in capabilities it can reach, in order of first appearance. `via` lists each capability-bearing parameter and what it supplies, with a method's receiver as `self`; a parameter whose type is or holds a bounded type parameter is listed too, naming it in `generics`. `pure` is `true` when `via` is empty.
- `audit`: every audit site, in source order. `function` is the function it is in, named as for an attenuation, `kind` is `assume_trusted` for a trust assertion, `expose` for a secret exposure, `lower` for a `Declassify.lower`, `scope_sched` for a `scope(sched)`, `scope_in_order` for a `scope` with no `Sched` that spawns a task that captures a capability, or `store_mode_sealed`, `store_mode_authenticated`, `store_mode_plain` or `store_mode_computed` for a store opened with a mode, and `span` covers the whole call (the whole block, for a scope). `scope_in_order` is a note, not an error: that task runs in spawn order, and holding a `Sched` (`scope(sched)`) is what lets it run in parallel (ADR 0046). A scope of tasks that capture no capability has no site.
- `attenuations`: every call that narrows a capability, in source order. `function` is the function it is in (`test "<name>"` for a test block, with the name written as an Oska string, or `test at line <n>` when the name is empty), `method` is `restrict_to`, `restrict_to_file`, `restrict_to_loopback`, `read_only`, `write_only`, `connect_only`, `listen_only`, `limit`, `with_lock`, `scope` or `inbox`, `source` and `result` are the capability kinds (or `std.store` handles) before and after, and `root` is the string the capability is restricted to, or `null` when the method takes no root or the root is computed at runtime. `span` covers the whole call.
- `verdict`: always the last key. `ok` with exit code 0, `diagnostics` with exit code 1, `widened` with exit code 3 when the program checks but a comparison of its authority with `--baseline` or `--grant` fails (a function widened or became impure, a new audit site, or a new kind), `weakened` with exit code 3 when the [weakening guard](#weakening-guard) reports something, or `unauthorized` with exit code 3 when a [policy](#policy-enforcement) does not cover the program, which wins over the other two. With `--baseline` or `--grant`, `authority_diff` comes just before it, then `policy` when there is one; with `--guard`, the `weakening` array comes first, then `policy` when there is one. An `error:` that stops the check, such as an unreadable file, baseline or grant, prints no check object.

A parse error is reported alone, with empty `functions`, `audit` and `attenuations`.

### `test --format=json`

```json
{"tests":[{"name":"adds","status":"passed","duration_ms":2,"failure":null}],"passed":1,"failed":0,"skipped":0,"diagnostics":[]}
```

`status` is `passed`, `failed`, or `skipped`. `duration_ms` is an integer, how long the test took in whole milliseconds, rounded down: natively, the test's process from start to exit, process start included; with `--interpret`, the test's run on a fresh interpreter, in-process. A skipped test has 0. It varies from run to run. `failure` is a diagnostic object or `null`; `"seed":n` follows it for a test that used `t.sched`. With `--filter`, `"filtered":n` follows `skipped`: the number of tests the filter left out. With `--update`, `"snapshots"` follows those: the snapshots written, each `{"path":"snapshots/lib/shows evens.snap","status":"new"}`, its `/`-separated path from the package's directory or the file's, and its `status` `new` or `changed`.

### `run --format=json`

The program's output is unchanged. Each diagnostic or panic is one JSON object per line on standard error. A program refused for going past its `--grant` prints its diff and its error the same way, as one `{"authority_diff":{...},"verdict":"widened","error":"..."}` line (see [authority grant](#authority-grant)).

### `fix --format=json`

One object on standard output:

```json
{
  "applied": [
    {"code":"E0005","message":"remove `;`","path":"src/main.osk","applicability":"machine"}
  ],
  "files": ["src/main.osk"],
  "diagnostics": [],
  "rounds": 1,
  "written": true
}
```

- `applied`: the fixes applied, in order, each with its diagnostic's `code`, the fix's `message`, the `path` of the file it edits, and its `applicability`. Empty when writing was refused.
- `files`: the files written, or that `--dry-run` would write, with paths as `diagnostics` gives them.
- `diagnostics`: what remains, in the full diagnostic shape: in the fixed program, or in the program on disk when writing was refused.
- `rounds`: how many fixes were applied and checked, a fix that was undone included.
- `written`: `true` when the files were written; `false` with `--dry-run`, or when nothing changed or writing was refused.
- `diff`, only with `--dry-run`: one `{"path","diff"}` object per file in `files`, with its unified diff.

## Diagnostic codes

Every code has an entry with its meaning, a program that fails with it, and the same program fixed. The entries are in the checker notes, for [syntax codes](../checker.md#syntax-diagnostic-codes) (`E00xx`, `E01xx`) and [checker and package codes](../checker.md#diagnostic-codes) (`E02xx` to `E04xx`), and in the [runtime notes](../runtime.md) (`E037x` to `E039x`, `E0438`, `E0442` and the `P` codes), and `oskac explain` prints them offline. The documentation site has a page for each at `/codes/E0300`, an index of them at `/codes/`, and all of them as data in `/codes.json`. For symptoms and their fixes, see [troubleshooting](troubleshooting.md).

## `oskac context`

`oskac context [path] --function <name> [--json]` lists what is in scope in one function, so you write against real names: its parameters and locals with their types, the items and imports of its module, the prelude and `std` names it can use, the capabilities it holds with their ceilings, the contracts that apply (its own and its callees'), and each `todo()` in it with the type it must give. `path` is a file or a package directory, as for `check`.

```sh
oskac context src/main.osk --function report --json
```

`oskac context [path] --at [file:]<line>:<col> [--json]` gives the same for the function that holds a position (line and column count from 1; give the file for a package of several files), with only the names in scope there: a `let` below the position, or in a block that has closed, is not listed.

```sh
oskac context src/main.osk --at 16:22 --json
```

It only reads: it writes no file (not `oska.lock`), runs nothing and uses no network. It works on a program with errors, and prints the same bytes on every run. `--json` is the same as `--format=json`. An unknown function exits with 2 and names the closest one. The shape is in the [checker reference](../checker.md#agent-queries).

## `oskac obligations`

`oskac obligations [path] [--json]` lists what is still open before `oskac check --release` passes: each `todo()` with the type it must give, each unused capability that `--release` refuses (`E0296`, `E0297`), each missing `match` arm, each `dbg(...)` call, and any other error of the release check. Each entry has a kind, a span and a next step. The list is empty exactly when `oskac check --release` passes on the same files. It exits 0 whether or not anything is open: read the list, and use `check --release` as the gate.

```sh
oskac obligations src/main.osk --json
```

It only reads, as `oskac context` does. A next step never suggests `assume_trusted` or `Declassify` (ADR 0079). The shape is in the [checker reference](../checker.md#oskac-obligations-path---json).

## `oskac explain-type`

`oskac explain-type <Type> [path] [--json]` says what a type is, so you call a method that exists and use the type safely: its definition, its fields or variants, its methods and the traits it implements, whether it is a capability and which toolchain capabilities it holds, and how trust and classification flow through each of its fields and variants. It works on the prelude, on `std` and on the types of your program (`path` is a file or a package directory, as for `check`; with none, the package in the current directory, if there is one). A bare name finds a type of your program first, then the prelude, then the primitive types, then `std`; write the module for another (`std.sql.Db`). It is separate from `oskac explain`, which explains a diagnostic code.

```sh
oskac explain-type Note src/main.osk --json
oskac explain-type std.sql.Db --json
```

A name that is no type exits with 2 and gives the closest names (`unknown_type`, with `suggestions`). It only reads: it writes no file (not `oska.lock`), runs nothing and uses no network, and prints the same bytes on every run. The shape is in the [checker reference](../checker.md#agent-queries).

## `oskac effects`

`oskac effects [path] [--function <name>]` prints the authority of the program, or of one function: the `functions`, `audit` and `attenuations` keys of `oskac check --format=json`, as an object of their own, byte for byte the lines the check report has (one code builds both). `--function` takes a name of the report or the end of one, as `context` does. It always prints JSON. It writes no file, runs nothing, uses no network, and works on a program with errors. See the [checker reference](../checker.md#agent-queries).

## `oskac crypto`

`oskac crypto [path] [--baseline=<file> | --update-baseline=<file>] [--today DATE]` prints the **crypto report** of the program: a [CycloneDX 1.6](https://cyclonedx.org/specification/overview/) CBOM (cryptographic bill of materials) of each algorithm and parameter set the program's own code can reach through the static call graph (ADR 0062). Each algorithm is a `cryptographic-asset` component with its `primitive`, `parameterSetIdentifier` and `nistQuantumSecurityLevel` (0 for an algorithm a quantum computer breaks), its call sites as `evidence.occurrences`, and two properties: `oska:quantum-status` (`quantum-safe` or `quantum-vulnerable`) and `oska:policy-verdict` (`allowed`, `deprecated` or `disallowed`, by the [`[crypto]` policy](packages.md#writing-crypto) at the date of the check: the system clock's, or `--today`). The metadata names the profile and the date. The report is the same bytes on every run for the same program and date. A policy finding is a verdict in the report, not a failure of the command; any other diagnostic stops it with exit code 1.

`--update-baseline=<file>` writes the report to `<file>`: commit it beside the program. `--baseline=<file>` compares the new report with it and exits with 3 when anything differs: an algorithm added or removed, or its NIST level, quantum status or verdict changed. It prints each difference to standard error (`added Ed25519 (...)`, `removed ML-KEM-768 (...)`, `changed X25519: ... -> ...`). A call site that moves is no difference. Updating the baseline is how a reviewer approves a change. A baseline that is missing or is not a crypto report exits with 2.

## `oskac verify`

`oskac verify [path] [--baseline=<file>] [--json]` answers "is this ready" in one object: the release check (`oskac check --release`), the authority baseline when you pass one, the contract counts by status, and the tests (`oskac test`). Each part has a `status` and the `next` command to run. It adds no rule and never says more than the checker established: a part that did not run says `not-run` with its `reason`, and then the verdict is `incomplete`, not `ok`, with exit code 0 when nothing failed. It takes no base for the [weakening guard](#weakening-guard) (run `oskac check --guard <base>` for that), so a passing program is `incomplete`. The exit codes of failures are `oskac check`'s: 1 for a diagnostic, a failed test or a `counterexample` contract, 3 when the authority went past the baseline (3 wins over 1). It runs your tests, so it runs your program's test code; it writes no file and uses no network of its own. See the [checker reference](../checker.md#agent-queries).

## `oskac explain`

`oskac explain <code> [--format=json]` prints the catalog entry for one diagnostic code: the same entry as that code's page on the documentation site, but offline. A code is written as in a diagnostic, such as `E0300` or `P0004`, in any case.

```sh
oskac explain E0300
oskac explain E0300 --format=json
```

The human-readable entry has the code and its meaning, whether the checker offers a machine-applicable fix for it and what the fix does, a program that fails with the code, and the same program fixed. A code that no program can reach, such as `P0005`, has no example.

With `--format=json` it prints one JSON object on one line, the same object that `/codes.json` holds for the code:

| Field | Value |
| --- | --- |
| `code` | The code, such as `"E0300"`. |
| `message` | What the code means, as Markdown. |
| `machine_fix` | `true` when a diagnostic with this code can carry a machine-applicable fix. |
| `machine_fix_description` | What that fix does, or `null`. |
| `fix_applicability` | How safe that fix is to apply, as a diagnostic's `fix` gives it: `"machine"`, `"maybe"` or `"placeholders"`, or `null`. When it depends on where the fix is offered, this is the name the rule starts with, and `fix_applicability_note` holds the rest. |
| `fix_applicability_note` | The rest of the applicability rule when it depends on where the fix is offered, such as `"on main, maybe elsewhere"` for `E0296` (whose whole rule is `machine on main, maybe elsewhere`); otherwise `null`. A diagnostic's `fix` always says which one applies. |
| `example` | A program that fails with exactly this code, or `null`. |
| `fix` | The same program fixed, or `null`. |

Unlike the other commands, `explain` takes a code and not a file. A code that does not exist is an error with exit code 2. The message suggests the closest code when one is near, as in ``error: unknown diagnostic code `<code>`; did you mean `<closest>`?`` on standard error. With `--format=json` the error is one object on standard output instead: `{"error":"unknown code","code":"<code>","suggestion":"<closest>"}`, with `null` for a suggestion when nothing is near.

## `oskac doc`

`oskac doc [module | item] [--format=json]` prints the API reference: every public item of the prelude and of the `std` modules it lists (`std.math` and `std.embedded` are not in it yet). It is the same reference as the `/api/` pages of the documentation site, but offline. It reads only the toolchain's own sources, built into `oskac`, and writes only to standard output. `std.rt`, the runtime's system-call layer, is not user API and is left out.

```sh
oskac doc                      # everything
oskac doc std.sql              # one module
oskac doc List                 # a type and its methods
oskac doc List.push            # one method
oskac doc std.sql.connect      # an item, with its module
```

An item is a function, a struct, an enum, a trait, a built-in capability, a method of a type or trait (`List.push`, `Eq.eq`), or an `impl Trait for Type` (`Display for IoError`). A method that impls of one type with different type arguments share is named with its impl's type, as `Secret<U8>.rotl` and `Secret<U32>.rotl`, so each has its own entry and URL; `oskac doc Secret.rotl` lists them all. For each, the reference gives:

- its signature, as the source declares it, on one line, without private fields;
- its authority, in the authority report's words: `pure`, or each capability-bearing parameter with what it supplies, as `FsRead (self)`. A type names the capabilities a value of it carries;
- whether it runs: an item of `std.sql`, `std.proc` or `std.llm` checks but does not run (see [What works today](what-works-today.md));
- its description: the block of `//` comment lines directly above it in the source, with no blank line between. This is a reading convention of the toolchain's sources, not syntax.

A module or item the reference does not have is an error with exit code 2: ``error: the reference has no module or item named `<name>`; ...`` on standard error, or with `--format=json` the object `{"error":"unknown item","item":"<name>"}` on standard output.

### `doc --format=json`

With `--format=json` it prints `{"items": [...]}`, one object per item and per line, in the order the text lists them. This shape is stable; `/api.json` on the documentation site holds the whole reference in it.

| Field | Value |
| --- | --- |
| `module` | `"prelude"`, or the module's path, such as `"std.sql"`. |
| `name` | The item's name: `"connect"`, `"List.push"`, `"Secret<U8>.rotl"`, `"Display for IoError"`. Each module also has one item of kind `module`, named by its path, whose `description` describes the module. |
| `kind` | `"module"`, `"fn"`, `"struct"`, `"enum"`, `"trait"`, `"capability"`, `"method"` or `"impl"`. |
| `signature` | The declaration on one line, such as `"pub fn push(var self, item: T)"`. Empty for a module. |
| `description` | The comment above the item, as Markdown, with `\n\n` between paragraphs. Empty when there is none. |
| `authority` | What the item can reach, in the authority report's words, as `"pure"` or `"NetConnect (net)"`. Empty for a module. |
| `runs` | `false` when `oskac run`, `test` and `build` refuse a program that uses it (`E0370` or `E0371`); `true` otherwise. |
| `url` | The item's page and anchor on oskalang.dev, as `"https://oskalang.dev/api/prelude.html#listpush"`. |
