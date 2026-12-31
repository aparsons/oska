// SPDX-License-Identifier: Apache-2.0
//! The command line: the usage text, the flags and their parser. Which
//! command takes which flag is in `flag_rules.rs`.

use crate::flag_rules::{self, Flag, Mode, MODES};

pub(crate) const USAGE: &str = "\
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
";

/// The flags `oskac` takes, whichever command they are given to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    /// `--format=json`: machine-readable output. Any other `--format=`
    /// means the default, human-readable output.
    pub(crate) json: bool,
    /// `--release`: `oskac check` runs the release check, rejecting `dbg`,
    /// `todo` and unused authority, and `oskac fix` checks as it does.
    pub(crate) release: bool,
    /// `--integration`: `oskac test` runs `#[integration]` tests too.
    pub(crate) integration: bool,
    /// `--seed=<n>`: the seed of every test's `t.sched`, for `oskac test`.
    pub(crate) seed: Option<u64>,
    /// `--workers=<n>`: the most worker threads for tasks, for `oskac run`
    /// and `oskac test`. It beats `OSKA_WORKERS`.
    pub(crate) workers: Option<usize>,
    /// `--interpret`: `oskac run` and `oskac test` use the interpreter
    /// on a host with a native backend too (`native.rs`).
    pub(crate) interpret: bool,
    /// `--coverage`: `oskac test` counts the lines the tests run and ends
    /// its report with a per-function summary (`coverage.rs`).
    pub(crate) coverage: bool,
    /// `--coverage-lcov=<path>`: also write an LCOV tracefile there.
    pub(crate) coverage_lcov: Option<&'static str>,
    /// `--dry-run`: `oskac fix` prints the diff it would write, and
    /// writes nothing.
    pub(crate) dry_run: bool,
    /// `--placeholders`: `oskac fix` applies `placeholders` fixes too.
    pub(crate) placeholders: bool,
    /// `--check`: `oskac fmt` changes nothing and exits 1 when a file is
    /// not formatted.
    pub(crate) check: bool,
    /// `--no-cache`: `oskac check`, `run`, `test` and `build` neither
    /// read nor write the build cache (`cache.rs`).
    pub(crate) no_cache: bool,
    /// `--locked`: `check`, `run`, `test`, `build`, `release` and `audit`
    /// never write `oska.lock`, and refuse a package whose lockfile would
    /// change (`E0435`). The default when `CI` is set and not empty.
    pub(crate) locked: bool,
    /// `--lib`: `oskac new` writes a library, `src/lib.osk` and no `main`.
    pub(crate) lib: bool,
    /// `--no-agent-files`: `oskac new` leaves out `AGENTS.md` and
    /// `CLAUDE.md`.
    pub(crate) no_agent_files: bool,
    /// `--update`: `oskac test` writes new and changed snapshots
    /// (`oska_run::snapshots`) instead of failing on them.
    pub(crate) update: bool,
    /// `--no-identify`: `oskac self check` does not compare this binary with
    /// the release's signed checksums.
    pub(crate) no_identify: bool,
    /// `--fips`: `oskac check` also holds the program to FIPS mode, which
    /// refuses X25519 used alone (ADR 0061, ticket #1374).
    pub(crate) fips: bool,
    /// `--tables`: `oskac lex` prints the lexer's keyword, operator and
    /// literal tables as JSON instead of a file's tokens.
    pub(crate) tables: bool,
    /// `--recover`: `oskac parse` prints the tree of a file with syntax
    /// errors, with an `error` node for each broken item (ADR 0066), and
    /// lists the errors on stderr.
    pub(crate) recover: bool,
    /// `--allow-downgrade`: `oskac self update --version X` may install an
    /// older release.
    pub(crate) allow_downgrade: bool,
    /// `--rollback`: `oskac self update` goes back to the previous version.
    pub(crate) rollback: bool,
    /// `--keep-previous`: `oskac self update` keeps the binary it replaces.
    pub(crate) keep_previous: bool,
    /// `--main`: `oskac profile` profiles `main` with the program's real
    /// capabilities, not its tests.
    pub(crate) main: bool,
    /// `--compare`: `oskac profile <before> <after>` diffs two saved
    /// profiles.
    pub(crate) compare: bool,
    /// `--allow-variable-time`: `oskac build --target wasm32` builds a
    /// program that computes on a secret integer, and notes it (ADR 0047).
    pub(crate) allow_variable_time: bool,
    /// `--embed-compress`: `oskac build` compresses every embedded asset
    /// (ADR 0060, ticket #1172).
    pub(crate) embed_compress: bool,
    /// `--embed-obscure`: `oskac build` obscures every embedded asset
    /// with a key compiled into the binary, raising the cost of a
    /// casual scan; it composes with `--embed-encrypt` (ADR 0060,
    /// ticket #1182).
    pub(crate) embed_obscure: bool,
}

