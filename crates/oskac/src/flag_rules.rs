// SPDX-License-Identifier: Apache-2.0
//! The command flag rules (spec #1471, ticket #1476): the one place that
//! states which flags each command and mode takes, and whether the signed
//! authority policy gates it. `dispatch` refuses every other flag, and
//! `tests/flag_rules.rs` compares the CLI reference's flag table with this.
//!
//! This file uses nothing else of the crate, so that test can include it.

use Flag::*;

macro_rules! flags {
    ($($variant:ident => $name:literal,)*) => {
        /// A flag `oskac` knows.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Flag {
            $($variant,)*
        }

        impl Flag {
            /// Every flag.
            pub(crate) const ALL: &'static [Flag] = &[$(Flag::$variant,)*];

            /// The flag as it is written, without a value.
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Flag::$variant => $name,)*
                }
            }
        }
    };
}

flags! {
    FormatJson => "--format=json",
    Json => "--json",
    Release => "--release",
    Integration => "--integration",
    Interpret => "--interpret",
    Coverage => "--coverage",
    CoverageLcov => "--coverage-lcov",
    DryRun => "--dry-run",
    Placeholders => "--placeholders",
    Check => "--check",
    NoCache => "--no-cache",
    Locked => "--locked",
    PackageCache => "--package-cache",
    Lib => "--lib",
    NoAgentFiles => "--no-agent-files",
    Update => "--update",
    NoIdentify => "--no-identify",
    Tables => "--tables",
    Recover => "--recover",
    AllowDowngrade => "--allow-downgrade",
    Rollback => "--rollback",
    KeepPrevious => "--keep-previous",
    Main => "--main",
    Compare => "--compare",
    AllowVariableTime => "--allow-variable-time",
    Embed => "--embed",
    EmbedCompress => "--embed-compress",
    EmbedEncrypt => "--embed-encrypt",
    EmbedObscure => "--embed-obscure",
    Seed => "--seed",
    Workers => "--workers",
    Filter => "--filter",
    Function => "--function",
    At => "--at",
    MaxSteps => "--max-steps",
    Timeout => "--timeout",
    MaxOutput => "--max-output",
    MaxMemory => "--max-memory",
    Output => "-o",
    Target => "--target",
    Version => "--version",
    Key => "--key",
    Policy => "--policy",
    PolicyKey => "--policy-key",
    Baseline => "--baseline",
    UpdateBaseline => "--update-baseline",
    Grant => "--grant",
    Guard => "--guard",
    Event => "--event",
}

/// A command, or one mode of it: what it is called, whether the signed
/// authority policy gates it (ADR 0078), and the flags it takes.
pub(crate) struct Mode {
    /// The command line after `oskac` that chooses the mode.
    pub(crate) name: &'static str,
    pub(crate) gated: bool,
    flags: &'static [&'static [Flag]],
}

impl Mode {
    pub(crate) fn takes(&self, flag: Flag) -> bool {
        self.flags.iter().any(|group| group.contains(&flag))
    }
}

/// Machine-readable output.
const OUT: &[Flag] = &[FormatJson, Json];
/// Reading a package's dependencies.
const DEPS: &[Flag] = &[Locked, PackageCache];
/// Enforcing the signed authority policy.
const SIGNED: &[Flag] = &[Policy, PolicyKey];
const CHECK: &[Flag] = &[
    Release,
    NoCache,
    Baseline,
    UpdateBaseline,
    Grant,
    // Not on standard input, which has no base: see `check -`.
];
const RUN: &[Flag] = &[
    Interpret, NoCache, Grant, MaxSteps, Timeout, MaxOutput, MaxMemory, Workers,
];
const TEST: &[Flag] = &[
    Integration,
    Interpret,
    NoCache,
    Filter,
    Seed,
    Workers,
    Update,
    Coverage,
    CoverageLcov,
];
const PROFILE: &[Flag] = &[MaxSteps, Timeout, MaxOutput, MaxMemory];
const BUILD: &[Flag] = &[
    Output,
    Target,
    NoCache,
    Embed,
    EmbedCompress,
    EmbedEncrypt,
    EmbedObscure,
];
const SELF_UPDATE: &[Flag] = &[KeepPrevious];

