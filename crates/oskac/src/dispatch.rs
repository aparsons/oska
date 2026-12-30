// SPDX-License-Identifier: Apache-2.0
//! Check the command line as a whole and call the subcommand it names.

use crate::authority::{Authority, Gate};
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
    // A flag the command does not use is refused before anything else.
    if let Some(message) = line.refused_flag() {
        return usage_error(&message, flags.json);
    }
    if let Some(error) = &line.limit_error {
        eprintln!("error: {error}");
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
    if line.package_cache.as_deref() == Some("") || line.policy.as_deref() == Some("") {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    crate::dependencies::configure(line.package_cache.as_deref(), flags.locked);
    if let Some(error) = line.usage_error {
        return usage_error(error, flags.json);
    }
    if let Some(count) = flags.workers {
        oska_run::set_workers(count);
    }
    // A line with no mode has had no flag checked and no gate asked for,
    // so it runs nothing: it gets its usage text.
    let Some(mode) = line.mode() else {
        return match positional.as_slice() {
            ["self", ..] => self_cmd::usage(flags.json),
            ["cache", ..] => cache::usage(),
            ["policy", ..] if line.program_args.is_empty() => crate::policy::usage(flags.json),
            _ => {
                eprint!("{USAGE}");
                ExitCode::from(2)
            }
        };
    };
    // The policy settings, which the commands the policy gates ask: `check`,
    // whatever runs a program on the real OS or makes an executable of it,
    // and the Stop gate (ADR 0078).
    let authority = Authority::new(mode, line.policy.as_deref(), line.policy_key.as_deref());
    // Refused before anything is read.
    let tests = match authority.test_scope(flags.integration, flags.json) {
        Ok(tests) => tests,
        Err(code) => return code,
    };
    let filter = line.filter.as_deref();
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
        // `self` takes no operand or program arguments.
        ["self", rest @ ..] => {
            let bare = line.program_args.is_empty();
            match rest {
                ["info"] if bare => self_cmd::info(flags.json),
                ["uninstall"] if bare => self_cmd::uninstall(flags.json),
                ["check"] if bare => self_check::check(flags.json, !flags.no_identify),
                ["update"] if bare => self_update::update(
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
        // `cache` takes no operand or program arguments.
        ["cache", rest @ ..] => {
            let bare = line.program_args.is_empty();
            match rest {
                ["info"] if bare => cache::info(flags.json),
                ["clean"] if bare => cache::clean(flags.json),
                _ => cache::usage(),
            }
        }
        // Only `check` and `run` read a module from standard input.
        ["lex" | "parse" | "test" | "profile" | "build" | "fix", stdin::DASH] => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        ["fmt", stdin::DASH] => fmt::stdin(flags),
        ["check", stdin::DASH] => stdin::check(&authority, flags, gate),
        ["run", stdin::DASH] => stdin::run(&authority, flags, run, &line.program_args),
        ["lex"] if flags.tables => lex::tables(),
        ["lex", _] if flags.tables => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        ["lex", path] => lex::command(path, flags),
        ["parse", path] => parse::command(path, flags),
        ["check", rest @ ..] if rest.len() <= 1 => on_target(
            &authority,
            Command::Check(gate),
            rest.first(),
            flags,
            &line.program_args,
        ),
        ["run", rest @ ..] if rest.len() <= 1 => {
            // `oskac run` takes no `--embed` flag of its own
            // (`flag_rules.rs`): a package's `[[embed]]` manifest alone decides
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
            on_target(
                &authority,
                Command::Run(run),
                rest.first(),
                flags,
                &line.program_args,
            )
        }
        ["test", rest @ ..] if rest.len() <= 1 => on_target(
            &authority,
            Command::Test(filter, tests),
            rest.first(),
            flags,
            &line.program_args,
        ),
        ["profile", before, after] if flags.compare && line.program_args.is_empty() => {
            crate::profile_compare::command(before, after, flags.json)
        }
        ["profile", rest @ ..]
            if rest.len() <= 1 && !flags.compare && line.program_args.is_empty() =>
        {
            let options = crate::profile::Options {
                limits: line.limits,
                grant: run.grant,
                filter,
                main: flags.main,
            };
            on_target(
                &authority,
                Command::Profile(options),
                rest.first(),
                flags,
                &[],
            )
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
            on_target(
                &authority,
                Command::Build(options),
                rest.first(),
                flags,
                &[],
            )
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
            on_target(
                &authority,
                Command::Release(options),
                rest.first(),
                flags,
                &[],
            )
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
            crate::audit::command(&authority, rest.first().copied(), flags.json)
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
        ["new", name] if line.program_args.is_empty() => {
            let options = new::Options {
                lib: flags.lib,
                no_agent_files: flags.no_agent_files,
            };
            new::command(name, options, flags.json)
        }
        ["new", ..] => new::usage(flags.json),
        ["lsp"] if line.program_args.is_empty() => crate::lsp::run(),
        ["hook", "claude", targets @ ..] if line.program_args.is_empty() => {
            hook::run(&authority, line.event.as_deref(), targets, flags.json)
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Print `message` as a usage error, a line or the JSON usage object, and
/// return exit code 2: a refused flag, a flag's bad value, or what the
/// embedded-asset flags and `[[embed]]` manifest ask for (ADR 0060).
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
