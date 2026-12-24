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
//! needs `assume_trusted` or `Declassify`, and the text names neither. An
//! obligation that only a person may settle is `needs_human`: the places
//! that need a lowered classification (`needs_declassify`) are always that,
//! and are never offered as a repair. `std.validate` (spec #1308) is not
//! built, so an untrusted value is listed with no suggested validator.
//! Each `requires` a call must meet is listed apart (`requirements`),
//! because it is checked at run time and the release check passes with it.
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
    /// Untrusted text or bytes where trusted is required (`E0300`).
    UntrustedValue,
    /// A value whose classification would have to be lowered: one a
    /// person must decide (`E0321`, `E0323`, `E0328`). Always `needs_human`.
    NeedsDeclassify,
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
            Kind::UntrustedValue => "untrusted_value",
            Kind::NeedsDeclassify => "needs_declassify",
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
        codes::UNTRUSTED_TEXT => (
            Kind::UntrustedValue,
            None,
            // `std.validate` (spec #1308) is not built, so no validator is
            // suggested; ADR 0079 makes a new trust assertion a widening.
            "no `std.validate` validator exists yet to suggest: take the value in a position \
             that accepts `Untrusted<...>`, or ask a person to settle how it is checked"
                .to_string(),
        ),
        codes::CLASSIFICATION_LOST | codes::SINK_CEILING | codes::HOST_CEILING => (
            Kind::NeedsDeclassify,
            None,
            "a person must decide whether this value may leave its classification; \
             do not apply a repair"
                .to_string(),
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
        message: plain_message(d.code, &d.message),
        detail,
        next_step,
        needs_human: kind == Kind::NeedsDeclassify,
    }
}

/// Phrases at which a diagnostic's message turns from what is wrong to what
/// to do about it: an offer of a trust assertion, of a declassification, or
/// of a repair for a place that only a person settles.
const OFFER_STARTS: [&str; 6] = [
    "; check it with a validator",
    "; send a `",
    "; print a `",
    ", or lower this one",
    ", so use it in a slot",
    ", or vouch for it",
];

/// Words that must not survive in an obligation's message.
const OFFER_WORDS: [&str; 6] = [
    "assume_trusted",
    "Declassify",
    "validator",
    "lower this",
    "use it in a slot",
    "vouch",
];

/// The diagnostic's message without the part that offers a trust assertion,
/// a declassification or a repair: an obligation never suggests loosening a
/// boundary (ADR 0079, ADR 0029). It fails safe: when the message still
/// holds an offer after the known phrases are cut (the source was reworded),
/// the plain message is the code alone, so nothing is offered.
fn plain_message(code: &str, message: &str) -> String {
    let end = OFFER_STARTS
        .iter()
        .filter_map(|cut| message.find(cut))
        .min()
        .unwrap_or(message.len());
    let head = &message[..end];
    if OFFER_WORDS.iter().any(|word| head.contains(word)) {
        return format!(
            "the release check reports {code}; `oskac explain {code}` says what it means"
        );
    }
    head.to_string()
}

/// A `requires` that a call must meet. `requires` is checked when the
/// function runs, so a call that has one is no open obligation: the
/// release check passes without meeting it. It is listed apart from
/// [`Obligation`]s, which keeps the list empty exactly when
/// `check --release` passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    /// The called function, named as in the authority report.
    pub callee: String,
    /// The clause as written, keyword and condition.
    pub clause: String,
    /// The file the call is in.
    pub path: String,
    /// The callee's name at the call.
    pub span: Span,
    /// What to do next, one line.
    pub next_step: String,
}

