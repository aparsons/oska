// SPDX-License-Identifier: Apache-2.0
//! `oskac verify`: one verdict for "is this ready" (spec #1389, ticket
//! #1409). It runs the checks that exist and adds no rule: the release
//! check (`oskac check --release`), the authority baseline when one is
//! given (`--baseline=<file>`), the contract counts by status (ADR 0045)
//! and the tests (`oskac test`). Each part names its status and the next
//! command to run. The guard against a base (`oskac check --guard`, ADR
//! 0078) needs a base, which `verify` does not take, so its part says
//! `not-run`, and the verdict is never `ok` while a part did not run: it
//! is `incomplete`, exit code 0.
//! A failure keeps `oskac check`'s exit codes: 1 for diagnostics, a failed
//! test or a counterexample, 3 for an authority that went past the
//! baseline (3 wins over 1, as in `check`).

use crate::authority_gate::compared;
use crate::cli::Flags;
use crate::effects::checked;
use crate::verdict::Verdict;
use oska_check::authority_diff::Against;
use oska_check::contracts::ContractStatus;
use oska_check::{CheckOptions, CheckReport};
use oska_syntax::json_escape;
use std::process::{Command, ExitCode, Stdio};

/// One part of the verdict.
struct Part {
    status: &'static str,
    /// The part's own keys after `status`, as JSON members.
    detail: String,
    /// Why the part did not run, for `not-run`.
    reason: Option<String>,
    next: String,
}

impl Part {
    fn new(status: &'static str, detail: &str, next: String) -> Part {
        Part {
            status,
            detail: detail.to_string(),
            reason: None,
            next,
        }
    }

    fn not_run(detail: &str, reason: &str, next: String) -> Part {
        Part {
            reason: Some(reason.to_string()),
            ..Part::new("not-run", detail, next)
        }
    }

    fn to_json(&self) -> String {
        let reason = self.reason.as_ref().map_or_else(String::new, |r| {
            format!(",\"reason\":\"{}\"", json_escape(r))
        });
        format!(
            "{{\"status\":\"{}\"{}{reason},\"next\":\"{}\"}}",
            self.status,
            self.detail,
            json_escape(&self.next)
        )
    }
}

/// `oskac verify [path] [--baseline=<file>] [--json]`.
pub(crate) fn command(path: Option<&str>, baseline: Option<&str>, flags: Flags) -> ExitCode {
    let shown = path.unwrap_or(".");
    let options = CheckOptions {
        release: true,
        ..CheckOptions::default()
    };
    let (_, report) = match checked(path, "verify", options) {
        Ok(checked) => checked,
        Err(code) => return code,
    };
    let errors = report.diagnostics.len();
    let release = if errors == 0 {
        Part::new("pass", ",\"errors\":0", "none".to_string())
    } else {
        Part::new(
            "fail",
            &format!(",\"errors\":{errors}"),
            format!("oskac check --release {shown}"),
        )
    };
    let guard = Part::not_run(
        "",
        "oskac check --guard needs a base, which verify does not take (ADR 0078)",
        format!("oskac check --guard <base> {shown}"),
    );
    let (baseline_part, compared_verdict) = baseline_part(&report, baseline, shown);
    let contracts = contracts_part(&report, shown);
    let tests = if errors == 0 {
        tests_part(path, shown)
    } else {
        Part::new(
            "skipped",
            ",\"exit_code\":null",
            format!("fix the diagnostics first: oskac check --release {shown}"),
        )
    };
    let failed = errors > 0
        || tests.status == "fail"
        || baseline_part.status == "error"
        || contracts.status == "counterexample";
    // `check`'s verdict and exit code decide 3 over 1: an authority past
    // the baseline is 3 even when a test also failed.
    let code = match compared_verdict {
        Verdict::Widened => Verdict::Widened.exit_code(),
        _ if failed => Verdict::Diagnostics.exit_code(),
        _ => Verdict::Ok.exit_code(),
    };
    let parts = [
        ("release", &release),
        ("guard", &guard),
        ("baseline", &baseline_part),
        ("contracts", &contracts),
        ("tests", &tests),
    ];
    // `ok` is never said while a part did not run, or found no tests.
    let not_run: Vec<&str> = parts
        .iter()
        .filter(|(_, part)| part.status == "not-run" || part.status == "none-found")
        .map(|(name, _)| *name)
        .collect();
    let verdict = match code {
        0 if not_run.is_empty() => "ok",
        0 => "incomplete",
        3 => "widened",
        _ => "failed",
    };
    let reason = if verdict == "incomplete" {
        Some(format!("not established: {}", not_run.join(", ")))
    } else {
        None
    };
    if flags.json {
        let members: Vec<String> = parts
            .iter()
            .map(|(name, part)| format!("  \"{name}\": {}", part.to_json()))
            .collect();
        let reason_json = reason.as_ref().map_or_else(String::new, |r| {
            format!("  \"reason\": \"{}\",\n", json_escape(r))
        });
        out!(
            "{{\n  \"command\": \"verify\",\n  \"path\": \"{}\",\n  \"verdict\": \"{verdict}\",\n  \"exit_code\": {code},\n{reason_json}{}\n}}\n",
            json_escape(shown),
            members.join(",\n")
        );
    } else {
        outln!("verify {shown}: {verdict} (exit code {code})");
        if let Some(reason) = &reason {
            outln!("  {reason}");
        }
        for (name, part) in parts {
            match &part.reason {
                Some(why) => outln!(
                    "  {name}: {}; reason: {why}; next: {}",
                    part.status,
                    part.next
                ),
                None => outln!("  {name}: {}; next: {}", part.status, part.next),
            }
        }
    }
    ExitCode::from(code)
}

