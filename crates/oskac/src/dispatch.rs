// SPDX-License-Identifier: Apache-2.0
//! Check the command line as a whole and call the subcommand it names.

use crate::authority_gate::Gate;
use crate::cli::{CommandLine, USAGE};
use crate::run::RunOptions;
use crate::target::{on_target, Command};
use crate::{
    build, cache, doc, explain, fix, fmt, hook, lex, new, parse, release, self_check, self_cmd,
    self_update, stdin,
};
use std::process::ExitCode;

pub(crate) fn dispatch(line: CommandLine) -> ExitCode {
    let flags = line.flags;
    let positional: Vec<&str> = line.positional.iter().map(String::as_str).collect();
    if let Some(error) = &line.limit_error {
        eprintln!("error: {error}");
        return ExitCode::from(2);
    }
    // Only `profile` profiles `main` or compares profiles.
    if (line.flags.main || line.flags.compare) && positional.first() != Some(&"profile") {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only `parse` recovers from syntax errors.
    if line.flags.recover && positional.first() != Some(&"parse") {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only `run` and `profile` take a limit: `check` is never mistaken
    // for a run.
    if !line.limits.is_empty() && !matches!(positional.first(), Some(&("run" | "profile"))) {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    let gate = match (
        line.baseline.as_deref(),
        line.update_baseline.as_deref(),
        line.grant.as_deref(),
        line.guard.as_deref(),
    ) {
        (None, None, None, None) => None,
        (None, None, None, Some(base)) if !base.is_empty() => Some(Gate::Guard(base)),
        (Some(file), None, None, None) if !file.is_empty() => Some(Gate::Baseline(file)),
        (None, Some(file), None, None) if !file.is_empty() => Some(Gate::UpdateBaseline(file)),
        (None, None, Some(file), None) if !file.is_empty() => Some(Gate::Grant(file)),
        // More than one, or an empty file name.
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    // `check` and `verify` take a baseline; `check` and `run` take a grant.
    let takes_gate = match gate {
        None => true,
        Some(Gate::Grant(_)) => match positional.first() {
            Some(&("check" | "run")) => true,
            // A grant is for the real run of `main`.
            Some(&"profile") => flags.main,
            _ => false,
        },
        // `verify` compares with a baseline, and writes none.
        Some(Gate::Baseline(_)) => {
            matches!(positional.first(), Some(&("check" | "verify" | "crypto")))
        }
        // The crypto baseline is written with `--update-baseline` too.
        Some(Gate::UpdateBaseline(_)) => {
            matches!(positional.first(), Some(&("check" | "crypto")))
        }
        // A module on standard input has no base.
        Some(Gate::Guard(_)) => {
            positional.first() == Some(&"check") && positional.get(1) != Some(&stdin::DASH)
        }
    };
    if !takes_gate {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    let no_embedding = crate::embed::Embedding::default();
    let run = RunOptions {
        limits: line.limits,
        // The grant `run` compares with, before it runs anything.
        grant: match gate {
            Some(Gate::Grant(file)) => Some(file),
            _ => None,
        },
        // Set below, in the `"run"` arm alone: every other use of `run`
        // (`check`, `profile`, `oskac run -`) embeds nothing.
        embedding: &no_embedding,
    };
    if flags.no_cache
        && !matches!(
            positional.first(),
            Some(&("check" | "run" | "test" | "build" | "release"))
        )
    {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only `check` holds a program to FIPS mode.
    if flags.fips && positional.first() != Some(&"check") {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only `check` holds a program to the algorithm policy.
    if crate::policy_date::was_given() && !matches!(positional.first(), Some(&("check" | "crypto")))
    {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only `new` lays out a library or leaves out the agent files.
    if (flags.lib || flags.no_agent_files) && positional.first() != Some(&"new") {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only the commands that read a package's dependencies take these.
    let reads_dependencies = matches!(
        positional.first(),
        Some(&("check" | "run" | "test" | "build" | "release" | "audit"))
    );
    if (flags.locked || line.package_cache.is_some()) && !reads_dependencies
        || line.package_cache.as_deref() == Some("")
    {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    crate::dependencies::configure(line.package_cache.as_deref(), flags.locked);
    let updating = positional.as_slice() == ["self", "update"];
    // The commands the policy gates: `check`, and whatever runs a program
    // on the real OS or makes an executable of it.
    let gated = match positional.first() {
        Some(&("check" | "run" | "build" | "release")) => true,
        Some(&"test") => flags.integration,
        Some(&"profile") => flags.main,
        // The Stop gate asks the policy and runs the guard (ADR 0078).
        Some(&"hook") => line.event.as_deref() == Some("stop"),
        _ => false,
    };
    // Only `release` has a version; only `release` and `policy` have a key.
    if (line.key.is_some() && !matches!(positional.first(), Some(&("release" | "policy"))))
        || (line.version.is_some() && !updating && positional.first() != Some(&"release"))
        || (line.policy_key.is_some() && !gated && positional.first() != Some(&"policy"))
        || (line.policy.is_some() && !gated)
        || line.policy.as_deref() == Some("")
    {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    if let Some(error) = line.usage_error {
        if flags.json {
            outln!(
                "{{\"ok\":false,\"error\":\"usage\",\"message\":\"{}\"}}",
                oska_syntax::json_escape(error)
            );
        } else {
            eprintln!("error: {error}");
        }
        return ExitCode::from(2);
    }
    // Only `self check` skips the identity check.
    if flags.no_identify && positional.as_slice() != ["self", "check"] {
        if flags.json {
            outln!(
                "{{\"ok\":false,\"error\":\"usage\",\"message\":\"--no-identify belongs to `oskac self check` alone\"}}"
            );
        } else {
            eprint!("{USAGE}");
        }
        return ExitCode::from(2);
    }
    // Only `self update` takes `--version X` (besides `release`) and
    // `--allow-downgrade`, which needs `--version`.
    if flags.allow_downgrade && (!updating || line.version.is_none()) {
        if flags.json {
            outln!(
                "{{\"ok\":false,\"error\":\"usage\",\"message\":\"--allow-downgrade belongs to `oskac self update --version X` alone\"}}"
            );
        } else {
            eprint!("{USAGE}");
        }
        return ExitCode::from(2);
    }
    // Only `self update` rolls back or keeps the binary it replaces, and a
    // rollback names its release itself.
    if (flags.rollback || flags.keep_previous)
        && (!updating || (flags.rollback && (line.version.is_some() || flags.allow_downgrade)))
    {
        if flags.json {
            outln!(
                "{{\"ok\":false,\"error\":\"usage\",\"message\":\"--rollback and --keep-previous belong to `oskac self update` alone, and --rollback takes no --version or --allow-downgrade\"}}"
            );
        } else {
            eprint!("{USAGE}");
        }
        return ExitCode::from(2);
    }
    // Only `build --target wasm32` takes `--allow-variable-time`.
    if flags.allow_variable_time
        && (positional.first() != Some(&"build") || line.target.as_deref() != Some("wasm32"))
    {
        if flags.json {
            outln!(
                "{{\"ok\":false,\"error\":\"usage\",\"message\":\"--allow-variable-time belongs to `oskac build --target wasm32` alone\"}}"
            );
        } else {
            eprint!("{USAGE}");
        }
        return ExitCode::from(2);
    }
    // Only `build` takes the embedded-asset flags (ADR 0060, ticket
    // #1172): `oskac run` embeds a package's `[[embed]]` manifest alone
    // (ticket #1179), never a `--embed` flag of its own.
    let has_embed_flags = !line.embed.is_empty()
        || flags.embed_compress
        || flags.embed_obscure
        || line.embed_encrypt.is_some();
    if has_embed_flags && positional.first() != Some(&"build") {
        if flags.json {
            outln!(
                "{{\"ok\":false,\"error\":\"usage\",\"message\":\"--embed, --embed-compress, --embed-encrypt and --embed-obscure belong to `oskac build` alone\"}}"
            );
        } else {
            eprint!("{USAGE}");
        }
        return ExitCode::from(2);
    }
    // Only `test` and `profile` take a filter, and only `test` writes
    // snapshots or takes a seed.
    if (line.filter.is_some() && !matches!(positional.first(), Some(&("test" | "profile"))))
        || ((flags.update || flags.seed.is_some()) && positional.first() != Some(&"test"))
    {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    // Only `run` and `test` run tasks.
    if let Some(count) = flags.workers {
        if !matches!(positional.first(), Some(&"run" | &"test")) {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
        oska_run::set_workers(count);
    }
    if gated {
        crate::policy_gate::configure(line.policy.as_deref(), line.policy_key.as_deref());
    }
    if positional.first() == Some(&"test") && crate::policy_gate::enforced() {
        return crate::policy_gate::refuse_integration_tests(flags.json);
    }
    let filter = line.filter.as_deref();
    // Only `context` and `effects` take a function; only `context` takes a position.
    let first = positional.first();
    if (line.function.is_some() && !matches!(first, Some(&("context" | "effects"))))
        || (line.at.is_some() && first != Some(&"context"))
    {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    match positional.as_slice() {
        ["--version" | "-V"] => {
            if flags.json {
                outln!(
                    "{{\"name\":\"oskac\",\"version\":\"{}\",\"zone_data\":\"{}\"}}",
                    env!("CARGO_PKG_VERSION"),
                    oska_check::zone_data_version()
                );
            } else {
                outln!("oskac {}", env!("CARGO_PKG_VERSION"));
                outln!("zone data {}", oska_check::zone_data_version());
            }
            ExitCode::SUCCESS
        }
        ["--help" | "-h"] => {
            out!("{USAGE}");
            ExitCode::SUCCESS
        }
        // `self` takes no operand, -o, --target or program arguments.
        ["self", rest @ ..] => {
            let bare =
                line.output.is_none() && line.target.is_none() && line.program_args.is_empty();
            match rest {
                ["info"] if bare => self_cmd::info(flags.json),
                ["uninstall"] if bare => self_cmd::uninstall(flags.json),
                ["check"] if bare => self_check::check(flags.json, !flags.no_identify),
                ["update"] if bare && !flags.no_identify => self_update::update(
                    flags.json,
                    &self_update::Request {
                        version: line.version.clone(),
                        allow_downgrade: flags.allow_downgrade,
                        rollback: flags.rollback,
                        keep_previous: flags.keep_previous,
                    },
                ),
                _ => self_cmd::usage(flags.json),
            }
        }
        // `cache` takes no operand, -o, --target or program arguments.
        ["cache", rest @ ..] => {
            let bare =
                line.output.is_none() && line.target.is_none() && line.program_args.is_empty();
            match rest {
                ["info"] if bare => cache::info(flags.json),
                ["clean"] if bare => cache::clean(flags.json),
                _ => cache::usage(),
            }
        }
        // Only `build` has a target platform: `run` and `test` use the
        // host's.
        [command, ..] if line.target.is_some() && *command != "build" => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        // Only `check` and `run` read a module from standard input.
        ["lex" | "parse" | "test" | "profile" | "build" | "fix", stdin::DASH] => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        ["fmt", stdin::DASH] if !flags.json => fmt::stdin(flags),
        ["fmt", stdin::DASH] => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        ["check", stdin::DASH] => stdin::check(flags, gate),
        ["run", stdin::DASH] => stdin::run(flags, run, &line.program_args),
        ["lex"] if flags.tables => lex::tables(),
        ["lex", _] if flags.tables => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        ["lex", path] => lex::command(path, flags),
        ["parse", path] => parse::command(path, flags),
        ["check", rest @ ..] if rest.len() <= 1 => on_target(
            Command::Check(gate),
            rest.first(),
            flags,
            &line.program_args,
        ),
        ["run", rest @ ..] if rest.len() <= 1 => {
            // `oskac run` takes no `--embed` flag of its own (rejected
            // above): a package's `[[embed]]` manifest alone decides
            // what it embeds (ADR 0060, ticket #1179), so the same
            // program embeds the same assets whichever command builds
            // or runs it.
            let manifest_embeds = crate::embed::manifest_embeds(rest.first().copied());
            let embedding =
                match crate::embed::resolve(crate::embed::Flags::default(), &manifest_embeds) {
                    Ok(embedding) => embedding,
                    Err(message) => return usage_error(&message, flags.json),
                };
            // The native build `oskac run` runs is not wired to embed
            // assets yet (ticket #1179): only the interpreter is, so a
            // program with any embedded asset needs `--interpret` for
            // now.
            if !embedding.assets.is_empty() && crate::native::native_target(flags).is_some() {
                return usage_error(
                    "this program embeds assets ([[embed]] in oska.toml), which `oskac run` \
                     does not build into a native executable yet; run it with `--interpret`",
                    flags.json,
                );
            }
            let run = RunOptions {
                embedding: &embedding,
                ..run
            };
            on_target(Command::Run(run), rest.first(), flags, &line.program_args)
        }
        ["test", rest @ ..] if rest.len() <= 1 => on_target(
            Command::Test(filter),
            rest.first(),
            flags,
            &line.program_args,
        ),
        ["profile", before, after]
            if flags.compare
                && !flags.main
                && line.limits.is_empty()
                && line.program_args.is_empty() =>
        {
            crate::profile_compare::command(before, after, flags.json)
        }
        ["profile", rest @ ..]
            if rest.len() <= 1 && !flags.compare && line.program_args.is_empty() =>
        {
            if flags.main && filter.is_some() {
                eprint!("{USAGE}");
                return ExitCode::from(2);
            }
            let options = crate::profile::Options {
                limits: line.limits,
                grant: run.grant,
                filter,
                main: flags.main,
            };
            on_target(Command::Profile(options), rest.first(), flags, &[])
        }
        ["build", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            let target = match build::TargetChoice::named(line.target.as_deref()) {
                Ok(target) => target,
                Err(refusal) => return build::refuse(&[refusal], flags.json, ExitCode::from(2)),
            };
            let embed_flags = crate::embed::Flags {
                embed: &line.embed,
                compress: flags.embed_compress,
                encrypt: line.embed_encrypt.as_deref(),
                obscure: flags.embed_obscure,
            };
            let manifest_embeds = crate::embed::manifest_embeds(rest.first().copied());
            let embedding = match crate::embed::resolve(embed_flags, &manifest_embeds) {
                Ok(embedding) => embedding,
                Err(message) => return usage_error(&message, flags.json),
            };
            let options = build::Options {
                output: line.output.as_deref(),
                target,
                allow_variable_time: flags.allow_variable_time,
                embedding: &embedding,
            };
            on_target(Command::Build(options), rest.first(), flags, &[])
        }
        ["release", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            let options = match release::options(
                line.output.as_deref(),
                line.version.as_deref(),
                line.key.as_deref(),
            ) {
                Ok(options) => options,
                Err((refusal, code)) => return release::refuse(&[refusal], flags.json, code),
            };
            on_target(Command::Release(options), rest.first(), flags, &[])
        }
        ["policy", rest @ ..] if line.program_args.is_empty() => {
            crate::policy::command(&crate::policy::Request {
                args: rest,
                key: line.key.as_deref(),
                policy_key: line.policy_key.as_deref(),
                json: flags.json,
            })
        }
        ["audit", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            crate::audit::command(rest.first().copied(), flags.json)
        }
        ["fix", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            fix::command(rest.first().copied(), flags)
        }
        ["fmt", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            fmt::command(rest.first().copied(), flags)
        }
        ["context", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            crate::context::command(
                rest.first().copied(),
                line.function.as_deref(),
                line.at.as_deref(),
                flags,
            )
        }
        ["obligations", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            crate::obligations::command(rest.first().copied(), flags)
        }
        ["explain-type", name, rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            crate::explain_type::command(name, rest.first().copied(), flags.json)
        }
        ["effects", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            crate::effects::command(rest.first().copied(), line.function.as_deref(), flags)
        }
        ["crypto", rest @ ..]
            if rest.len() <= 1
                && line.program_args.is_empty()
                && matches!(
                    gate,
                    None | Some(Gate::Baseline(_) | Gate::UpdateBaseline(_))
                ) =>
        {
            crate::crypto::command(rest.first().copied(), gate)
        }
        ["verify", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            let baseline = match gate {
                Some(Gate::Baseline(file)) => Some(file),
                _ => None,
            };
            crate::verify::command(rest.first().copied(), baseline, flags)
        }
        ["explain", code] => explain::command(code, flags),
        ["doc", rest @ ..] if rest.len() <= 1 && line.program_args.is_empty() => {
            doc::command(rest.first().copied(), flags)
        }
        ["new", name] if line.output.is_none() && line.program_args.is_empty() => {
            let options = new::Options {
                lib: flags.lib,
                no_agent_files: flags.no_agent_files,
            };
            new::command(name, options, flags.json)
        }
        ["new", ..] => new::usage(flags.json),
        ["lsp"] if line.program_args.is_empty() && !flags.json => crate::lsp::run(),
        ["hook", "claude", targets @ ..] if line.program_args.is_empty() => {
            hook::run(line.event.as_deref(), targets, flags.json)
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Print `message` as a build error (the embedded-asset flags and
/// `[[embed]]` manifest's, ADR 0060, ticket #1172), and return exit code
/// 2, as every other usage error before the program is read does.
fn usage_error(message: &str, json: bool) -> ExitCode {
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"usage\",\"message\":\"{}\"}}",
            oska_syntax::json_escape(message)
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::from(2)
}
