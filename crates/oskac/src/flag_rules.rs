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
    Today => "--today",
    Fips => "--fips",
}

/// A command, or one mode of it: what it is called and the flags it takes.
pub(crate) struct Mode {
    /// The command line after `oskac` that chooses the mode.
    pub(crate) name: &'static str,
    flags: &'static [&'static [Flag]],
}

impl Mode {
    /// Whether the signed authority policy gates the mode (ADR 0078): it
    /// does where the mode takes a policy to enforce.
    pub(crate) fn gated(&self) -> bool {
        self.takes(Flag::Policy)
    }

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
const CHECK_FLAGS: &[Flag] = &[
    Release,
    NoCache,
    Baseline,
    UpdateBaseline,
    Grant,
    Today,
    Fips,
];
const RUN_FLAGS: &[Flag] = &[
    Interpret, NoCache, Grant, MaxSteps, Timeout, MaxOutput, MaxMemory, Workers,
];
const TEST_FLAGS: &[Flag] = &[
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
const PROFILE_FLAGS: &[Flag] = &[MaxSteps, Timeout, MaxOutput, MaxMemory];
const BUILD_FLAGS: &[Flag] = &[
    Output,
    Target,
    NoCache,
    Embed,
    EmbedCompress,
    EmbedEncrypt,
    EmbedObscure,
];
const SELF_UPDATE_FLAGS: &[Flag] = &[KeepPrevious];

const fn mode(name: &'static str, flags: &'static [&'static [Flag]]) -> Mode {
    Mode { name, flags }
}

/// Declares each mode as a constant, which the parser chooses without a
/// lookup by name, and lists them all in `MODES`.
macro_rules! modes {
    ($($id:ident = $mode:expr;)*) => {
        $(pub(crate) const $id: Mode = $mode;)*

        /// Every command and mode.
        pub(crate) const MODES: &[Mode] = &[$($id,)*];
    };
}

modes! {
    LEX = mode("lex", &[OUT]);
    LEX_TABLES = mode("lex --tables", &[OUT, &[Tables]]);
    PARSE = mode("parse", &[OUT, &[Recover]]);
    // `--guard` is not on `check -`: standard input has no base.
    CHECK = mode("check", &[OUT, CHECK_FLAGS, &[Guard], DEPS, SIGNED]);
    CHECK_STDIN = mode("check -", &[OUT, CHECK_FLAGS, DEPS, SIGNED]);
    RUN = mode("run", &[OUT, RUN_FLAGS, DEPS, SIGNED]);
    TEST = mode("test", &[OUT, TEST_FLAGS, DEPS]);
    TEST_INTEGRATION = mode("test --integration", &[OUT, TEST_FLAGS, DEPS, SIGNED]);
    PROFILE = mode("profile", &[OUT, PROFILE_FLAGS, &[Filter]]);
    PROFILE_MAIN = mode("profile --main", &[OUT, PROFILE_FLAGS, &[Main, Grant], SIGNED]);
    PROFILE_COMPARE = mode("profile --compare", &[OUT, &[Compare]]);
    BUILD = mode("build", &[OUT, BUILD_FLAGS, DEPS, SIGNED]);
    BUILD_TARGET_WASM32 = mode(
        "build --target wasm32",
        &[OUT, BUILD_FLAGS, &[AllowVariableTime], DEPS, SIGNED],
    );
    RELEASE = mode("release", &[OUT, &[Output, Version, Key, NoCache], DEPS, SIGNED]);
    POLICY_SIGN = mode("policy sign", &[OUT, &[Key]]);
    POLICY_VERIFY = mode("policy verify", &[OUT, &[PolicyKey]]);
    POLICY_CANONICAL = mode("policy canonical", &[OUT]);
    AUDIT = mode("audit", &[OUT, DEPS]);
    FIX = mode("fix", &[OUT, &[DryRun, Placeholders, Release]]);
    FMT = mode("fmt", &[OUT, &[Check]]);
    FMT_STDIN = mode("fmt -", &[&[Check]]);
    CONTEXT = mode("context", &[OUT, &[Function, At]]);
    OBLIGATIONS = mode("obligations", &[OUT]);
    EXPLAIN_TYPE = mode("explain-type", &[OUT]);
    EFFECTS = mode("effects", &[OUT, &[Function]]);
    VERIFY = mode("verify", &[OUT, &[Baseline]]);
    CRYPTO = mode("crypto", &[OUT, &[Baseline, UpdateBaseline, Today]]);
    EXPLAIN = mode("explain", &[OUT]);
    DOC = mode("doc", &[OUT]);
    NEW = mode("new", &[OUT, &[Lib, NoAgentFiles]]);
    HOOK = mode("hook", &[OUT, &[Event]]);
    HOOK_CLAUDE_EVENT_POST_EDIT = mode("hook claude --event=post-edit", &[OUT, &[Event]]);
    HOOK_CLAUDE_EVENT_STOP = mode("hook claude --event=stop", &[OUT, &[Event], SIGNED]);
    LSP = mode("lsp", &[]);
    CACHE_INFO = mode("cache info", &[OUT]);
    CACHE_CLEAN = mode("cache clean", &[OUT]);
    SELF_INFO = mode("self info", &[OUT]);
    SELF_UNINSTALL = mode("self uninstall", &[OUT]);
    SELF_CHECK = mode("self check", &[OUT, &[NoIdentify]]);
    // `--version` and `--rollback` choose the two modes below.
    SELF_UPDATE = mode("self update", &[OUT, SELF_UPDATE_FLAGS, &[Version, Rollback]]);
    SELF_UPDATE_VERSION = mode(
        "self update --version",
        &[OUT, SELF_UPDATE_FLAGS, &[Version, AllowDowngrade]],
    );
    SELF_UPDATE_ROLLBACK = mode("self update --rollback", &[OUT, SELF_UPDATE_FLAGS, &[Rollback]]);
    PRINT_VERSION = mode("--version", &[OUT]);
    PRINT_HELP = mode("--help", &[OUT]);
}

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
    listed(flag, "", ", ", ", ", "")
}

/// The commands that take `flag`, as the refusal of the mode `refused`
/// writes them.
pub(crate) fn taken_by(flag: Flag, refused: &str) -> String {
    listed(flag, "oskac ", ", ", " and ", refused)
}

fn listed(flag: Flag, prefix: &str, between: &str, last: &str, refused: &str) -> String {
    // A command whose other mode is refused is named without that mode.
    let span = |name: &str| match refused
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix(' '))
    {
        Some(mode) => format!("`{prefix}{name}` without {mode}"),
        None => format!("`{prefix}{name}`"),
    };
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
