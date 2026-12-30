// SPDX-License-Identifier: Apache-2.0
//! The authority decision (ADR 0078): whether a program may be reported
//! as `ok`, run, or made into an executable, and whether a result may come
//! from the build cache.
//!
//! `dispatch` makes one [`Authority`] from the mode, `--policy` and
//! `--policy-key`, and passes it to the commands. What they can ask of it:
//!
//! - [`Authority::check`]: what `oskac check` prints and exits with, after
//!   the comparison its [`Gate`] asks for. With a policy key the signed
//!   policy decides (`enforced.rs`); with none every authority report is
//!   advisory (`advisory.rs`).
//! - [`Authority::clear`]: the only maker of a [`Cleared`], which the
//!   functions of `oskac` that run a program on the real OS or make an
//!   executable of it take. The policy is asked first, then the `--grant`
//!   file.
//! - [`Authority::test_scope`]: the only maker of a [`TestScope`], which
//!   says whether `#[integration]` tests run.
//! - [`Authority::stop_gate`]: the only maker of a [`StopDecision`], which the
//!   Stop hook's outcome of a tested target takes.
//! - [`Authority::may_reuse_check`] and
//!   [`Authority::may_reuse_executables`]: the rule for the build cache.
//!
//! A new function of `oskac` that runs or emits a program should take a
//! [`Cleared`] too, so that no caller of it can leave the gate out. The
//! types do not seal every way past the gate: `oska_run` takes a plain
//! `Program` and a `TestOptions { integration: true }`, so code here can
//! call it directly, and `check` and the Stop hook are gated only because
//! they call [`Authority::check`] and [`Authority::stop_gate`].
//!
//! Two things are kept apart. A command is **enforced** when the policy
//! gates its mode and a key is configured. A key is **configured** also
//! for a command that is not gated: its executables are then never taken
//! from the build cache, which whoever can write it could plant.

use std::path::PathBuf;
use std::process::ExitCode;

use oska_check::program::Program;
use oska_check::CheckReport;

use crate::flag_rules::Mode;
use crate::guard::WorkingCopy;
use crate::policy;
use crate::self_cmd;

mod advisory;
mod enforced;

pub(crate) use advisory::{compared, Gate};
pub(crate) use enforced::Stopped;

/// The policy settings of one run of `oskac`.
pub(crate) struct Authority {
    /// What the command line said, for a mode the policy gates; `None` for
    /// every other mode.
    signed: Option<Signed>,
    /// The Oska home, where `policy.pub` configures a key.
    home: Option<PathBuf>,
}

/// What the command line said: `--policy` and `--policy-key`.
struct Signed {
    policy: Option<String>,
    key: Option<String>,
}

/// A program the gate let through: see [`Authority::clear`].
pub(crate) struct Cleared<'a> {
    program: &'a Program,
}

impl<'a> Cleared<'a> {
    pub(crate) fn program(&self) -> &'a Program {
        self.program
    }
}

/// Which tests of a run may use real capabilities: see
/// [`Authority::test_scope`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TestScope {
    integration: bool,
}

impl TestScope {
    /// The options of a test run within this scope.
    pub(crate) fn options(
        self,
        filter: Option<&str>,
        seed: Option<u64>,
    ) -> oska_run::TestOptions<'_> {
        oska_run::TestOptions {
            integration: self.integration,
            filter,
            seed,
        }
    }
}

/// What the Stop gate learns from the policy about one package: why it
/// blocks (empty when it does not), and the signed `guard_base`.
pub(crate) struct StopDecision {
    blocks: Vec<String>,
    base: Option<String>,
}

impl StopDecision {
    pub(crate) fn blocks(&self) -> &[String] {
        &self.blocks
    }

    pub(crate) fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }
}

impl Authority {
    /// The settings for `mode`, with what `--policy` and `--policy-key`
    /// said.
    pub(crate) fn new(mode: &Mode, policy: Option<&str>, key: Option<&str>) -> Authority {
        Authority::at_home(mode, policy, key, self_cmd::oska_home())
    }

    fn at_home(
        mode: &Mode,
        policy: Option<&str>,
        key: Option<&str>,
        home: Option<PathBuf>,
    ) -> Authority {
        Authority {
            signed: mode.gated().then(|| Signed {
                policy: policy.map(str::to_string),
                key: key.map(str::to_string),
            }),
            home,
        }
    }

    /// Whether this run is a gated command with a policy key configured. A
    /// `policy.pub` that cannot be looked at counts as configured.
    pub(crate) fn enforced(&self) -> bool {
        let Some(signed) = &self.signed else {
            return false;
        };
        signed.policy.is_some() || signed.key.is_some() || self.home_key()
    }

    /// Whether a policy key is configured, also for a command that is not
    /// gated (it takes no policy flags, so only the Oska home can say).
    fn key_configured(&self) -> bool {
        self.enforced() || self.home_key()
    }