/// A command line, parsed: the command and its operands, the flags, the
/// output path `-o` gives, the target platform `--target` names, and the
/// arguments after `--`, which belong to the program being run. Which
/// command takes which flag is stated in `flag_rules.rs` alone.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CommandLine {
    pub(crate) positional: Vec<String>,
    pub(crate) flags: Flags,
    pub(crate) output: Option<String>,
    /// `--baseline=<file>`: the authority baseline to compare with.
    pub(crate) baseline: Option<String>,
    /// `--update-baseline=<file>`: where to write the authority baseline.
    pub(crate) update_baseline: Option<String>,
    /// `--grant=<file>`: the authority grant to compare with.
    pub(crate) grant: Option<String>,
    /// `--guard <base>`: the git revision the weakening guard compares
    /// with.
    pub(crate) guard: Option<String>,
    /// `--package-cache=<dir>`: the package cache, over
    /// `OSKA_PACKAGE_CACHE` and the Oska home (ADR 0042).
    pub(crate) package_cache: Option<String>,
    /// The name `--event=` gives, for `oskac hook`.
    pub(crate) event: Option<String>,
    pub(crate) target: Option<String>,
    /// `--version <X.Y.Z>`, for a command that takes a version; for any
    /// other, `--version` is the command that prints `oskac`'s own.
    pub(crate) version: Option<String>,
    /// `--key <file>`: the SSH signing key.
    pub(crate) key: Option<String>,
    /// `--policy=<file>`: the authority policy to enforce.
    pub(crate) policy: Option<String>,
    /// `--policy-key <file>`: the public key a policy's signature is
    /// checked with.
    pub(crate) policy_key: Option<String>,
    /// `--filter <substring>`: run only the tests whose names contain it.
    pub(crate) filter: Option<String>,
    /// `--function <name>`: the function `oskac context` and `oskac effects`
    /// describe.
    pub(crate) function: Option<String>,
    /// `--at [file:]<line>:<column>`: the position `oskac context` describes.
    pub(crate) at: Option<String>,
    /// Why `--filter` is missing its substring, empty or repeated, or
    /// `--coverage-lcov=` has no path: a
    /// usage error.
    pub(crate) usage_error: Option<&'static str>,
    /// The run limits (`--max-steps=<n>`, `--timeout=<ms>`,
    /// `--max-output=<bytes>`, `--max-memory=<bytes>`), which only `oskac
    /// run` and `oskac profile` take.
    pub(crate) limits: oska_check::limits::Limits,
    /// Why a limit flag is malformed or repeated: a usage error.
    pub(crate) limit_error: Option<String>,
    /// Every `--embed <path>[=<name>]`, as written, in order (ADR 0060,
    /// ticket #1172).
    pub(crate) embed: Vec<String>,
    /// `--embed-encrypt`'s value: absent when the flag was not given,
    /// empty when it was given with no `=<key-source>`.
    pub(crate) embed_encrypt: Option<String>,
    pub(crate) program_args: Vec<String>,
    /// Every flag given, in order, whether or not its value is good.
    pub(crate) given: Vec<Flag>,
}

