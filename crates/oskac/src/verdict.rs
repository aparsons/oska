// SPDX-License-Identifier: Apache-2.0
//! The **verdict** of `oskac check`: one value that says whether the
//! program may go on, and the exit code that says the same. With
//! `--format=json` it is the check object's last key, `verdict`, so an
//! embedder branches on one value.
//!
//! The verdict is decided here and only here: every way an authority
//! comparison fails (widened, became impure, new audit site, new kind)
//! is [`Verdict::Widened`], whatever the comparison is with.

use oska_check::authority_diff::AuthorityDiff;
use oska_check::guard::Weakening;
use oska_check::CheckReport;

/// What `oskac check` concludes about a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// No diagnostics, and no authority comparison failed: exit code 0.
    Ok,
    /// The program has diagnostics: exit code 1. Nothing is compared.
    Diagnostics,
    /// The program checks, but its authority goes past what it is
    /// compared with: exit code 3.
    Widened,
    /// The program checks, but the signed authority policy does not cover
    /// it, or cannot be verified: exit code 3. Only
    /// [`crate::policy_gate`] decides it.
    Unauthorized,
    /// The program checks, but the weakening guard reports that the tree
    /// is less checked than its base: exit code 3.
    Weakened,
}

impl Verdict {
    /// The verdict on `report`, compared with `difference` when there is
    /// one.
    pub(crate) fn of(report: &CheckReport, difference: Option<&AuthorityDiff>) -> Verdict {
        if !report.diagnostics.is_empty() {
            Verdict::Diagnostics
        } else if difference.is_some_and(AuthorityDiff::fails) {
            Verdict::Widened
        } else {
            Verdict::Ok
        }
    }

    /// The verdict on a program without diagnostics, from the weakening
    /// guard's findings.
    pub(crate) fn guarded(found: &[Weakening]) -> Verdict {
        if found.is_empty() {
            Verdict::Ok
        } else {
            Verdict::Weakened
        }
    }

    /// The value of the `verdict` key.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Diagnostics => "diagnostics",
            Verdict::Widened => "widened",
            Verdict::Unauthorized => "unauthorized",
            Verdict::Weakened => "weakened",
        }
    }

    /// The exit code of `oskac check` with this verdict.
    pub(crate) fn exit_code(self) -> u8 {
        match self {
            Verdict::Ok => 0,
            Verdict::Diagnostics => 1,
            Verdict::Widened | Verdict::Weakened | Verdict::Unauthorized => 3,
        }
    }
}

/// The check object of `oskac check --format=json`: `report`, then
/// `authority_diff` when a comparison ran (its JSON), then `policy` when
/// there is something to say about one (its JSON), then the verdict,
/// always last.
pub(crate) fn check_json(
    report: &CheckReport,
    authority_diff: Option<&str>,
    policy: Option<&str>,
    verdict: Verdict,
) -> String {
    let verdict = format!("\"{}\"", verdict.name());
    let mut extra = Vec::with_capacity(3);
    if let Some(value) = authority_diff {
        extra.push(("authority_diff", value));
    }
    if let Some(value) = policy {
        extra.push(("policy", value));
    }
    extra.push(("verdict", verdict.as_str()));
    report.to_json_with(&extra)
}

/// The check object of `oskac check --guard --format=json`: `report`, then
/// the `weakening` array, then `policy` when one is enforced (its JSON),
/// then the verdict.
pub(crate) fn guard_json(
    report: &CheckReport,
    found: &[Weakening],
    policy: Option<&str>,
    verdict: Verdict,
) -> String {
    let entries: Vec<String> = found.iter().map(Weakening::to_json).collect();
    let weakening = if entries.is_empty() {
        "[]".to_string()
    } else {
        format!("[\n    {}\n  ]", entries.join(",\n    "))
    };
    let verdict = format!("\"{}\"", verdict.name());
    let mut extra = vec![("weakening", weakening.as_str())];
    if let Some(value) = policy {
        extra.push(("policy", value));
    }
    extra.push(("verdict", verdict.as_str()));
    report.to_json_with(&extra)
}