    /// Whether there is a `policy.pub` in the Oska home.
    fn home_key(&self) -> bool {
        policy::key_path(None, self.home.as_deref()).is_some_and(|key| {
            match std::fs::symlink_metadata(key) {
                Ok(_) => true,
                Err(err) => err.kind() != std::io::ErrorKind::NotFound,
            }
        })
    }

    /// Print `report` as `oskac check` does, compare it as `gate` asks,
    /// and ask the policy when it is enforced; return the exit code.
    /// `path` names the unlocated entries' file in the human report.
    pub(crate) fn check(
        &self,
        report: &CheckReport,
        json: bool,
        path: &str,
        gate: Option<Gate>,
    ) -> ExitCode {
        if self.enforced() {
            return enforced::check(self, report, json, path, gate);
        }
        match gate {
            Some(gate) => advisory::check(report, json, path, gate),
            None => crate::check::print_report(report, json, path),
        }
    }

    /// Whether what `oskac check` printed may come from the build cache: a
    /// baseline or grant is compared, and a policy verified, on every
    /// check.
    pub(crate) fn may_reuse_check(&self, gate: Option<Gate>) -> bool {
        gate.is_none() && !self.enforced()
    }

    /// Whether a native executable may be taken from, or kept in, the
    /// build cache: never with a policy key configured, gated or not,
    /// since whoever can write the cache could plant one.
    pub(crate) fn may_reuse_executables(&self) -> bool {
        !self.key_configured()
    }