impl CommandLine {
    /// Parse `args`, without the executable's own name. A flag may come
    /// anywhere before `--`; anything else is positional.
    pub(crate) fn parse(mut args: Vec<String>) -> CommandLine {
        let program_args = match args.iter().position(|a| a == "--") {
            Some(at) => {
                let rest = args.split_off(at + 1);
                args.pop();
                rest
            }
            None => Vec::new(),
        };
        let mut line = CommandLine {
            program_args,
            ..CommandLine::default()
        };
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            let flag = written(&arg);
            if let Some(taken) = crate::limits::take_flag(&mut line.limits, &arg) {
                line.given.extend(flag);
                if let Err(error) = taken {
                    line.limit_error.get_or_insert(error);
                }
                continue;
            }
            let positionals = line.positional.len();
            match arg.as_str() {
                "-o" => match args.next() {
                    Some(output) => line.output = Some(output),
                    // `-o` with no path: the usage error says what is wrong.
                    None => line.missing_value(arg),
                },
                "--today" => match args.next() {
                    Some(date) => crate::policy_date::given(date),
                    None => line.refuse_usage("--today needs a date after it, such as 2031-01-01"),
                },
                date if date.starts_with("--today=") => {
                    crate::policy_date::given(date["--today=".len()..].to_string());
                }
                "--target" => match args.next() {
                    Some(target) => line.target = Some(target),
                    None => line.missing_value(arg),
                },
                "--version"
                    if line.positional.first().is_some_and(|c| c == "release")
                        || line.positional.as_slice() == ["self", "update"] =>
                {
                    match args.next_if(|next| !next.starts_with("--")) {
                        Some(version) => line.version = Some(version),
                        None => line.missing_value(arg),
                    }
                }
                // Any other command's `--version`, a flag it may not take.
                "--version" => line.missing_value(arg),
                version if version.starts_with("--version=") => {
                    line.version = Some(version["--version=".len()..].to_string());
                }
                "--key" => match args.next() {
                    Some(key) => line.key = Some(key),
                    None => line.missing_value(arg),
                },
                flag if flag.starts_with("--policy=") => {
                    line.policy = value_unless_repeated(&line.policy, &flag["--policy=".len()..]);
                }
                "--policy-key" => match args.next() {
                    Some(key) => line.policy_key = Some(key),
                    None => line.missing_value(arg),
                },
                key if key.starts_with("--policy-key=") => {
                    line.policy_key = Some(key["--policy-key=".len()..].to_string());
                }
                key if key.starts_with("--key=") => {
                    line.key = Some(key["--key=".len()..].to_string());
                }
                // A flag after `--filter` is not its substring.
                "--filter" => match args.next_if(|next| !next.starts_with("--")) {
                    Some(filter) => line.take_filter(filter),
                    None => line.refuse_usage("--filter needs a substring after it"),
                },
                filter if filter.starts_with("--filter=") => {
                    line.take_filter(filter["--filter=".len()..].to_string());
                }
                target if target.starts_with("--target=") => {
                    line.target = target.strip_prefix("--target=").map(str::to_string);
                }
                seed if seed.starts_with("--seed=") => {
                    match seed["--seed=".len()..].parse::<u64>() {
                        Ok(seed) if line.flags.seed.is_none() => line.flags.seed = Some(seed),
                        Ok(_) => line.refuse_usage("--seed is given more than once"),
                        Err(_) => {
                            line.refuse_usage("--seed takes a whole number, such as --seed=7")
                        }
                    }
                }
                workers if workers.starts_with("--workers=") => {
                    match workers["--workers=".len()..].parse::<usize>() {
                        Ok(count) if count > 0 && line.flags.workers.is_none() => {
                            line.flags.workers = Some(count);
                        }
                        Ok(0) | Err(_) => {
                            line.refuse_usage(
                                "--workers takes a positive whole number, such as --workers=4",
                            );
                        }
                        Ok(_) => line.refuse_usage("--workers is given more than once"),
                    }
                }
                // A flag after `--function` is not its name.
                "--function" => match args.next_if(|next| !next.starts_with("--")) {
                    Some(name) => line.function = Some(name),
                    None => line.refuse_usage("--function needs a name after it"),
                },
                // A flag after `--at` is not its position.
                "--at" => match args.next_if(|next| !next.starts_with("--")) {
                    Some(at) => line.at = Some(at),
                    None => line.refuse_usage("--at needs a position after it"),
                },
                at if at.starts_with("--at=") => {
                    line.at = Some(at["--at=".len()..].to_string());
                }
                function if function.starts_with("--function=") => {
                    line.function = Some(function["--function=".len()..].to_string());
                }
                "--json" => line.flags.json = true,
                "--release" => line.flags.release = true,
                "--integration" => line.flags.integration = true,
                "--interpret" => line.flags.interpret = true,
                "--coverage" => line.flags.coverage = true,
                lcov if lcov.starts_with("--coverage-lcov=") => {
                    line.flags.coverage = true;
                    if let Some(path) = lcov.strip_prefix("--coverage-lcov=") {
                        if path.is_empty() {
                            line.refuse_usage("--coverage-lcov needs a path after the `=`");
                        }
                        // `Flags` is `Copy`: the path lives as long as the
                        // process, and the last flag wins.
                        line.flags.coverage_lcov = Some(Box::leak(path.into()));
                    }
                }
                "--dry-run" => line.flags.dry_run = true,
                "--placeholders" => line.flags.placeholders = true,
                "--check" => line.flags.check = true,
                "--no-cache" => line.flags.no_cache = true,
                "--locked" => line.flags.locked = true,
                "--lib" => line.flags.lib = true,
                "--no-agent-files" => line.flags.no_agent_files = true,
                "--update" => line.flags.update = true,
                "--no-identify" => line.flags.no_identify = true,
                "--fips" => line.flags.fips = true,
                "--tables" => line.flags.tables = true,
                "--recover" => line.flags.recover = true,
                "--allow-downgrade" => line.flags.allow_downgrade = true,
                "--rollback" => line.flags.rollback = true,
                "--keep-previous" => line.flags.keep_previous = true,
                "--main" => line.flags.main = true,
                "--compare" => line.flags.compare = true,
                "--allow-variable-time" => line.flags.allow_variable_time = true,
                "--embed" => match args.next() {
                    Some(value) => line.embed.push(value),
                    None => line.missing_value(arg),
                },
                embed if embed.starts_with("--embed=") => {
                    line.embed.push(embed["--embed=".len()..].to_string());
                }
                "--embed-compress" => line.flags.embed_compress = true,
                "--embed-obscure" => line.flags.embed_obscure = true,
                "--embed-encrypt" => {
                    line.embed_encrypt.get_or_insert(String::new());
                }
                encrypt if encrypt.starts_with("--embed-encrypt=") => {
                    line.embed_encrypt = Some(encrypt["--embed-encrypt=".len()..].to_string());
                }
                event if event.starts_with("--event=") => {
                    line.event = Some(event["--event=".len()..].to_string());
                }
                format if format.starts_with("--format=") => {
                    line.flags.json = format == "--format=json";
                }
                // A baseline flag given twice is recorded with an empty
                // file name, which `main` refuses as a usage error.
                flag if flag.starts_with("--baseline=") => {
                    line.baseline =
                        value_unless_repeated(&line.baseline, &flag["--baseline=".len()..]);
                }
                flag if flag.starts_with("--package-cache=") => {
                    line.package_cache = value_unless_repeated(
                        &line.package_cache,
                        &flag["--package-cache=".len()..],
                    );
                }
                // An empty value, a usage error, when it has none.
                "--guard" => {
                    let base = args.next_if(|next| !next.starts_with('-'));
                    line.guard = value_unless_repeated(&line.guard, &base.unwrap_or_default());
                }
                flag if flag.starts_with("--guard=") => {
                    line.guard = value_unless_repeated(&line.guard, &flag["--guard=".len()..]);
                }
                flag if flag.starts_with("--grant=") => {
                    line.grant = value_unless_repeated(&line.grant, &flag["--grant=".len()..]);
                }
                flag if flag.starts_with("--update-baseline=") => {
                    line.update_baseline = value_unless_repeated(
                        &line.update_baseline,
                        &flag["--update-baseline=".len()..],
                    );
                }
                _ => line.positional.push(arg),
            }
            // An argument left positional is not a flag: an operand, or an
            // unknown one.
            if line.positional.len() == positionals {
                line.given.extend(flag);
            }
        }
        line
    }
}