const fn mode(name: &'static str, flags: &'static [&'static [Flag]]) -> Mode {
    Mode {
        name,
        gated: false,
        flags,
    }
}

/// A mode the signed authority policy gates.
const fn gated(name: &'static str, flags: &'static [&'static [Flag]]) -> Mode {
    Mode {
        name,
        gated: true,
        flags,
    }
}

/// Every command and mode.
pub(crate) const MODES: &[Mode] = &[
    mode("lex", &[OUT]),
    mode("lex --tables", &[OUT, &[Tables]]),
    mode("parse", &[OUT, &[Recover]]),
    gated("check", &[OUT, CHECK, &[Guard], DEPS, SIGNED]),
    gated("check -", &[OUT, CHECK, DEPS, SIGNED]),
    gated("run", &[OUT, RUN, DEPS, SIGNED]),
    mode("test", &[OUT, TEST, DEPS]),
    gated("test --integration", &[OUT, TEST, DEPS, SIGNED]),
    mode("profile", &[OUT, PROFILE, &[Filter]]),
    gated("profile --main", &[OUT, PROFILE, &[Main, Grant], SIGNED]),
    mode("profile --compare", &[OUT, &[Compare]]),
    gated("build", &[OUT, BUILD, DEPS, SIGNED]),
    gated(
        "build --target wasm32",
        &[OUT, BUILD, &[AllowVariableTime], DEPS, SIGNED],
    ),
    gated(
        "release",
        &[OUT, &[Output, Version, Key, NoCache], DEPS, SIGNED],
    ),
    mode("policy sign", &[OUT, &[Key]]),
    mode("policy verify", &[OUT, &[PolicyKey]]),
    mode("policy canonical", &[OUT]),
    mode("audit", &[OUT, DEPS]),
    mode("fix", &[OUT, &[DryRun, Placeholders, Release]]),
    mode("fmt", &[OUT, &[Check]]),
    mode("fmt -", &[&[Check]]),
    mode("context", &[OUT, &[Function, At]]),
    mode("obligations", &[OUT]),
    mode("explain-type", &[OUT]),
    mode("effects", &[OUT, &[Function]]),
    mode("verify", &[OUT, &[Baseline]]),
    mode("explain", &[OUT]),
    mode("doc", &[OUT]),
    mode("new", &[OUT, &[Lib, NoAgentFiles]]),
    mode("hook", &[OUT, &[Event]]),
    mode("hook claude --event=post-edit", &[OUT, &[Event]]),
    gated("hook claude --event=stop", &[OUT, &[Event], SIGNED]),
    mode("lsp", &[]),
    mode("cache info", &[OUT]),
    mode("cache clean", &[OUT]),
    mode("self info", &[OUT]),
    mode("self uninstall", &[OUT]),
    mode("self check", &[OUT, &[NoIdentify]]),
    // `--version` and `--rollback` choose the two modes below.
    mode("self update", &[OUT, SELF_UPDATE, &[Version, Rollback]]),
    mode(
        "self update --version",
        &[OUT, SELF_UPDATE, &[Version, AllowDowngrade]],
    ),
    mode("self update --rollback", &[OUT, SELF_UPDATE, &[Rollback]]),
    mode("--version", &[OUT]),
    mode("--help", &[OUT]),
];

/// The commands that take `flag`, by name: a mode is left out when its
/// command takes the flag anyway, and a flag that chooses a mode belongs
/// to the command.
fn takers(flag: Flag) -> Vec<&'static str> {
    let mut names: Vec<&str> = Vec::new();
    for mode in MODES.iter().filter(|mode| mode.takes(flag)) {
        let name = mode
            .name
            .strip_suffix(flag.name())
            .map_or(mode.name, str::trim_end);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let all = names.clone();
    names.retain(|name| {
        !all.iter().any(|command| {
            name.strip_prefix(command)
                .is_some_and(|rest| rest.starts_with(' '))
        })
    });
    names
}

/// The commands that take `flag`, as the CLI reference's "Used by" column
/// writes them: each command's name after `oskac`, in code spans.
#[allow(
    dead_code,
    reason = "`tests/flag_rules.rs` reads it, to check the CLI reference"
)]
pub(crate) fn used_by(flag: Flag) -> String {
    listed(flag, "", ", ", ", ")
}

/// The commands that take `flag`, as the refusal writes them.
pub(crate) fn taken_by(flag: Flag) -> String {
    listed(flag, "oskac ", ", ", " and ")
}

fn listed(flag: Flag, prefix: &str, between: &str, last: &str) -> String {
    let span = |name: &str| format!("`{prefix}{name}`");
    // A flag nearly every command takes is told by the ones that do not.
    let lacking: Vec<String> = MODES
        .iter()
        .filter(|mode| !mode.takes(flag))
        .map(|mode| span(mode.name))
        .collect();
    if lacking.len() <= 2 {
        return format!("every command but {}", lacking.join(" and "));
    }
    let mut names: Vec<String> = takers(flag).into_iter().map(span).collect();
    match names.pop() {
        Some(end) if !names.is_empty() => format!("{}{last}{end}", names.join(between)),
        Some(end) => end,
        None => String::new(),
    }
}
