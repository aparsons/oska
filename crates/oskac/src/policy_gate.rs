// SPDX-License-Identifier: Apache-2.0
//! The policy gate of `oskac check` (spec #1307, ticket #1311, ADR 0078).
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
//! check `unauthorized`, and so does a key inside the workspace. There is
//! no flag that turns a configured key off.
//!
//! With no key, `check` is as before, and a `--baseline` result is labelled
//! advisory.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::OnceLock;

use oska_check::authority_diff::{diff_against, Against, AuthorityDiff, AuthorityRecord};
use oska_check::CheckReport;

use crate::authority_gate::{self, Gate};
use crate::json::{quote, Json};
use crate::verdict::{check_json, Verdict};
use crate::{policy, self_cmd};

/// The policy file looked for when `--policy` names none.
const DEFAULT_POLICY: &str = "oska-policy.json";

/// What the command line said: `--policy` and `--policy-key`.
#[derive(Debug, Default)]
struct Flags {
    policy: Option<String>,
    key: Option<String>,
}

static FLAGS: OnceLock<Flags> = OnceLock::new();

/// Turn the gate on for this run of `oskac check`.
pub(crate) fn configure(policy: Option<&str>, key: Option<&str>) {
    let _ = FLAGS.set(Flags {
        policy: policy.map(str::to_string),
        key: key.map(str::to_string),
    });
}

/// Whether this run is an `oskac check` with a policy key configured. A
/// `policy.pub` that cannot be looked at counts as configured.
pub(crate) fn enforced() -> bool {
    let Some(flags) = FLAGS.get() else {
        return false;
    };
    if flags.policy.is_some() || flags.key.is_some() {
        return true;
    }
    self_cmd::oska_home().is_some_and(|home| {
        match std::fs::symlink_metadata(home.join("policy.pub")) {
            Ok(_) => true,
            Err(err) => err.kind() != std::io::ErrorKind::NotFound,
        }
    })
}

/// `--baseline` with no key: say that the result approves nothing.
pub(crate) fn warn_baseline_alone() {
    eprintln!(
        "warning: `--baseline` without `--policy`: this result is advisory, since whoever can \
         write the baseline file can approve a widening; sign an authority policy (`oskac policy \
         sign`) to enforce it"
    );
}

/// Why the gate does not pass, and what a person would have to sign.
struct Denial {
    reason: String,
    /// The diff from what is approved (nothing, without a verified
    /// policy) to the program; `None` when it cannot be computed.
    diff: Option<Box<AuthorityDiff>>,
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
            if let Err(message) = authority_gate::write(report, file) {
                eprintln!("error: cannot write the baseline {file}: {message}");
                return ExitCode::FAILURE;
            }
            None
        }
        None => None,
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
    let outcome = assess(report, path, &file);
    let baseline_verdict = Verdict::of(report, compared.as_ref().map(|(_, _, d)| d));
    let verdict = match &outcome {
        Ok(_) => baseline_verdict,
        Err(_) => Verdict::Unauthorized,
    };
    let shown = compared
        .as_ref()
        .map(|(kind, f, d)| authority_gate::shown_diff(d, json, *kind, f));
    if json {
        let section = policy_json(&file, &outcome);
        out!(
            "{}",
            check_json(report, shown.as_deref(), Some(&section), verdict)
        );
    } else {
        let _ = crate::check::print_report(report, json, path);
        if let Some(shown) = &shown {
            out!("{shown}");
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
    if let Err(denial) = &outcome {
        eprintln!(
            "error: unauthorized: {}; a person approves this by putting the program's baseline \
             (`oskac check --update-baseline=<file>`) under `baseline` in {file}, raising its \
             `version`, and running `oskac policy sign {file} --key <key>`",
            denial.reason
        );
    }
    ExitCode::from(verdict.exit_code())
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

/// Verify the policy `file` and compare the program with what it approves.
fn assess(report: &CheckReport, path: &str, file: &str) -> Result<policy::Verified, Denial> {
    let current = AuthorityRecord::of(report);
    // Against nothing: what a person has to sign when no policy verifies.
    let nothing = |reason: String| Denial {
        reason,
        diff: diff_against(Against::Baseline, &AuthorityRecord::default(), &current)
            .ok()
            .map(Box::new),
    };
    let key = FLAGS.get().and_then(|f| f.key.as_deref());
    if let Some(key_path) = key_path(key) {
        if in_workspace(&key_path, path) {
            return Err(nothing(format!(
                "the policy key {} is inside the workspace, where the tools it limits can \
                 replace it; keep it in the Oska home or give a --policy-key outside",
                key_path.display()
            )));
        }
    }
    let verified = policy::verified(file, key)
        .map_err(|refusal| nothing(format!("{} ({})", refusal.message, refusal.kind)))?;
    let approved = approved(&verified.canonical)
        .map_err(|why| nothing(format!("the `baseline` of {file}: {why}")))?;
    let diff = diff_against(Against::Baseline, &approved, &current).map_err(&nothing)?;
    if diff.fails() {
        return Err(Denial {
            reason: format!(
                "the signed policy {file} does not cover this change: {}",
                diff.widenings().join("; ")
            ),
            diff: Some(Box::new(diff)),
        });
    }
    Ok(verified)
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

/// Whether `key`, as named or with every link followed, is under the
/// workspace of the current directory or of the checked `path`.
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
    let user_home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .and_then(|home| std::fs::canonicalize(home).ok());
    let mut roots = Vec::new();
    for start in [Path::new("."), target] {
        let Ok(start) = std::fs::canonicalize(start) else {
            continue;
        };
        roots.extend(
            start
                .ancestors()
                .filter(|dir| dir.join(".git").exists() || dir.join("oska.toml").exists())
                .map(Path::to_path_buf),
        );
        roots.push(start);
    }
    // A home directory or the file system's root is no workspace, even
    // when it is a repository or the check runs there.
    roots.retain(|root| root.parent().is_some() && Some(root) != user_home.as_ref());

    // As named (its directory resolved, the last part not followed), so a
    // link in the workspace is not used either; then where it leads.
    let named = key.file_name().and_then(|name| {
        let dir = key
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::canonicalize(dir).ok().map(|dir| dir.join(name))
    });
    let followed = std::fs::canonicalize(key).ok();
    named
        .iter()
        .chain(followed.iter())
        .any(|key| roots.iter().any(|root| key.starts_with(root)))
}

/// The `policy` object of the check report.
fn policy_json(file: &str, outcome: &Result<policy::Verified, Denial>) -> String {
    match outcome {
        Ok(verified) => format!(
            "{{\"status\":\"verified\",\"file\":{},\"version\":{},\"key\":{},\"key_file\":{}}}",
            quote(file),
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
                .map(|w| quote(w))
                .collect();
            let sign = denial.diff.as_ref().map_or_else(
                || "null".to_string(),
                |d| authority_gate::shown_diff(d, true, Against::Baseline, file),
            );
            format!(
                "{{\"status\":\"unauthorized\",\"file\":{},\"reason\":{},\"widenings\":[{}],\"sign\":{sign}}}",
                quote(file),
                quote(&denial.reason),
                widenings.join(",")
            )
        }
    }
}