impl CommandLine {
    /// Record `filter`, the substring `--filter` gives, unless it is
    /// empty or a filter was given before.
    fn take_filter(&mut self, filter: String) {
        if self.filter.is_some() {
            self.refuse_usage("--filter is given more than once");
        } else if filter.is_empty() {
            self.refuse_usage("--filter takes a substring that is not empty");
        } else {
            self.filter = Some(filter);
        }
    }

    /// Leave `arg`, a flag with no value, positional, for the usage text
    /// to answer. After a command it is a flag given all the same.
    fn missing_value(&mut self, arg: String) {
        if !self.positional.is_empty() {
            self.given.extend(written(&arg));
        }
        self.positional.push(arg);
    }

    /// Record why a flag is a usage error, if it is not one already.
    fn refuse_usage(&mut self, error: &'static str) {
        self.usage_error.get_or_insert(error);
    }
}

/// The flag `arg` is written as, if it is one.
fn written(arg: &str) -> Option<Flag> {
    let (name, value) = match arg.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (arg, None),
    };
    // Any other `--format=` means the default output, which every command has.
    if name == "--format" {
        return (value == Some("json")).then_some(Flag::FormatJson);
    }
    Flag::ALL.iter().copied().find(|flag| flag.name() == name)
}

impl CommandLine {
    /// The command and mode the line chooses, if it names one. `dispatch`
    /// runs nothing for a line with none.
    pub(crate) fn mode(&self) -> Option<&'static Mode> {
        let positional: Vec<&str> = self.positional.iter().map(String::as_str).collect();
        let mode = match positional.as_slice() {
            ["--version" | "-V"] => &flag_rules::PRINT_VERSION,
            ["--help" | "-h"] => &flag_rules::PRINT_HELP,
            ["lex", ..] if self.flags.tables => &flag_rules::LEX_TABLES,
            ["check", crate::stdin::DASH] => &flag_rules::CHECK_STDIN,
            ["fmt", crate::stdin::DASH] => &flag_rules::FMT_STDIN,
            ["test", ..] if self.flags.integration => &flag_rules::TEST_INTEGRATION,
            ["profile", ..] if self.flags.compare => &flag_rules::PROFILE_COMPARE,
            ["profile", ..] if self.flags.main => &flag_rules::PROFILE_MAIN,
            ["build", ..] if self.target.as_deref() == Some("wasm32") => {
                &flag_rules::BUILD_TARGET_WASM32
            }
            ["hook", ..] => match self.event.as_deref() {
                Some("stop") => &flag_rules::HOOK_CLAUDE_EVENT_STOP,
                Some("post-edit") => &flag_rules::HOOK_CLAUDE_EVENT_POST_EDIT,
                _ => &flag_rules::HOOK,
            },
            ["self", "update", ..] if self.flags.rollback => &flag_rules::SELF_UPDATE_ROLLBACK,
            ["self", "update", ..] if self.version.is_some() => &flag_rules::SELF_UPDATE_VERSION,
            [group @ ("policy" | "cache" | "self"), action, ..] => {
                return MODES
                    .iter()
                    .find(|mode| mode.name.split_once(' ') == Some((*group, *action)));
            }
            [command, ..] => return MODES.iter().find(|mode| mode.name == *command),
            [] => return None,
        };
        Some(mode)
    }

    /// Why the command does not take one of the flags given: one line that
    /// names the first such flag and the commands that take it.
    pub(crate) fn refused_flag(&self) -> Option<String> {
        let mode = self.mode()?;
        let flag = self.given.iter().copied().find(|&flag| !mode.takes(flag))?;
        Some(format!(
            "`oskac {}` does not take {}, which is taken by {}",
            mode.name,
            flag.name(),
            flag_rules::taken_by(flag, mode.name)
        ))
    }
}

