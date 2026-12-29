// SPDX-License-Identifier: Apache-2.0
//! The policy gate (spec #1307, tickets #1311 and #1313, ADR 0078) of
//! `oskac check`, of the Stop hook ([`stop_gate`]), and of every command that runs a program on the real OS
//! or makes an executable of it: `run`, `build`, `release` and `profile
//! --main` ([`refuse`]; `dispatch` turns it on for them). `test
//! --integration` is always refused under a key
//! ([`refuse_integration_tests`]): the authority of `test` blocks is not
//! among the functions a policy compares, so no policy can cover them yet.
//! Plain `test` and `profile` reach only stand-ins and are not gated. No
//! command takes a native executable from the build cache under a key
//! ([`key_configured`]), since whoever can write the cache could plant one.
//!
//! A policy key is **configured** when `--policy-key` or `--policy` is
//! given, or `policy.pub` is in the Oska home. Then every check compares
//! the program with the `baseline` of the signed policy (`--policy=<file>`,
//! else `oska-policy.json` in the package directory, or in the current
//! directory for a file). A program that goes past it exits 3 with the
//! verdict `unauthorized`.
//!
//! It fails closed: a policy that is missing, unsigned, changed, signed by
//! another key, older than one accepted before, or unreadable makes every
//! check `unauthorized`, and so does a key or a rollback state directory
//! inside the workspace. There is no flag that turns a configured key off.
//!
//! A policy covers one **project**: its signed `project` must be the
//! package name in the checked directory's `oska.toml`. A single file and
//! standard input have no name, so no policy covers them. Renaming a
//! package to borrow another project's policy is not detected; one key per
//! project prevents it.
//!
//! "Inside the workspace" means under the current directory, the checked
//! directory, or a repository or package above either, or directly in any
//! directory above either (the home directory and the file system's root
//! excepted). A key elsewhere that the limited tools can write, such as in
//! a sibling directory of an unmarked project or directly in the home
//! directory, cannot be detected.
//!
//! `--guard <base>` runs beside the policy, never instead of it: the
//! report carries both, `unauthorized` wins over `weakened`, and either
//! one is exit code 3. A verified policy permits a weakening that its
//! `permit_weakening` array lists as the report writes it, `id` included,
//! and every new audit site outside a `test`, which its `baseline` already
//! had to cover. The baseline diff leaves test sites out, so those need an
//! entry.
//!
//! Beside the `baseline`, the policy signs `[approved]`, the grant,
//! classification ceilings and protected files (`policy_scope.rs`), and
//! every gated command applies them. A `--grant` file must be within the
//! policy too.
//!
//! With no key, these commands are as before, and every authority report
//! is labelled advisory.

use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;

use oska_check::authority_diff::{diff_against, Against, AuthorityDiff, AuthorityRecord};
use oska_check::guard::{Weakening, WeakeningKind};
use oska_check::CheckReport;

use crate::authority_gate::{self, Gate};
use crate::guard::WorkingCopy;
use crate::json::{quote, Json};
use crate::policy::{self, DEFAULT_POLICY};
use crate::verdict::{check_json, guard_json, Verdict};
use crate::{policy_scope, self_cmd, sha256, workspace};

/// What the command line said: `--policy` and `--policy-key`.
#[derive(Debug, Default)]
struct Flags {
    policy: Option<String>,
    key: Option<String>,
}

static FLAGS: OnceLock<Flags> = OnceLock::new();

/// Turn the gate on for this run of `oskac`.
pub(crate) fn configure(policy: Option<&str>, key: Option<&str>) {
    let _ = FLAGS.set(Flags {
        policy: policy.map(str::to_string),
        key: key.map(str::to_string),
    });
}

/// Whether this run is a gated command with a policy key configured. A
/// `policy.pub` that cannot be looked at counts as configured.
pub(crate) fn enforced() -> bool {
    let Some(flags) = FLAGS.get() else {
        return false;
    };
    flags.policy.is_some() || flags.key.is_some() || home_key()
}

/// Whether a policy key is configured, also for a command that is not
/// gated (it takes no policy flags, so only the Oska home can say).
pub(crate) fn key_configured() -> bool {
    enforced() || home_key()
}

