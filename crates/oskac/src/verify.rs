// SPDX-License-Identifier: Apache-2.0
//! `oskac verify`: one verdict for "is this ready" (spec #1389, ticket
//! #1409). It runs the checks that exist and adds no rule: the release
//! check (`oskac check --release`), the authority baseline when one is
//! given (`--baseline=<file>`), the contract counts by status (ADR 0045)
//! and the tests (`oskac test`). Each part names its status and the next
//! command to run. The guard against a base (`oskac check --guard`, ADR
//! 0078) is not built yet, so its part says `not-run`; the verdict never
//! claims more than what ran. The exit code is `oskac check`'s: 0, 1 for
//! diagnostics or a failed test, 3 for an authority that went past the
//! baseline.

use crate::authority_gate::compared;
use crate::cli::Flags;
use crate::effects::checked;
use crate::verdict::Verdict;
use oska_check::authority_diff::Against;
use oska_check::{CheckOptions, CheckReport};
use oska_syntax::json_escape;
use std::process::{Command, ExitCode, Stdio};

/// One part of the verdict.
struct Part {
    status: &'static str,
    /// The part's own keys after `status`, as JSON members.
    detail: String,
    next: String,
}

impl Part {
    fn to_json(&self) -> String {
        format!(
            "{{\"status\":\"{}\"{},\"next\":\"{}\"}}",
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
        Part {
            status: "pass",
            detail: ",\"errors\":0".to_string(),
            next: "none".to_string(),
        }
    } else {
        Part {
            status: "fail",
            detail: format!(",\"errors\":{errors}"),
            next: format!("oskac check --release {shown}"),
        }
    };
    let guard = Part {
        status: "not-run",
        detail: ",\"reason\":\"oskac check --guard (ADR 0078) is not built yet\"".to_string(),
        next: "review the diff against the base by hand".to_string(),
    };
    let (baseline_part, widened) = baseline_part(&report, baseline, shown);
    let contracts = contracts_part(&report, shown);
    let tests = if errors == 0 {
        tests_part(path, shown)
    } else {
        Part {
            status: "skipped",
            detail: ",\"exit_code\":null".to_string(),
            next: format!("fix the diagnostics first: oskac check --release {shown}"),
        }
    };
    let failed = errors > 0 || tests.status == "fail" || baseline_part.status == "error";
    let code = if failed {
        1
    } else if widened {
        Verdict::Widened.exit_code()
    } else {
        0
    };
    let verdict = match code {
        0 => "ok",
        3 => "widened",
        _ => "failed",
    };
    let parts = [
        ("release", &release),
        ("guard", &guard),
        ("baseline", &baseline_part),
        ("contracts", &contracts),
        ("tests", &tests),
    ];
    if flags.json {
        let members: Vec<String> = parts
            .iter()
            .map(|(name, part)| format!("  \"{name}\": {}", part.to_json()))
            .collect();
        out!(
            "{{\n  \"command\": \"verify\",\n  \"path\": \"{}\",\n  \"verdict\": \"{verdict}\",\n  \"exit_code\": {code},\n{}\n}}\n",
            json_escape(shown),
            members.join(",\n")
        );
    } else {
        outln!("verify {shown}: {verdict} (exit code {code})");
        for (name, part) in parts {
            outln!("  {name}: {}; next: {}", part.status, part.next);
        }
    }
    ExitCode::from(code)
}

/// The baseline part, and whether the authority went past it.
fn baseline_part(report: &CheckReport, file: Option<&str>, shown: &str) -> (Part, bool) {
    let Some(file) = file else {
        let part = Part {
            status: "not-run",
            detail: ",\"file\":null".to_string(),
            next: format!(
                "oskac verify {shown} --baseline=<file>, or write one with oskac check --update-baseline=<file>"
            ),
        };
        return (part, false);
    };
    let detail = format!(",\"file\":\"{}\"", json_escape(file));
    if !report.diagnostics.is_empty() {
        let part = Part {
            status: "skipped",
            detail,
            next: "fix the diagnostics first".to_string(),
        };
        return (part, false);
    }
    match compared(report, Against::Baseline, file) {
        Ok(difference) if Verdict::of(report, Some(&difference)) == Verdict::Widened => {
            let part = Part {
                status: "widened",
                detail,
                next: format!(
                    "oskac check --baseline={file} {shown}; a person approves a widening by updating the baseline"
                ),
            };
            (part, true)
        }
        Ok(_) => {
            let part = Part {
                status: "pass",
                detail,
                next: "none".to_string(),
            };
            (part, false)
        }
        Err(message) => {
            let part = Part {
                status: "error",
                detail: format!("{detail},\"message\":\"{}\"", json_escape(&message)),
                next: format!("oskac check --baseline={file} {shown}"),
            };
            (part, false)
        }
    }
}

/// The contract counts of the checker, by status. Nothing is added: a
/// count says what the checker established, and no status fails here.
fn contracts_part(report: &CheckReport, shown: &str) -> Part {
    Part {
        status: "reported",
        detail: format!(
            ",\"counts\":{}",
            oska_check::contracts::counts_json(&report.contracts)
        ),
        next: format!("oskac check --format=json {shown}, key `contracts`, lists each clause"),
    }
}

/// Run `oskac test` as a child of this binary, with its output discarded.
fn tests_part(path: Option<&str>, shown: &str) -> Part {
    let next = format!("oskac test {shown}");
    let ran = std::env::current_exe().and_then(|exe| {
        let mut command = Command::new(exe);
        command.arg("test");
        command.args(path);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    });
    match ran {
        Ok(status) if status.success() => Part {
            status: "pass",
            detail: ",\"exit_code\":0".to_string(),
            next: "none".to_string(),
        },
        Ok(status) => Part {
            status: "fail",
            detail: format!(
                ",\"exit_code\":{}",
                status.code().map_or("null".to_string(), |c| c.to_string())
            ),
            next,
        },
        Err(error) => Part {
            status: "fail",
            detail: format!(
                ",\"exit_code\":null,\"message\":\"{}\"",
                json_escape(&error.to_string())
            ),
            next,
        },
    }
}