/// The value of a flag that takes a file, `value`, or an empty one when
/// the flag was given before (`previous`).
pub(crate) fn value_unless_repeated(previous: &Option<String>, value: &str) -> Option<String> {
    match previous {
        Some(_) => Some(String::new()),
        None => Some(value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandLine, Flag, Flags};

    fn parse(args: &[&str]) -> CommandLine {
        CommandLine::parse(args.iter().map(|a| a.to_string()).collect())
    }

    #[test]
    fn flags_come_anywhere_before_the_program_arguments() {
        let line = parse(&[
            "--integration",
            "test",
            "f.osk",
            "--format=json",
            "--no-cache",
        ]);
        assert_eq!(line.positional, ["test", "f.osk"]);
        assert_eq!(
            line.flags,
            Flags {
                json: true,
                release: false,
                integration: true,
                seed: None,
                workers: None,
                interpret: false,
                coverage: false,
                coverage_lcov: None,
                dry_run: false,
                placeholders: false,
                check: false,
                no_cache: true,
                locked: false,
                lib: false,
                no_agent_files: false,
                update: false,
                no_identify: false,
                fips: false,
                tables: false,
                recover: false,
                allow_downgrade: false,
                rollback: false,
                keep_previous: false,
                main: false,
                compare: false,
                allow_variable_time: false,
                embed_compress: false,
                embed_obscure: false,
            }
        );
        assert!(line.program_args.is_empty());
    }

    #[test]
    fn everything_after_a_double_dash_belongs_to_the_program() {
        let line = parse(&["run", "f.osk", "--", "--release", "x"]);
        assert_eq!(line.positional, ["run", "f.osk"]);
        assert_eq!(line.flags, Flags::default());
        assert_eq!(line.program_args, ["--release", "x"]);
    }

    #[test]
    fn dash_o_takes_the_next_argument_as_the_output_path() {
        let line = parse(&["build", "-o", "out/app", "f.osk"]);
        assert_eq!(line.positional, ["build", "f.osk"]);
        assert_eq!(line.output.as_deref(), Some("out/app"));
        // With nothing after it, `-o` is left positional: a usage error.
        let line = parse(&["build", "f.osk", "-o"]);
        assert_eq!(line.positional, ["build", "f.osk", "-o"]);
        assert_eq!(line.output, None);
    }

    #[test]
    fn target_takes_the_next_argument_or_the_text_after_an_equals_sign() {
        let line = parse(&["build", "--target", "linux-aarch64", "f.osk"]);
        assert_eq!(line.positional, ["build", "f.osk"]);
        assert_eq!(line.target.as_deref(), Some("linux-aarch64"));
        let line = parse(&["build", "f.osk", "--target=all"]);
        assert_eq!(line.target.as_deref(), Some("all"));
        // With nothing after it, `--target` is left positional: a usage error.
        let line = parse(&["build", "f.osk", "--target"]);
        assert_eq!(line.positional, ["build", "f.osk", "--target"]);
        assert_eq!(line.target, None);
    }

    #[test]
    fn embed_is_repeatable_and_takes_a_value_or_an_equals_sign() {
        let line = parse(&["build", "--embed", "a.txt", "--embed=b.txt=name", "f.osk"]);
        assert_eq!(line.positional, ["build", "f.osk"]);
        assert_eq!(line.embed, ["a.txt", "b.txt=name"]);
        // With nothing after it, `--embed` is left positional: a usage error.
        let line = parse(&["build", "f.osk", "--embed"]);
        assert_eq!(line.positional, ["build", "f.osk", "--embed"]);
        assert!(line.embed.is_empty());
    }

    #[test]
    fn embed_compress_and_embed_obscure_are_plain_flags() {
        let line = parse(&["build", "--embed-compress", "--embed-obscure", "f.osk"]);
        assert!(line.flags.embed_compress);
        assert!(line.flags.embed_obscure);
    }

    #[test]
    fn embed_encrypt_may_be_bare_or_take_a_key_source() {
        let line = parse(&["build", "--embed-encrypt", "f.osk"]);
        assert_eq!(line.embed_encrypt.as_deref(), Some(""));
        let line = parse(&["build", "--embed-encrypt=env:MY_KEY", "f.osk"]);
        assert_eq!(line.embed_encrypt.as_deref(), Some("env:MY_KEY"));
    }

    /// Every flag, as an argument or two.
    const SAMPLES: &[&[&str]] = &[
        &["--format=json"],
        &["--json"],
        &["--release"],
        &["--integration"],
        &["--interpret"],
        &["--coverage"],
        &["--coverage-lcov=out.info"],
        &["--dry-run"],
        &["--placeholders"],
        &["--check"],
        &["--no-cache"],
        &["--locked"],
        &["--package-cache=dir"],
        &["--lib"],
        &["--no-agent-files"],
        &["--update"],
        &["--no-identify"],
        &["--tables"],
        &["--recover"],
        &["--allow-downgrade"],
        &["--rollback"],
        &["--keep-previous"],
        &["--main"],
        &["--compare"],
        &["--allow-variable-time"],
        &["--embed", "a.txt"],
        &["--embed-compress"],
        &["--embed-encrypt=env:K"],
        &["--embed-obscure"],
        &["--seed=1"],
        &["--workers=1"],
        &["--filter", "x"],
        &["--function", "main"],
        &["--at", "1:1"],
        &["--max-steps=1"],
        &["--timeout=1"],
        &["--max-output=1"],
        &["--max-memory=1"],
        &["-o", "out"],
        &["--target", "all"],
        &["--version=1.0.0"],
        &["--key", "k"],
        &["--policy=p.json"],
        &["--policy-key", "k.pub"],
        &["--baseline=b.json"],
        &["--update-baseline=b.json"],
        &["--grant=g.json"],
        &["--guard", "HEAD"],
        &["--event=stop"],
        &["--today", "2031-01-01"],
        &["--fips"],
    ];

    /// Each command and mode, whether the policy gates it, and the flags it
    /// takes besides `--format=json` and `--json`, which all but `fmt -` and
    /// `lsp` take.
    #[rustfmt::skip]
    const TAKEN: &[(&str, bool, &str)] = &[
        ("lex f.osk", false, "--tables"),
        ("lex --tables", false, "--tables"),
        ("parse f.osk", false, "--recover"),
        ("check f.osk", true, "--release --no-cache --baseline --update-baseline --grant --today --fips --guard --locked --package-cache --policy --policy-key"),
        ("check -", true, "--release --no-cache --baseline --update-baseline --grant --today --fips --locked --package-cache --policy --policy-key"),
        ("run f.osk", true, "--interpret --no-cache --grant --max-steps --timeout --max-output --max-memory --workers --locked --package-cache --policy --policy-key"),
        ("test f.osk", false, "--integration --interpret --no-cache --filter --seed --workers --update --coverage --coverage-lcov --locked --package-cache"),
        ("test f.osk --integration", true, "--integration --interpret --no-cache --filter --seed --workers --update --coverage --coverage-lcov --locked --package-cache --policy --policy-key"),
        ("profile f.osk", false, "--main --compare --filter --max-steps --timeout --max-output --max-memory"),
        ("profile f.osk --main", true, "--main --grant --max-steps --timeout --max-output --max-memory --policy --policy-key"),
        ("profile a b --compare", false, "--compare"),
        ("build f.osk", true, "-o --target --no-cache --embed --embed-compress --embed-encrypt --embed-obscure --locked --package-cache --policy --policy-key"),
        ("build f.osk --target=wasm32", true, "-o --target --no-cache --embed --embed-compress --embed-encrypt --embed-obscure --allow-variable-time --locked --package-cache --policy --policy-key"),
        ("release", true, "-o --version --key --no-cache --locked --package-cache --policy --policy-key"),
        ("policy sign", false, "--key"),
        ("policy verify", false, "--policy-key"),
        ("policy canonical", false, ""),
        ("audit", false, "--locked --package-cache"),
        ("fix", false, "--dry-run --placeholders --release"),
        ("fmt", false, "--check"),
        ("fmt -", false, "--check"),
        ("lsp", false, ""),
        ("context", false, "--function --at"),
        ("obligations", false, ""),
        ("explain-type T", false, ""),
        ("effects", false, "--function"),
        ("verify", false, "--baseline"),
        ("crypto", false, "--baseline --update-baseline --today"),
        ("explain E0001", false, ""),
        ("doc", false, ""),
        ("new app", false, "--lib --no-agent-files"),
        ("hook claude", false, "--event"),
        ("hook claude --event=post-edit", false, "--event"),
        ("hook claude --event=stop", true, "--event --policy --policy-key"),
        ("cache info", false, ""),
        ("cache clean", false, ""),
        ("self info", false, ""),
        ("self uninstall", false, ""),
        ("self check", false, "--no-identify"),
        ("self update", false, "--version --rollback --keep-previous"),
        ("self update --version=1.0.0", false, "--version --keep-previous --allow-downgrade"),
        ("self update --rollback", false, "--rollback --keep-previous"),
        ("--version", false, ""),
        ("--help", false, ""),
    ];

    #[test]
    fn every_flag_is_taken_or_refused_by_every_command() {
        let names: Vec<&str> = SAMPLES
            .iter()
            .filter_map(|sample| sample[0].split('=').next())
            .collect();
        for flag in Flag::ALL {
            assert!(
                *flag == Flag::FormatJson || names.contains(&flag.name()),
                "no sample of {}",
                flag.name()
            );
        }
        for &(command, gated, taken) in TAKEN {
            let command: Vec<&str> = command.split(' ').collect();
            assert_eq!(
                parse(&command).mode().map(|mode| mode.gated()),
                Some(gated),
                "{command:?}"
            );
            for sample in SAMPLES {
                let line = parse(&[command.as_slice(), sample].concat());
                let name = sample[0].split('=').next().unwrap_or_default();
                let expected = (["--format", "--json"].contains(&name)
                    && !["fmt -", "lsp"].contains(&command.join(" ").as_str()))
                    || taken.split(' ').any(|flag| flag == name);
                let refusal = line.refused_flag();
                assert_eq!(
                    refusal.is_none(),
                    expected,
                    "{command:?} {sample:?}: {refusal:?}"
                );
            }
        }
    }

    #[test]
    fn the_language_server_and_a_formatter_of_standard_input_give_no_json() {
        for command in [&["lsp"][..], &["fmt", "-"][..]] {
            for flag in ["--json", "--format=json"] {
                let line = parse(&[command, &[flag]].concat());
                assert!(line.refused_flag().is_some(), "{command:?} {flag}");
            }
            assert_eq!(
                parse(&[command, &["--format=text"]].concat()).refused_flag(),
                None
            );
        }
        assert_eq!(parse(&["fmt", "-", "--check"]).refused_flag(), None);
        assert!(parse(&["lsp", "--check"]).refused_flag().is_some());
    }

    #[test]
    fn a_refusal_names_the_flag_and_the_commands_that_take_it() {
        let refusal = |args: &[&str]| parse(args).refused_flag().unwrap_or_default();
        assert_eq!(
            refusal(&["fmt", "f.osk", "--dry-run"]),
            "`oskac fmt` does not take --dry-run, which is taken by `oskac fix`"
        );
        assert_eq!(
            refusal(&["test", "--grant=a.json"]),
            "`oskac test` does not take --grant, which is taken by `oskac check`, `oskac run` \
             and `oskac profile --main`"
        );
        assert_eq!(
            refusal(&["lsp", "--json"]),
            "`oskac lsp` does not take --json, which is taken by every command but `oskac fmt -` \
             and `oskac lsp`"
        );
        // A command is not named as a taker of what its mode refuses.
        assert_eq!(
            refusal(&["self", "update", "--rollback", "--version", "1.0.0"]),
            "`oskac self update --rollback` does not take --version, which is taken by \
             `oskac release` and `oskac self update` without --rollback"
        );
        assert_eq!(
            refusal(&["profile", "--main", "--filter", "x"]),
            "`oskac profile --main` does not take --filter, which is taken by `oskac test` \
             and `oskac profile` without --main"
        );
        // A flag with no value is refused all the same.
        assert!(refusal(&["check", "-o"]).contains("does not take -o"));
        assert!(refusal(&["check", "--version"]).contains("does not take --version"));
    }

    #[test]
    fn unknown_flags_and_commands_are_left_to_the_usage_text() {
        assert_eq!(
            parse(&["check", "--nope", "--dry-run=x"]).refused_flag(),
            None
        );
        assert_eq!(parse(&["bogus", "--release"]).refused_flag(), None);
        assert_eq!(parse(&["self", "bogus", "--release"]).refused_flag(), None);
        assert_eq!(parse(&["--release"]).refused_flag(), None);
    }

    #[test]
    fn another_format_means_human_output_and_an_unknown_flag_is_positional() {
        let line = parse(&["check", "f.osk", "--format=text", "--nope"]);
        assert!(!line.flags.json);
        assert_eq!(line.positional, ["check", "f.osk", "--nope"]);
    }
}