    /// Ask before a program is run or an executable written. `report` is
    /// the one check of that program, with no diagnostics (the caller
    /// reports those first), and `grant` the run's `--grant` file. The
    /// policy, when enforced, decides first; then the program must stay
    /// within the grant. The error is the exit code that ends the command,
    /// with why already printed.
    pub(crate) fn clear<'a>(
        &self,
        report: &'a CheckReport,
        json: bool,
        path: &str,
        grant: Option<&str>,
        stopped: Stopped,
    ) -> Result<Cleared<'a>, ExitCode> {
        // Fail closed: a refused program's authority is incomplete.
        let Some(program) = report.runnable() else {
            return Err(ExitCode::FAILURE);
        };
        if self.enforced() {
            if let Some(code) = enforced::refuse(self, report, json, path, grant, stopped) {
                return Err(code);
            }
        }
        if let Some(code) =
            grant.and_then(|file| advisory::refuse_run(report, json, file, self.enforced()))
        {
            return Err(code);
        }
        Ok(Cleared { program })
    }

    /// Whether the tests of this run use real capabilities, `asked` being
    /// `--integration`. They are refused with a policy key: exit 3,
    /// `unauthorized`, since the policy covers no `test` block.
    pub(crate) fn test_scope(&self, asked: bool, json: bool) -> Result<TestScope, ExitCode> {
        if asked && self.enforced() {
            return Err(enforced::refuse_integration_tests(json));
        }
        Ok(TestScope { integration: asked })
    }

    /// The Stop gate's policy check and weakening guard for the target
    /// `path`, whose check is `report` (see `enforced::stop_gate`). It
    /// blocks nothing when the policy is not enforced.
    pub(crate) fn stop_gate(
        &self,
        report: &CheckReport,
        path: &str,
        manifest: Option<&str>,
        copy: impl FnOnce() -> Result<WorkingCopy, String>,
    ) -> StopDecision {
        if !self.enforced() {
            return StopDecision {
                blocks: Vec::new(),
                base: None,
            };
        }
        enforced::stop_gate(self, report, path, manifest, copy)
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::{Authority, Gate, Stopped};
    use crate::flag_rules::{self, Mode};
    use oska_check::{check_file, CheckOptions, CheckReport};
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;

    /// An Oska home of its own, with or without a `policy.pub`.
    struct Home(PathBuf);

    impl Home {
        fn new(case: &str, keyed: bool) -> Home {
            let dir = std::env::temp_dir()
                .join(format!("oska-1474-{case}-{keyed}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("a home");
            if keyed {
                std::fs::write(dir.join("policy.pub"), "not a key\n").expect("a key file");
            }
            Home(dir)
        }

        fn authority(&self, mode: &Mode, policy: Option<&str>, key: Option<&str>) -> Authority {
            Authority::at_home(mode, policy, key, Some(self.0.clone()))
        }

        fn file(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PATH: &str = "a.osk";

    fn report() -> CheckReport {
        check_file(PATH, "fn main() {\n}\n", CheckOptions::default())
    }

    fn cleared(authority: &Authority, grant: Option<&str>) -> Result<(), ExitCode> {
        let report = report();
        authority
            .clear(&report, false, PATH, grant, Stopped::Run)
            .map(|_| ())
    }

    fn stop_blocks(authority: &Authority) -> usize {
        authority
            .stop_gate(&report(), PATH, None, || Err("no copy".to_string()))
            .blocks()
            .len()
    }

    #[test]
    fn with_no_policy_key_everything_is_allowed() {
        let home = Home::new("none", false);
        let authority = home.authority(&flag_rules::RUN, None, None);
        assert!(!authority.enforced());
        assert!(authority.may_reuse_executables());
        assert!(authority.may_reuse_check(None));
        assert!(!authority.may_reuse_check(Some(Gate::Baseline("b.json"))));
        assert_eq!(cleared(&authority, None), Ok(()));
        assert!(authority.test_scope(true, false).is_ok());
        assert_eq!(stop_blocks(&authority), 0);
    }

    #[test]
    fn a_key_in_the_oska_home_enforces_the_gated_modes() {
        let home = Home::new("home", true);
        let authority = home.authority(&flag_rules::RUN, None, None);
        assert!(authority.enforced());
        assert!(!authority.may_reuse_executables());
        assert!(!authority.may_reuse_check(None));
        assert_eq!(cleared(&authority, None), Err(ExitCode::from(3)));
        assert_eq!(authority.test_scope(true, false), Err(ExitCode::from(3)));
        assert!(authority.test_scope(false, false).is_ok());
        assert_eq!(stop_blocks(&authority), 1);
    }

    #[test]
    fn a_key_named_on_the_command_line_enforces_a_gated_mode() {
        let home = Home::new("flag", false);
        let file = home.file("missing");
        for (policy, key) in [(Some(file.as_str()), None), (None, Some(file.as_str()))] {
            let authority = home.authority(&flag_rules::BUILD, policy, key);
            assert!(authority.enforced());
            assert!(!authority.may_reuse_executables());
            assert_eq!(cleared(&authority, None), Err(ExitCode::from(3)));
        }
    }

    #[test]
    fn a_configured_key_stops_reuse_in_a_mode_that_is_not_gated() {
        let home = Home::new("ungated", true);
        let authority = home.authority(&flag_rules::TEST, None, None);
        assert!(!authority.enforced());
        assert!(!authority.may_reuse_executables());
        assert!(authority.may_reuse_check(None));
        assert_eq!(cleared(&authority, None), Ok(()));
    }

    #[test]
    fn a_grant_limits_a_program_with_no_policy_key() {
        let home = Home::new("grant", false);
        let authority = home.authority(&flag_rules::RUN, None, None);
        let missing = home.file("grant.json");
        assert!(!Path::new(&missing).exists());
        assert_eq!(cleared(&authority, Some(&missing)), Err(ExitCode::FAILURE));
    }

    /// A report of `main` taking `params`.
    fn report_of(params: &str) -> CheckReport {
        let source = format!("fn main({params}) {{\n}}\n");
        check_file(PATH, &source, CheckOptions::default())
    }

    /// The file `name` in `home`, holding the authority of `report`.
    fn record_of(home: &Home, name: &str, report: &CheckReport) -> String {
        let file = home.file(name);
        super::advisory::write(report, &file, false).expect("a baseline");
        file
    }

    #[test]
    fn check_with_no_key_compares_with_the_baseline_or_grant() {
        let home = Home::new("check", false);
        let authority = home.authority(&flag_rules::CHECK, None, None);
        let narrow = report_of("io: Stdout");
        let wide = report_of("io: Stdout, clock: Clock");
        let file = record_of(&home, "narrow.json", &narrow);
        for gate in [Gate::Baseline(&file), Gate::Grant(&file)] {
            let code = |report| authority.check(report, false, PATH, Some(gate));
            assert_eq!(code(&narrow), ExitCode::SUCCESS, "{gate:?}");
            assert_eq!(code(&wide), ExitCode::from(3), "{gate:?}");
        }
        assert_eq!(authority.check(&wide, false, PATH, None), ExitCode::SUCCESS);
    }

    #[test]
    fn check_with_a_key_and_no_policy_passes_nothing() {
        let home = Home::new("check-key", true);
        let authority = home.authority(&flag_rules::CHECK, None, None);
        let report = report_of("io: Stdout");
        let file = record_of(&home, "own.json", &report);
        for gate in [None, Some(Gate::Baseline(&file)), Some(Gate::Grant(&file))] {
            let code = authority.check(&report, false, PATH, gate);
            assert_eq!(code, ExitCode::from(3), "{gate:?}");
        }
    }

    #[test]
    fn a_grant_narrower_than_the_program_stops_it() {
        let home = Home::new("narrow", false);
        let authority = home.authority(&flag_rules::RUN, None, None);
        let narrow = report_of("io: Stdout");
        let wide = report_of("io: Stdout, clock: Clock");
        let file = record_of(&home, "grant.json", &narrow);
        let code = |report| {
            authority
                .clear(report, false, PATH, Some(&file), Stopped::Run)
                .map(|_| ())
        };
        assert_eq!(code(&narrow), Ok(()));
        assert_eq!(code(&wide), Err(ExitCode::from(3)));
    }

    #[test]
    fn a_program_with_diagnostics_is_never_cleared() {
        let home = Home::new("refused", false);
        let authority = home.authority(&flag_rules::RUN, None, None);
        let report = check_file(PATH, "fn main() { x }\n", CheckOptions::default());
        assert!(authority
            .clear(&report, false, PATH, None, Stopped::Run)
            .is_err());
    }
}