/// Whether there is a `policy.pub` in the Oska home.
fn home_key() -> bool {
    self_cmd::oska_home().is_some_and(|home| {
        match std::fs::symlink_metadata(home.join("policy.pub")) {
            Ok(_) => true,
            Err(err) => err.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

/// The `policy` object of an authority report made with no key.
pub(crate) const ADVISORY: &str = "{\"status\":\"advisory\"}";

/// Why a grant with no policy key is only advisory.
pub(crate) const GRANT_ADVISORY: &str = "`--grant` without `--policy`: this result is advisory, \
     since whoever can write the authority grant or this command can widen it; sign an authority \
     policy (`oskac policy sign`) to enforce it";

/// An authority report with no key: say that the result approves nothing.
pub(crate) fn warn_advisory(gate: Gate) {
    let why = match gate {
        Gate::Baseline(_) => {
            "`--baseline` without `--policy`: this result is advisory, since whoever can write \
             the baseline file can approve a widening"
        }
        Gate::UpdateBaseline(_) => {
            "`--update-baseline` without `--policy`: this baseline is advisory, since whoever \
             can write it can approve a widening"
        }
        Gate::Grant(_) => {
            eprintln!("warning: {GRANT_ADVISORY}");
            return;
        }
        // The guard is no authority report: it approves nothing.
        Gate::Guard(_) => return,
    };
    eprintln!("warning: {why}; sign an authority policy (`oskac policy sign`) to enforce it");
}

/// Why the gate does not pass, and what a person would have to sign.
struct Denial {
    reason: String,
    /// The diff from what is approved (nothing, without a verified
    /// policy) to the program; `None` when it cannot be computed.
    diff: Option<Box<AuthorityDiff>>,
    /// What is past the signed fields other than `baseline`, and the
    /// edits of those fields that would sign it.
    past: policy_scope::Past,
    /// A `--grant` file, and nothing of the program itself, is past the
    /// `baseline`, so the program's baseline is not what to sign.
    grant_only: bool,
}

impl Denial {
    /// What a person does to the policy `file` to approve the program.
    fn how_to_approve(&self, file: &str) -> String {
        // An audit site is signed by its digest, which only a check under
        // the policy writes: with no `policy.pub` in the Oska home, the
        // command must name the policy to be one.
        let changed = self
            .diff
            .as_ref()
            .is_some_and(|d| !d.changed_audit_sites.is_empty());
        let flag = if changed || !home_key() {
            format!(" --policy={file}")
        } else {
            String::new()
        };
        let baseline = format!(
            "putting the program's baseline (`oskac check{flag} --update-baseline=<file>`) under \
             `baseline` in {file}"
        );
        if self.past.edits.is_empty() {
            return baseline;
        }
        let widened = !self.grant_only
            && self
                .diff
                .as_ref()
                .is_some_and(|d| !d.widenings().is_empty());
        let steps: Vec<&str> = widened
            .then_some(baseline.as_str())
            .into_iter()
            .chain(self.past.edits.iter().map(|e| e.change.as_str()))
            .collect();
        format!("editing {file} ({})", steps.join("; "))
    }
}

/// `oskac check` with a policy key configured: the report, the comparison
/// `gate` asks for, and the policy's verdict.
pub(crate) fn check(report: &CheckReport, json: bool, path: &str, gate: Option<Gate>) -> ExitCode {
    // A refused program's report is incomplete: nothing is compared.
    if !report.diagnostics.is_empty() {
        return match gate {
            Some(gate) => authority_gate::check(report, json, path, gate),
            None => crate::check::print_report(report, json, path),
        };
    }
    let compared = match gate {
        Some(Gate::Baseline(file)) => Some((Against::Baseline, file)),
        Some(Gate::Grant(file)) => Some((Against::Grant, file)),
        Some(Gate::UpdateBaseline(file)) => {
            if let Err(message) = authority_gate::write(report, file, true) {
                eprintln!("error: cannot write the baseline {file}: {message}");
                return ExitCode::FAILURE;
            }
            None
        }
        Some(Gate::Guard(_)) | None => None,
    };
    let compared = match compared {
        Some((kind, file)) => match authority_gate::compared(report, kind, file) {
            Ok(difference) => Some((kind, file, difference)),
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    if matches!(gate, Some(Gate::Baseline(_))) && FLAGS.get().is_some_and(|f| f.policy.is_none()) {
        eprintln!(
            "warning: `--baseline` without `--policy`: the policy key is configured, so the \
             signed policy {DEFAULT_POLICY} decides; the baseline file alone approves nothing"
        );
    }

    let file = policy_file(path);
    let grant = match gate {
        Some(Gate::Grant(grant)) => Some(grant),
        _ => None,
    };
    let outcome = assess(report, path, &file, grant, manifest_of(path).as_deref());
    let guard = match gate {
        Some(Gate::Guard(base)) => Some((base, crate::guard::findings(path, base))),
        _ => None,
    };
    // A guard that could not compare passes nothing, but does not hide
    // that the policy refuses the program.
    if let Some((_, Err(message))) = &guard {
        eprintln!("error: {message}");
        if outcome.is_ok() {
            if !json {
                let _ = crate::check::print_report(report, json, path);
            }
            return ExitCode::FAILURE;
        }
    }
    let found = guard
        .as_ref()
        .and_then(|(base, found)| Some((*base, found.as_ref().ok()?.as_slice())));
    let baseline_verdict = Verdict::of(report, compared.as_ref().map(|(_, _, d)| d));
    let permitted = Permitted::of(outcome.as_ref().ok());
    let entries: Vec<(&Weakening, String, bool)> = found
        .iter()
        .flat_map(|(_, found)| *found)
        .map(|entry| permitted.judge(entry))
        .collect();
    let refused: Vec<Weakening> = entries
        .iter()
        .filter(|(_, _, permitted)| !permitted)
        .map(|(entry, _, _)| (*entry).clone())
        .collect();
    let verdict = match (&outcome, found) {
        (Err(_), _) => Verdict::Unauthorized,
        (Ok(_), Some(_)) => Verdict::guarded(&refused),
        (Ok(_), None) => baseline_verdict,
    };
    let shown = compared
        .as_ref()
        .map(|(kind, f, d)| authority_gate::shown_diff(d, json, *kind, f));
    if json {
        let section = policy_json(&file, &outcome);
        let written: Vec<String> = entries.iter().map(|(_, json, _)| json.clone()).collect();
        let object = match found {
            Some(_) => guard_json(report, &written, Some(&section), verdict),
            None => check_json(report, shown.as_deref(), Some(&section), verdict),
        };
        out!("{object}");
    } else {
        let _ = crate::check::print_report(report, json, path);
        if let Some(shown) = &shown {
            out!("{shown}");
        }
        if let Some((base, _)) = found {
            let lines: Vec<String> = entries
                .iter()
                .map(|(entry, _, permitted)| {
                    let note = if *permitted {
                        " (permitted by the signed policy)"
                    } else {
                        ""
                    };
                    format!("{}{note}", entry.to_human())
                })
                .collect();
            crate::guard::print_section(base, &lines);
        }
        match &outcome {
            Ok(verified) => outln!(
                "policy: verified {file}, version {}, signed with key {}",
                verified.version,
                verified.fingerprint
            ),
            Err(denial) => {
                if let Some(diff) = &denial.diff {
                    out!(
                        "{}",
                        authority_gate::shown_diff(diff, false, Against::Baseline, &file)
                    );
                }
            }
        }
    }
    if let Some((kind, f, _)) = &compared {
        if baseline_verdict == Verdict::Widened {
            eprintln!("error: {}", authority_gate::widened_message(*kind, f));
        }
    }
    if let Some((base, _)) = found {
        crate::guard::explain(base, !refused.is_empty());
        if !refused.is_empty() && outcome.is_ok() {
            eprintln!(
                "error: a person approves a flagged change by copying its `weakening` entry \
                 (`--format=json`) into `permit_weakening` of {file}, raising its `version`, and \
                 running `oskac policy sign {file} --key <key>`"
            );
        }
    }
    if let Err(denial) = &outcome {
        eprintln!("error: {}", unauthorized_message(denial, &file));
    }
    ExitCode::from(verdict.exit_code())
}

/// What the Stop gate learns from the policy about one package: why it
/// blocks (empty when it does not), and the signed `guard_base`.
pub(crate) struct Gated {
    pub(crate) blocks: Vec<String>,
    pub(crate) base: Option<String>,
}

/// The Stop gate's policy check and weakening guard for the target `path`,
/// whose check is `report`, with a policy key configured. `manifest` is the
/// `oska.toml` that was checked, which the policy judges; `None` for a
/// single file.
///
/// The base the guard compares with is `guard_base` of the verified policy,
/// a full commit id: whoever can write the workspace can commit and move
/// any ref, but cannot sign another id, and an id names one tree. `HEAD` is
/// compared too, which also catches the uncommitted removal of what was
/// added since `guard_base`; a commit hides that from it.
pub(crate) fn stop_gate(
    report: &CheckReport,
    path: &str,
    manifest: Option<&str>,
    copy: impl FnOnce() -> Result<WorkingCopy, String>,
) -> Gated {
    let mut gated = Gated {
        blocks: Vec::new(),
        base: None,
    };
    let file = policy_file(path);
    let verified = match assess(report, path, &file, None, manifest) {
        Ok(verified) => verified,
        Err(denial) => {
            gated.blocks.push(unauthorized_message(&denial, &file));
            return gated;
        }
    };
    let base = Json::parse(&verified.canonical)
        .ok()
        .and_then(|policy| Some(policy.get("guard_base")?.as_str()?.to_string()))
        .filter(|id| {
            matches!(id.len(), 40 | 64)
                && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
    let Some(base) = base else {
        gated.blocks.push(format!(
            "unauthorized: the signed policy {file} has no `guard_base` (the full id of a \
             reviewed commit), so the stop gate has no base that cannot be moved to compare \
             with; a person adds it, raises `version`, and runs `oskac policy sign {file} \
             --key <key>`"
        ));
        return gated;
    };
    // The id itself, never a ref that happens to be named like one.
    if let Err(why) = crate::base::pinned(path, &base) {
        gated.blocks.push(why);
        return gated;
    }
    gated.base = Some(base.clone());
    let permitted = Permitted::of(Some(&verified));
    let mut seen = Vec::new();
    let copy = match copy() {
        Ok(copy) => copy,
        Err(why) => {
            gated.blocks.push(crate::guard::cannot(&base, why));
            return gated;
        }
    };
    for against in [base.as_str(), "HEAD"] {
        let found = match copy.findings(against) {
            Ok(found) => found,
            Err(why) => {
                gated.blocks.push(why);
                break;
            }
        };
        for entry in &found {
            let (entry, json, permitted) = permitted.judge(entry);
            if !permitted && !seen.contains(&json) {
                seen.push(json);
                gated.blocks.push(format!(
                    "weakened against {against}: {} (restore it, or a person copies its entry \
                     from `oskac check --guard {against} --format=json {path}` into \
                     `permit_weakening` of {file} and signs)",
                    entry.to_human()
                ));
            }
        }
    }
    gated
}

/// Why the policy refuses, and how a person approves it, without `error: `.
fn unauthorized_message(denial: &Denial, file: &str) -> String {
    format!(
        "unauthorized: {}; a person approves this by {}, raising its \
         `version`, and running `oskac policy sign {file} --key <key>`",
        denial.reason,
        denial.how_to_approve(file)
    )
}

/// What a command the policy refuses would have done.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Stopped {
    /// `run` or `profile --main`.
    Run,
    Build,
    Release,
}

/// Refuse `test --integration` under a policy key: exit 3, `unauthorized`.
/// Its tests use real capabilities (`t.fs`, `t.net`, ...), and the policy
/// compares no authority of a `test` block.
pub(crate) fn refuse_integration_tests(json: bool) -> ExitCode {
    let message = "unauthorized: `test --integration` runs tests on the real operating system, \
                   and the signed authority policy does not cover what `test` blocks can do; \
                   no test was run. Run `oskac test` without `--integration`";
    let verdict = Verdict::Unauthorized;
    if json {
        outln!(
            "{{\"ok\":false,\"error\":\"unauthorized\",\"message\":{},\"verdict\":\"{}\"}}",
            quote(message),
            verdict.name()
        );
    } else {
        eprintln!("error: {message}");
    }
    ExitCode::from(verdict.exit_code())
}

/// Ask the policy before a program is run or an executable written.
/// `report` is the one check of that program, with no diagnostics (the
/// caller reports those first), and `grant` the run's `--grant` file.
/// `None` when the command may go on: the gate is off, or the policy covers
/// the program and the grant. Otherwise the exit code that ends the command,
/// 3 as for `check`, with the diff to sign and why on standard error, and
/// with `--format=json` one object with `policy` and `verdict`: on standard
/// error for a run, as its refusals are, and on standard output for a build
/// or release.
pub(crate) fn refuse(
    report: &CheckReport,
    json: bool,
    path: &str,
    grant: Option<&str>,
    stopped: Stopped,
) -> Option<ExitCode> {
    if !enforced() {
        return None;
    }
    // Fail closed: a refused program's authority is incomplete.
    if !report.diagnostics.is_empty() {
        return Some(ExitCode::FAILURE);
    }
    let file = policy_file(path);
    let outcome = assess(report, path, &file, grant, manifest_of(path).as_deref());
    let Err(denial) = &outcome else {
        return None;
    };
    let done = match stopped {
        Stopped::Run => "the program was not run",
        Stopped::Build => "nothing was built",
        Stopped::Release => "nothing was released",
    };
    let message = format!("{}; {done}", unauthorized_message(denial, &file));
    let verdict = Verdict::Unauthorized;
    if json {
        // One object on one line: the diff's strings escape line breaks.
        let section: String = policy_json(&file, &outcome)
            .lines()
            .map(str::trim_start)
            .collect();
        let fields = format!("\"policy\":{section},\"verdict\":\"{}\"", verdict.name());
        match stopped {
            Stopped::Run => eprintln!("{{{fields},\"error\":{}}}", quote(&message)),
            Stopped::Build => outln!("{{\"output\":null,\"diagnostics\":[],{fields}}}"),
            Stopped::Release => outln!("{{\"directory\":null,\"diagnostics\":[],{fields}}}"),
        }
    } else if let Some(diff) = &denial.diff {
        eprint!(
            "{}",
            authority_gate::shown_diff(diff, false, Against::Baseline, &file)
        );
    }
    if !json || !matches!(stopped, Stopped::Run) {
        eprintln!("error: {message}");
    }
    Some(ExitCode::from(verdict.exit_code()))
}

/// What a verified policy permits of the guard's findings; nothing without
/// one.
struct Permitted {
    verified: bool,
    entries: Vec<Json>,
}

impl Permitted {
    fn of(verified: Option<&policy::Verified>) -> Permitted {
        let entries = verified
            .and_then(|v| Json::parse(&v.canonical).ok())
            .and_then(|policy| match policy.get("permit_weakening") {
                Some(Json::Arr(entries)) => Some(entries.clone()),
                _ => None,
            })
            .unwrap_or_default();
        Permitted {
            verified: verified.is_some(),
            entries,
        }
    }

    /// The entry, its JSON with the `id` of the change and, when the
    /// policy permits it, `"permitted":true`, and whether it does.
    fn judge<'a>(&self, entry: &'a Weakening) -> (&'a Weakening, String, bool) {
        let mut json = entry.to_json();
        json.pop();
        let digest = sha256::digest(format!("{json}\n{}", entry.subject).as_bytes());
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        json.push_str(&format!(",\"id\":\"sha256:{hex}\"}}"));
        // The policy is canonical: its keys are sorted.
        let listed = Json::parse(&json)
            .and_then(|value| policy::sorted(&value))
            .is_ok_and(|value| self.entries.contains(&value));
        // The guard names a test's sites `test "..."`; no function can be.
        let audit = matches!(entry.kind, WeakeningKind::NewAuditSite { .. })
            && !entry.name.starts_with("test \"");
        let permitted = self.verified && (audit || listed);
        if permitted {
            json.pop();
            json.push_str(",\"permitted\":true}");
        }
        (entry, json, permitted)
    }
}

fn policy_file(path: &str) -> String {
    match &FLAGS.get().and_then(|f| f.policy.clone()) {
        Some(file) => file.clone(),
        None if Path::new(path).is_dir() => Path::new(path)
            .join(DEFAULT_POLICY)
            .to_string_lossy()
            .into_owned(),
        None => DEFAULT_POLICY.to_string(),
    }
}

/// Verify the policy `file` and compare the program, and the `grant` file
/// if any, with what it approves.
fn assess(
    report: &CheckReport,
    path: &str,
    file: &str,
    grant: Option<&str>,
    manifest: Option<&str>,
) -> Result<policy::Verified, Denial> {
    let current = AuthorityRecord::sealed(report, sha256::digest);
    // Against nothing: what a person has to sign when no policy verifies.
    let nothing = |reason: String| Denial {
        reason,
        diff: diff_against(Against::Baseline, &AuthorityRecord::default(), &current)
            .ok()
            .map(Box::new),
        past: policy_scope::Past::default(),
        grant_only: false,
    };
    let key = FLAGS.get().and_then(|f| f.key.as_deref());
    if let Some(key_path) = key_path(key) {
        if in_workspace(&key_path, path) {
            return Err(nothing(format!(
                "the policy key {} is inside the workspace (or cannot be resolved), where the tools it limits can \
                 replace it; keep it in the Oska home or give a --policy-key outside",
                key_path.display()
            )));
        }
    }
    // Whoever can delete the last accepted version can roll the policy back.
    if let Some(state) = self_cmd::oska_home().map(|home| home.join("policy")) {
        if in_workspace(&state, path) {
            return Err(nothing(format!(
                "the rollback state directory {} is inside the workspace (or cannot be \
                 resolved), where the tools the \
                 policy limits can reset it; keep the Oska home (OSKA_HOME) outside",
                state.display()
            )));
        }
    }
    let verified = policy::verified(file, key)
        .map_err(|refusal| nothing(format!("{} ({})", refusal.message, refusal.kind)))?;
    let Some((manifest, name)) = manifest.and_then(|text| Some((text, project_name(text)?))) else {
        return Err(nothing(format!(
            "a single file or standard input has no project name, so no policy covers it; check \
             a package directory whose oska.toml names the project `{}`",
            verified.project
        )));
    };
    if name != verified.project {
        return Err(nothing(format!(
            "the signed policy {file} is for the project `{}`, not `{name}`",
            verified.project
        )));
    }
    let approved = approved(&verified.canonical)
        .map_err(|why| nothing(format!("the `baseline` of {file}: {why}")))?;
    let mut diff = diff_against(Against::Baseline, &approved, &current).map_err(&nothing)?;
    diff.check_digests(&approved, &current);
    let mut scope = policy_scope::violations(&verified.canonical, path, manifest, &current, grant)
        .map_err(|why| nothing(format!("{file}: {why}")))?;
    let program = diff.widenings();
    let program_past = !program.is_empty() || !scope.said.is_empty();
    let mut past = program;
    past.extend(scope.said.iter().cloned());
    let mut shown = diff;
    let mut grant_past = false;
    if let Some(grant) = grant {
        let wider = within(&approved, grant).map_err(|why| {
            nothing(format!(
                "the grant {grant} cannot be compared with the signed policy: {why}"
            ))
        })?;
        if wider.fails() {
            grant_past = true;
            let widenings = wider.widenings().join("; ");
            let said = format!("the grant {grant} is wider than the signed policy {file}");
            past.push(format!("{said}: {widenings}"));
            scope.said.push(format!("{said}: {widenings}"));
            scope.edits.push(policy_scope::Edit {
                field: "baseline".to_string(),
                change: format!(
                    "adding to `baseline` what the grant allows beyond it, copied from {grant}: \
                     {widenings}"
                ),
            });
            // What to sign is the grant's diff, unless the program has one.
            if shown.widenings().is_empty() {
                shown = wider;
            }
        }
    }
    if !past.is_empty() {
        return Err(Denial {
            reason: format!(
                "the signed policy {file} does not cover this change: {}",
                past.join("; ")
            ),
            diff: Some(Box::new(shown)),
            past: scope,
            grant_only: grant_past && !program_past,
        });
    }
    Ok(verified)
}

/// How the authority grant in the file `grant` goes past what the signed
/// policy approves.
fn within(approved: &AuthorityRecord, grant: &str) -> Result<AuthorityDiff, String> {
    let text = std::fs::read_to_string(grant).map_err(|err| err.to_string())?;
    let granted = AuthorityRecord::read(&text)?;
    diff_against(Against::Baseline, approved, &granted)
}

/// The `oska.toml` of the checked directory `path`. `None` for a file,
/// standard input, or a manifest that cannot be read.
fn manifest_of(path: &str) -> Option<String> {
    if !Path::new(path).is_dir() {
        return None;
    }
    std::fs::read_to_string(Path::new(path).join(oska_check::MANIFEST_PATH)).ok()
}

/// The project a policy must name: the package name in `manifest`, if it
/// has a readable one.
fn project_name(manifest: &str) -> Option<String> {
    let manifest = oska_check::parse_manifest(oska_check::MANIFEST_PATH, manifest).ok()?;
    Some(manifest.name)
}

/// What the verified policy approves: its `baseline`, or nothing.
fn approved(canonical: &str) -> Result<AuthorityRecord, String> {
    let policy = Json::parse(canonical)?;
    match policy.get("baseline") {
        Some(baseline) => {
            let mut text = String::new();
            baseline.write(&mut text);
            AuthorityRecord::read(&text)
        }
        None => Ok(AuthorityRecord::default()),
    }
}

/// The key file that would be read.
fn key_path(flag: Option<&str>) -> Option<PathBuf> {
    match flag {
        Some(path) => Some(PathBuf::from(path)),
        None => self_cmd::oska_home().map(|home| home.join("policy.pub")),
    }
}

/// `path` with every link followed, also when its end does not exist yet.
/// `None` when that cannot be said: a dangling link, or `..` after a part
/// that does not exist.
fn resolve(path: &Path) -> Option<PathBuf> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    let path = std::env::current_dir().ok()?.join(path);
    for existing in path.ancestors() {
        if let Ok(mut resolved) = std::fs::canonicalize(existing) {
            for part in path.strip_prefix(existing).ok()?.components() {
                match part {
                    Component::Normal(name) => resolved.push(name),
                    Component::CurDir => {}
                    _ => return None,
                }
            }
            return Some(resolved);
        }
        if std::fs::symlink_metadata(existing).is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
    }
    None
}

/// Whether `key` (a file or directory the gate trusts), as named or with
/// every link followed, is in the workspace of the current directory or of
/// the checked `path` (see the module documentation), or cannot be
/// resolved.
fn in_workspace(key: &Path, path: &str) -> bool {
    let target = Path::new(path);
    let target = if target.is_dir() {
        Some(target)
    } else {
        target.parent()
    };
    let target = target
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // Not even when the check runs there.
    let shared = workspace::home_or_root();
    let mut roots = Vec::new();
    let mut above = Vec::new();
    for start in [Path::new("."), target] {
        let Ok(start) = std::fs::canonicalize(start) else {
            continue;
        };
        roots.extend(
            std::iter::once(start.as_path())
                .chain(workspace::repositories_and_packages(&start))
                .filter(|dir| !shared(dir))
                .map(Path::to_path_buf),
        );
        // With no marker, what sits directly in a directory above the
        // project may still be its to write.
        above.extend(
            start
                .ancestors()
                .filter(|dir| !shared(dir))
                .map(Path::to_path_buf),
        );
    }

    // As named (its directory resolved, the last part not followed), so a
    // link in the workspace is not used either; then where it leads.
    let named = key.file_name().and_then(|name| {
        let dir = key.parent().unwrap_or(Path::new("."));
        resolve(dir).map(|dir| dir.join(name))
    });
    let (Some(named), Some(followed)) = (named, resolve(key)) else {
        return true;
    };
    [named, followed].iter().any(|key| {
        roots.iter().any(|root| key.starts_with(root))
            || key
                .parent()
                .is_some_and(|dir| above.iter().any(|a| a == dir))
    })
}

/// The `policy` object of the check report.
fn policy_json(file: &str, outcome: &Result<policy::Verified, Denial>) -> String {
    match outcome {
        Ok(verified) => format!(
            "{{\"status\":\"verified\",\"file\":{},\"project\":{},\"version\":{},\"key\":{},\"key_file\":{}}}",
            quote(file),
            quote(&verified.project),
            verified.version,
            quote(&verified.fingerprint),
            quote(&verified.key_file)
        ),
        Err(denial) => {
            let widenings: Vec<String> = denial
                .diff
                .as_ref()
                .map_or_else(Vec::new, |d| d.widenings())
                .iter()
                .chain(&denial.past.said)
                .map(|w| quote(w))
                .collect();
            let sign = denial.diff.as_ref().map_or_else(
                || "null".to_string(),
                |d| authority_gate::shown_diff(d, true, Against::Baseline, file),
            );
            let fields: Vec<String> = denial
                .past
                .edits
                .iter()
                .map(|e| {
                    format!(
                        "{{\"field\":{},\"change\":{}}}",
                        quote(&e.field),
                        quote(&e.change)
                    )
                })
                .collect();
            let fields = if fields.is_empty() {
                String::new()
            } else {
                format!(",\"sign_fields\":[{}]", fields.join(","))
            };
            format!(
                "{{\"status\":\"unauthorized\",\"file\":{},\"reason\":{},\"widenings\":[{}],\"sign\":{sign}{fields}}}",
                quote(file),
                quote(&denial.reason),
                widenings.join(",")
            )
        }
    }
}