/// Each `requires` of each function the program calls, at each call, in
/// source order.
pub fn requirements(package: &Package, report: &CheckReport) -> Vec<Requirement> {
    let Some(index) = report.index.as_ref() else {
        return Vec::new();
    };
    let single = crate::context::is_single_file(package);
    let mut out = Vec::new();
    for e in &index.entries {
        if e.role != crate::position::Role::Reference
            || !matches!(
                e.kind,
                crate::position::Kind::Function | crate::position::Kind::Method
            )
        {
            continue;
        }
        let Some(source) = index
            .path(e.file)
            .and_then(|p| package.modules.iter().find(|m| m.path == p))
        else {
            continue;
        };
        // Only a call: the name is followed by `(`.
        let called = source
            .source
            .get(e.span.end..)
            .is_some_and(|rest| rest.trim_start().starts_with('('));
        if !called {
            continue;
        }
        // The name the authority report gives the function the call
        // resolves to: its definition's name where the checker resolved it
        // (a function of another module, a method), else the name written
        // in this module.
        let local = crate::context::authority_name(single, &source.module, &e.name);
        let defined = e.definition.as_ref().and_then(|place| {
            index.entries.iter().find(|d| {
                d.role == crate::position::Role::Definition
                    && d.file == place.file
                    && d.span == place.span
            })
        });
        let callee = defined
            .map(|d| d.name.clone())
            .filter(|name| report.functions.iter().any(|f| &f.name == name))
            .or_else(|| {
                let in_report = |name: &String| report.functions.iter().any(|f| &f.name == name);
                [e.name.clone(), local.clone()].into_iter().find(in_report)
            })
            .unwrap_or(local);
        for c in report
            .contracts
            .iter()
            .filter(|c| c.function == callee && c.kind == crate::contracts::ContractKind::Requires)
        {
            let clause = c
                .location
                .as_ref()
                .and_then(|l| package.modules.iter().find(|m| m.path == l.path))
                .and_then(|m| m.source.get(c.span.start..c.span.end))
                .unwrap_or_default()
                .trim()
                .to_string();
            out.push(Requirement {
                callee: callee.clone(),
                next_step: format!(
                    "make `{}` hold at this call: establish it before the call, or check it where the call is",
                    clause.trim_start_matches("requires").trim()
                ),
                clause,
                path: source.path.clone(),
                span: e.span,
            });
        }
    }
    out
}

// ---- JSON ----------------------------------------------------------------

fn quoted(text: &str) -> String {
    format!("\"{}\"", json_escape(text))
}

/// The list as the JSON `docs/checker.md` documents: keys in this order,
/// one obligation per line, a trailing newline. `count` is the number of
/// obligations; `requires` lists the calls' requirements apart from them.
pub fn to_json(list: &[Obligation], requires: &[Requirement]) -> String {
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
    let calls: Vec<String> = requires
        .iter()
        .map(|r| {
            format!(
                "{{\"kind\":\"requires\",\"callee\":{},\"requires\":{},\"path\":{},\"span\":{{\"start\":{},\"end\":{}}},\"next_step\":{}}}",
                quoted(&r.callee),
                quoted(&r.clause),
                quoted(&r.path),
                r.span.start,
                r.span.end,
                quoted(&r.next_step)
            )
        })
        .collect();
    format!(
        "{{\n\"command\":\"obligations\",\n\"count\":{},\n\"obligations\":{},\n\"requires\":{}\n}}\n",
        list.len(),
        crate::json_lines(&lines),
        crate::json_lines(&calls)
    )
}

/// The list as text: one line per obligation, then its next step.
pub fn to_human(list: &[Obligation], requires: &[Requirement]) -> String {
    let mut text = if list.is_empty() {
        "no open obligations\n".to_string()
    } else {
        format!("{} open obligation(s)\n", list.len())
    };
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
        if o.needs_human {
            text.push_str("  needs a person\n");
        }
    }
    for r in requires {
        text.push_str(&format!(
            "call {} (bytes {}..{}) must meet: {}\n  next: {}\n",
            r.callee, r.span.start, r.span.end, r.clause, r.next_step
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::plain_message;

    #[test]
    fn a_reworded_offer_is_dropped_rather_than_passed_on() {
        // A message whose offer is in words this file does not know.
        let plain = plain_message(
            "E0328",
            "`x` is `Secret`; instead pass it to a `Declassify`",
        );
        assert!(!plain.contains("Declassify"), "{plain}");
        assert!(plain.contains("E0328"), "{plain}");
    }

    #[test]
    fn a_known_offer_is_cut_and_the_fact_kept() {
        let plain = plain_message(
            "E0300",
            "expected `String`; check it with a validator, or x",
        );
        assert_eq!(plain, "expected `String`");
    }
}