/// The baseline part, and `check`'s verdict on the comparison, from
/// [`Verdict::of`], so the precedence is `check`'s.
fn baseline_part(report: &CheckReport, file: Option<&str>, shown: &str) -> (Part, Verdict) {
    let Some(file) = file else {
        let part = Part::not_run(
            ",\"file\":null",
            "no baseline was given",
            format!(
                "oskac verify {shown} --baseline=<file>, or write one with oskac check --update-baseline=<file>"
            ),
        );
        return (part, Verdict::Ok);
    };
    // `verify` asks no signed policy, so the comparison approves nothing.
    eprintln!(
        "warning: `verify --baseline` asks no signed authority policy: this result is advisory, \
         since whoever can write the baseline file can approve a widening; `oskac check` \
         enforces a signed policy"
    );
    let detail = format!(",\"file\":\"{}\",\"advisory\":true", json_escape(file));
    if !report.diagnostics.is_empty() {
        let part = Part::new("skipped", &detail, "fix the diagnostics first".to_string());
        return (part, Verdict::Diagnostics);
    }
    match compared(report, Against::Baseline, file) {
        Ok(difference) => match Verdict::of(report, Some(&difference)) {
            Verdict::Widened => {
                let part = Part::new(
                    "widened",
                    &detail,
                    format!(
                        "oskac check --baseline={file} {shown}; a person approves a widening by updating the baseline"
                    ),
                );
                (part, Verdict::Widened)
            }
            other => (Part::new("pass", &detail, "none".to_string()), other),
        },
        Err(message) => {
            let part = Part::new(
                "error",
                &format!("{detail},\"message\":\"{}\"", json_escape(&message)),
                format!("oskac check --baseline={file} {shown}"),
            );
            (part, Verdict::Ok)
        }
    }
}

/// The contract counts of the checker, by status. Nothing is added, but
/// a `counterexample` is an input that breaks a contract: it is not a
/// clean result, so the status says `counterexample` and the verdict
/// fails. `check --release` does not fail on it (nothing produces one
/// yet, and no diagnostic code exists for it), so this is the only gate.
fn contracts_part(report: &CheckReport, shown: &str) -> Part {
    let counterexamples = report
        .contracts
        .iter()
        .filter(|c| c.status == ContractStatus::Counterexample)
        .count();
    let detail = format!(
        ",\"counts\":{}",
        oska_check::contracts::counts_json(&report.contracts)
    );
    let next = format!("oskac check --format=json {shown}, key `contracts`, lists each clause");
    let status = if counterexamples > 0 {
        "counterexample"
    } else {
        "reported"
    };
    Part::new(status, &detail, next)
}

/// Run `oskac test --json` as a child of this binary, with its output
/// read and not shown: `none-found` when the program has no tests.
fn tests_part(path: Option<&str>, shown: &str) -> Part {
    let next = format!("oskac test {shown}");
    let ran = std::env::current_exe().and_then(|exe| {
        let mut command = Command::new(exe);
        command.arg("test").arg("--json");
        command.args(path);
        command.stdin(Stdio::null()).stderr(Stdio::null()).output()
    });
    match ran {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let none = stdout
                .lines()
                .rev()
                .find(|l| l.starts_with("{\"tests\":"))
                .is_some_and(|l| l.starts_with("{\"tests\":[]"));
            if none {
                Part::new(
                    "none-found",
                    ",\"exit_code\":0",
                    "write a `test` block, then oskac test".to_string(),
                )
            } else {
                Part::new("pass", ",\"exit_code\":0", "none".to_string())
            }
        }
        Ok(output) => Part::new(
            "fail",
            &format!(
                ",\"exit_code\":{}",
                output
                    .status
                    .code()
                    .map_or("null".to_string(), |c| c.to_string())
            ),
            next,
        ),
        Err(error) => Part::new(
            "fail",
            &format!(
                ",\"exit_code\":null,\"message\":\"{}\"",
                json_escape(&error.to_string())
            ),
            next,
        ),
    }
}
