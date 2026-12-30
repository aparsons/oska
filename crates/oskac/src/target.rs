// SPDX-License-Identifier: Apache-2.0
//! The commands that take a file or a package: `check`, `run`, `test`,
//! `build` and `release` on it.

use crate::authority::{Authority, Cleared, Gate, Stopped, TestScope};
use crate::check::{check_file, check_flags, render_report};
use crate::cli::Flags;
use crate::places::{from_here, report_from_here, Places};
use crate::run::{finish_run, refuse_unsupported, run_file, Gated, RunOptions};
use crate::test::{finish_test, settle_snapshots, test_file};
use crate::{build, cache, lock, native, native_test, package, release, DNS_TEST_HOOKS};
use oska_syntax::Diagnostic;
use std::process::ExitCode;

/// The commands that take a source file or a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command<'a> {
    /// `oskac check`, with its authority gate, if any.
    Check(Option<Gate<'a>>),
    /// `oskac run`, under its limits and within its grant.
    Run(RunOptions<'a>),
    /// `oskac test`, with its `--filter`, if any, and what its tests may
    /// reach.
    Test(Option<&'a str>, TestScope),
    /// `oskac profile`, under its run limits.
    Profile(crate::profile::Options<'a>),
    /// `oskac build`, with the output path `-o` gives and its target platforms.
    Build(build::Options<'a>),
    /// `oskac release`, with its output directory, version and key.
    Release(release::Options<'a>),
}

impl Command<'_> {
    fn name(self) -> &'static str {
        match self {
            Command::Check(_) => "check",
            Command::Run(..) => "run",
            Command::Test(..) => "test",
            Command::Profile(_) => "profile",
            Command::Build(_) => "build",
            Command::Release(_) => "release",
        }
    }
}

// ---- Packages ------------------------------------------------------------------

/// `oskac check`, `run` or `test` on `path`: a package directory (the
/// current one with no path), or a file, which keeps its single-file
/// behaviour, with a hint when it is part of a package.
pub(crate) fn on_target(
    authority: &Authority,
    command: Command,
    path: Option<&&str>,
    flags: Flags,
    args: &[String],
) -> ExitCode {
    let store = cache::for_command(flags.no_cache);
    let store = store.as_ref();
    match package::target(path.copied()) {
        package::Target::File(file) => {
            let code = match command {
                Command::Check(gate) => check_file(authority, &file, flags, gate, store),
                Command::Run(run) => run_file(authority, &file, flags, run, args, store),
                Command::Test(filter, scope) => {
                    test_file(authority, &file, flags, filter, scope, store)
                }
                Command::Profile(options) => {
                    crate::profile::profile_file(authority, &file, flags, options)
                }
                Command::Build(options) => {
                    build::file(authority, &file, flags, build::Goal::Build(options), store)
                }
                Command::Release(options) => build::file(
                    authority,
                    &file,
                    flags,
                    build::Goal::Release(options),
                    store,
                ),
            };
            hint_package(&file, command.name());
            code
        }
        package::Target::Dir(dir) => on_package(authority, command, &dir, flags, args, store),
    }
}

/// `command` on the package in `dir`. `oskac run` refuses a library, a
/// package without `src/main.osk`.
pub(crate) fn on_package(
    authority: &Authority,
    command: Command,
    dir: &str,
    flags: Flags,
    args: &[String],
    store: Option<&cache::Store>,
) -> ExitCode {
    let json = flags.json;
    let (package, refused, locking) = match package::load(dir, command.name()) {
        package::Loaded::Package {
            package,
            refused,
            locking,
        } => (package, refused, locking),
        package::Loaded::Refused(diagnostics) => {
            return refuse(authority, command, diagnostics, json, dir);
        }
        package::Loaded::Unreadable(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let embedded_assets: Vec<String> = match command {
        Command::Build(build_options) => build_options
            .embedding
            .assets
            .iter()
            .map(|asset| asset.name.clone())
            .collect(),
        Command::Run(run_options) => run_options
            .embedding
            .assets
            .iter()
            .map(|asset| asset.name.clone())
            .collect(),
        _ => Vec::new(),
    };
    let today = match crate::policy_date::today() {
        Ok(today) => today,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let options = oska_check::CheckOptions {
        release: matches!(command, Command::Check(_)) && flags.release,
        embedded_assets,
        // Only `oskac check` holds the program to the algorithm policy.
        policy_date: matches!(command, Command::Check(_)).then_some(today),
        crypto: oska_check::CryptoSettings {
            fips: flags.fips,
            ..oska_check::CryptoSettings::default()
        },
    };
    let cached = cache::Cached::new(
        authority,
        store,
        cache::package_sources(dir, &package, &refused),
    );
    if let Command::Check(gate) = command {
        let check = || {
            let mut report = package::check(&package, &refused, options.clone());
            // A graph's lockfile is settled on every check, so its result
            // is never reused from the build cache.
            if let Err(d) = lock::settle(dir, &package, &locking, &report) {
                report.diagnostics.push(d);
            }
            if json {
                report
            } else {
                report_from_here(dir, report)
            }
        };
        if !authority.may_reuse_check(gate) {
            return authority.check(&check(), json, dir, gate);
        }
        if !package.dependencies.is_empty() {
            return render_report(&check(), json, dir).emit();
        }
        return cached
            .check(
                &check_flags(json, flags.release, flags.fips, &today.to_string()),
                || render_report(&check(), json, dir),
            )
            .emit();
    }
    let report = if matches!(
        command,
        Command::Run(..) | Command::Build(_) | Command::Release(_)
    ) || matches!(command, Command::Profile(options) if options.main)
    {
        package::check_to_run(&package, &refused, dir, options)
    } else {
        package::check(&package, &refused, options)
    };
    let Some(program) = report.runnable() else {
        return refuse(authority, command, report.diagnostics, json, dir);
    };
    if let Err(d) = lock::settle(dir, &package, &locking, &report) {
        return refuse(authority, command, vec![d], json, dir);
    }
    let places = Places::Package {
        locator: oska_check::Locator::new(&package),
        dir,
        json,
    };
    // What runs or is written is what the gate cleared.
    let clear = |grant, stopped| authority.clear(&report, json, dir, grant, stopped);
    match command {
        Command::Run(run) => match clear(run.grant, Stopped::Run) {
            Ok(cleared) => run_package(&cleared, run, &places, dir, flags, args, &cached),
            Err(code) => code,
        },
        Command::Build(options) => match clear(None, Stopped::Build) {
            Ok(cleared) => build::package(
                &cleared,
                &places,
                dir,
                build::Goal::Build(options),
                json,
                &cached,
            ),
            Err(code) => code,
        },
        Command::Release(options) => match clear(None, Stopped::Release) {
            Ok(cleared) => build::package(
                &cleared,
                &places,
                dir,
                build::Goal::Release(options),
                json,
                &cached,
            ),
            Err(code) => code,
        },
        Command::Profile(options) => {
            match crate::profile::subject(authority, &report, program, dir, flags, options) {
                Ok(subject) => crate::profile::on_package(subject, dir, &places, flags, options),
                Err(code) => code,
            }
        }
        Command::Test(filter, scope) => {
            let options = scope.options(filter, flags.seed);
            let locator = oska_check::Locator::new(&package);
            test_package(program, &locator, dir, &places, flags, options, &cached)
        }
        // Returned above.
        Command::Check(gate) => authority.check(&report, json, dir, gate),
    }
}

/// `oskac run` on the package in `dir`, which the gate cleared.
fn run_package(
    cleared: &Cleared,
    RunOptions {
        limits, embedding, ..
    }: RunOptions,
    places: &Places,
    dir: &str,
    flags: Flags,
    args: &[String],
    cached: &cache::Cached,
) -> ExitCode {
    let json = flags.json;
    let program = cleared.program();
    let mut host = oska_run::RealHost::new()
        .with_dns_test_hooks(DNS_TEST_HOOKS)
        .with_embedded_assets(crate::embed::asset_paths(embedding, places.base_dir()));
    if let Some(target) = native::native_target(flags) {
        match native::run(
            cleared,
            target,
            places,
            native::Invocation {
                argv0: dir,
                args,
                json,
                limits,
                stdin_closed: false,
                workers: oska_run::workers_flag(),
            },
            cached,
        ) {
            native::Run::Ran(code) => return code,
            native::Run::Refused(refusal) => {
                if let Some(refusal) = native::gate(refusal, oska_run::refusal(program), places) {
                    return refuse_unsupported(Gated::Run, refusal, json);
                }
            }
        }
    }
    let mut argv = vec![dir.to_string()];
    argv.extend_from_slice(args);
    let outcome = oska_run::run_program_with_limits(program, &mut host, &argv, limits);
    finish_run(outcome, json, places)
}

/// `oskac test` on the package in `dir`, which checked as `program`.
fn test_package(
    program: &oska_check::program::Program,
    locator: &oska_check::Locator,
    dir: &str,
    places: &Places,
    flags: Flags,
    options: oska_run::TestOptions,
    cached: &cache::Cached,
) -> ExitCode {
    let json = flags.json;
    if flags.coverage {
        return crate::test::covered(program, locator, dir, flags, options, places, cached);
    }
    if let Some(target) = native::native_target(flags) {
        match native_test::test_program(program, target, options, json, cached) {
            native_test::Tested::Report(mut tests) => {
                settle_snapshots(&mut tests, dir, places, flags);
                return finish_test(tests, json, places);
            }
            native_test::Tested::Ended(code) => return code,
            native_test::Tested::Refused(refusal) => {
                if let Some(refusal) =
                    native::gate(refusal, oska_run::test_refusal(program), places)
                {
                    return refuse_unsupported(Gated::Test, refusal, json);
                }
            }
        }
    }
    let mut host = oska_run::RealHost::new().with_dns_test_hooks(DNS_TEST_HOOKS);
    let mut tests = oska_run::test_program(program, &mut host, options);
    settle_snapshots(&mut tests, dir, places, flags);
    finish_test(tests, json, places)
}

/// Refuse `command` on the package in `dir` with `diagnostics`, already
/// located, printed as the command prints a refused file's: as a check
/// report, as a run's refusal, or as a test report's diagnostics. Their
/// paths are written from the current directory in the human output.
pub(crate) fn refuse(
    authority: &Authority,
    command: Command,
    diagnostics: Vec<Diagnostic>,
    json: bool,
    dir: &str,
) -> ExitCode {
    let diagnostics: Vec<Diagnostic> = if json {
        diagnostics
    } else {
        diagnostics.into_iter().map(|d| from_here(dir, d)).collect()
    };
    let places = Places::Located;
    match command {
        Command::Check(gate) => {
            let report = oska_check::CheckReport {
                diagnostics,
                ..oska_check::CheckReport::default()
            };
            authority.check(&report, json, dir, gate)
        }
        Command::Run(..) => {
            let outcome = oska_run::RunOutcome {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: 1,
                panic: None,
                diagnostics,
            };
            finish_run(outcome, json, &places)
        }
        Command::Test(..) => {
            let report = oska_run::TestReport {
                tests: Vec::new(),
                diagnostics,
                filtered: None,
                snapshots: None,
            };
            finish_test(report, json, &places)
        }
        Command::Profile(_) => crate::profile::finish_refused(
            diagnostics,
            Flags {
                json,
                ..Flags::default()
            },
            &places,
        ),
        Command::Build(_) => build::refuse(&diagnostics, json, ExitCode::FAILURE),
        Command::Release(_) => release::refuse(&diagnostics, json, ExitCode::FAILURE),
    }
}

/// After `oskac <command> <file>`, a file that is part of a package gets
/// a hint to run the command on the package: the file was checked alone.
pub(crate) fn hint_package(file: &str, command: &str) {
    if let Some(dir) = package::package_containing(file) {
        eprintln!(
            "hint: `{file}` is part of the package in `{dir}` and was handled alone; \
             run `oskac {command} {dir}` to {command} the package"
        );
    }
}
