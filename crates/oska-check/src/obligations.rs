// SPDX-License-Identifier: Apache-2.0
//! The **open obligations** of a program: what is still to do before
//! `oskac check --release` passes (spec #1389, ticket #1406).
//! `oskac obligations` prints them.
//!
//! The query reads a release check and adds no rule. Each diagnostic of
//! that check is one obligation, so the list is empty exactly when the
//! release check passes, and the two cannot disagree. A diagnostic gets
//! a kind when it is one the ticket names (a `todo()`, an unused
//! capability, a missing `match` arm, a `dbg(...)` call); any other
//! diagnostic is kind `error`, so a program the release check refuses for
//! another reason is never listed as done.
//!
//! A next step never loosens a boundary (ADR 0079): none of these kinds
//! needs `assume_trusted` or `Declassify`, and the text says so for no
//! kind. An obligation that only a person may settle is `needs_human`;
//! the kinds here are all work an agent may do.
//!
//! Lists are in source order and nothing depends on the clock, so two
//! runs on the same files print the same bytes. `docs/checker.md`
//! documents the shape.

use oska_syntax::{json_escape, Diagnostic, Span};

use crate::codes;
use crate::{CheckReport, Package};

/// What an obligation is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A `todo()` call (`E0293`).
    Todo,
    /// An unused capability parameter or field (`E0296`, `E0297`).
    UnusedCapability,
    /// A `match` that leaves values out (`E0253`).
    MissingMatchArm,
    /// A `dbg(...)` call (`E0216`).
    DebugCall,
    /// Any other diagnostic of the release check.
    Error,
}

impl Kind {
    /// The value of the `kind` key.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Todo => "todo",
            Kind::UnusedCapability => "unused_capability",
            Kind::MissingMatchArm => "missing_match_arm",
            Kind::DebugCall => "debug_call",
            Kind::Error => "error",
        }
    }
}

/// One open obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obligation {
    pub kind: Kind,
    /// The diagnostic code the release check reports for it.
    pub code: &'static str,
    /// The file the span is in.
    pub path: String,
    pub span: Span,
    /// What is open, one line: the diagnostic's message.
    pub message: String,
    /// The type a `todo()` must give; the patterns a `match` leaves out;
    /// none for the other kinds.
    pub detail: Option<String>,
    /// What to do next, one line.
    pub next_step: String,
    /// Only a person may settle it: an agent must not apply a repair.
    pub needs_human: bool,
}

/// Every open obligation of `package`, whose check as `--release` is
/// `report`, in source order. Empty exactly when `report` has no
/// diagnostics, which is when `oskac check --release` exits 0.
pub fn obligations(package: &Package, report: &CheckReport) -> Vec<Obligation> {
    let default_path = package
        .modules
        .first()
        .map(|m| m.path.clone())
        .unwrap_or_default();
    report
        .diagnostics
        .iter()
        .map(|d| of(d, report, &default_path))
        .collect()
}

fn of(d: &Diagnostic, report: &CheckReport, default_path: &str) -> Obligation {
    let path = d
        .location
        .as_ref()
        .map_or_else(|| default_path.to_string(), |l| l.path.clone());
    let (kind, detail, next_step) = match d.code {
        codes::TODO_IN_RELEASE => {
            let expected = report.index.as_ref().and_then(|index| {
                index
                    .holes
                    .iter()
                    .find(|h| h.span == d.span && index.path(h.file) == Some(path.as_str()))
                    .and_then(|h| h.expected.clone())
            });
            let step = match &expected {
                Some(ty) => format!(
                    "replace `todo()` with code that gives a value of type `{ty}`; \
                     `oskac context --function <name>` lists the names and capabilities in scope"
                ),
                None => "replace `todo()` with the code it stands for; \
                         `oskac context --function <name>` lists the names and capabilities in scope"
                    .to_string(),
            };
            (Kind::Todo, expected, step)
        }
        codes::UNUSED_AUTHORITY | codes::UNUSED_FIELD_AUTHORITY => {
            let step = match &d.fix {
                Some(fix) => format!("{}, or use it", fix.message),
                None => "remove the capability, or use it".to_string(),
            };
            (Kind::UnusedCapability, None, step)
        }
        codes::NOT_EXHAUSTIVE => {
            let missing = d
                .message
                .split_once("missing ")
                .map(|(_, rest)| rest.trim().to_string());
            let step = match &missing {
                Some(patterns) => format!("add a `match` arm for {patterns}"),
                None => "add the missing `match` arms".to_string(),
            };
            (Kind::MissingMatchArm, missing, step)
        }
        codes::DBG_IN_RELEASE => (
            Kind::DebugCall,
            None,
            "remove the `dbg(...)` call, keeping its argument".to_string(),
        ),
        code => (
            Kind::Error,
            None,
            format!("fix the error; `oskac explain {code}` says what it means"),
        ),
    };
    Obligation {
        kind,
        code: d.code,
        path,
        span: d.span,
        message: d.message.clone(),
        detail,
        next_step,
        needs_human: false,
    }
}

// ---- JSON ----------------------------------------------------------------

fn quoted(text: &str) -> String {
    format!("\"{}\"", json_escape(text))
}

/// The list as the JSON `docs/checker.md` documents: keys in this order,
/// one obligation per line, a trailing newline. `errors` is how many
/// diagnostics the program has under `--release`.
pub fn to_json(list: &[Obligation]) -> String {
    let lines: Vec<String> = list
        .iter()
        .map(|o| {
            format!(
                "{{\"kind\":\"{}\",\"code\":\"{}\",\"path\":{},\"span\":{{\"start\":{},\"end\":{}}},\
                 \"message\":{},\"detail\":{},\"next_step\":{},\"needs_human\":{}}}",
                o.kind.as_str(),
                o.code,
                quoted(&o.path),
                o.span.start,
                o.span.end,
                quoted(&o.message),
                o.detail
                    .as_ref()
                    .map_or_else(|| "null".to_string(), |d| quoted(d)),
                quoted(&o.next_step),
                o.needs_human
            )
        })
        .collect();
    format!(
        "{{\n\"command\":\"obligations\",\n\"count\":{},\n\"obligations\":{}\n}}\n",
        list.len(),
        crate::json_lines(&lines)
    )
}

/// The list as text: one line per obligation, then its next step.
pub fn to_human(list: &[Obligation]) -> String {
    if list.is_empty() {
        return "no open obligations\n".to_string();
    }
    let mut text = format!("{} open obligation(s)\n", list.len());
    for o in list {
        text.push_str(&format!(
            "{} {} {} (bytes {}..{}): {}\n  next: {}\n",
            o.kind.as_str(),
            o.code,
            o.path,
            o.span.start,
            o.span.end,
            o.message,
            o.next_step
        ));
    }
    text
}
