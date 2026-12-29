// SPDX-License-Identifier: Apache-2.0
//! "Did you mean" suggestions: the one place that picks the closest known
//! name to an unknown one and turns it into a message and a fix.

use oska_syntax::{Applicability, Diagnostic, Edit, Span};

use crate::codes;
use crate::prelude::StdModule;

/// A diagnostic `code` about the unknown `name` at `span`. When exactly
/// one of `candidates` is close enough, the message asks whether it was
/// meant and the fix replaces `name` with it.
pub fn unknown(
    code: &'static str,
    message: impl Into<String>,
    name: &str,
    span: Span,
    candidates: &[&str],
) -> Diagnostic {
    let pairs: Vec<(&str, &str)> = candidates.iter().map(|c| (*c, *c)).collect();
    unknown_written(code, message, name, span, &pairs)
}

/// [`unknown`], where each candidate is compared by its first element and
/// written by the fix as its second, such as `Empty` written
/// `Shape.Empty`.
pub fn unknown_written(
    code: &'static str,
    message: impl Into<String>,
    name: &str,
    span: Span,
    candidates: &[(&str, &str)],
) -> Diagnostic {
    let message = message.into();
    let names: Vec<&str> = candidates.iter().map(|(n, _)| *n).collect();
    let suggestion = closest(name, &names)
        .and_then(|n| candidates.iter().find(|(c, _)| *c == n))
        .map(|(_, written)| *written);
    match suggestion {
        Some(suggestion) => replacing(code, &message, span, suggestion),
        None => Diagnostic::new(code, message, span),
    }
}

/// A diagnostic `code` about the unknown name at `span`, which another
/// language uses for `suggestion` (see [`crate::foreign_names`]).
pub(crate) fn foreign(
    code: &'static str,
    message: impl Into<String>,
    span: Span,
    suggestion: &str,
) -> Diagnostic {
    replacing(code, &message.into(), span, suggestion)
}

/// `message` asking whether `suggestion` was meant, with the fix that
/// writes it at `span`.
fn replacing(code: &'static str, message: &str, span: Span, suggestion: &str) -> Diagnostic {
    Diagnostic::new(
        code,
        format!("{message}; did you mean `{suggestion}`?"),
        span,
    )
    .with_fix(
        format!("replace with `{suggestion}`"),
        vec![Edit {
            span,
            replacement: suggestion.to_string(),
        }],
    )
    // The name is a guess at what was meant.
    .applicable(Applicability::Maybe)
}

/// `name` at `span` written unqualified, though it is declared by
/// `module`, which a plain `use` imports only as a module. The fix
/// qualifies it, as `sql.Db`. A name the module does not export is
/// private to it (`E0360`), with no fix.
pub fn qualify(module: &StdModule, span: Span, name: &str) -> Diagnostic {
    let (path, prefix) = (module.path, module.name());
    if !module.exports_name(name) {
        return Diagnostic::new(
            codes::PRIVATE_TO_MODULE,
            format!("`{name}` is private to `{path}`"),
            span,
        );
    }
    Diagnostic::new(
        codes::QUALIFIED_ONLY,
        format!(
            "`{name}` is in `{path}`, which `use {path}` imports as a module; \
             write `{prefix}.{name}`, or import it with `use {path}.{{{name}}}`"
        ),
        span,
    )
    .with_fix(
        format!("write `{prefix}.{name}`"),
        vec![Edit {
            span: Span {
                start: span.start,
                end: span.start,
            },
            replacement: format!("{prefix}."),
        }],
    )
    // The export may be a capability, such as `sql.Db`: naming it gives
    // the function its authority, so the fix is never `machine`.
    .applicable(Applicability::Maybe)
}

/// The refusal of `name`, which no module in scope declares but exactly
/// one `std.*` module exports: the program has not written the `use` that
/// brings it in (ADR 0052 moved `Approver` and `TestContext` out of the
/// prelude). The message names the module. `None` when no one module
/// exports `name`.
pub fn needs_import(code: &'static str, noun: &str, name: &str, span: Span) -> Option<Diagnostic> {
    let mut owners = crate::prelude::STD_MODULES
        .iter()
        .filter(|m| !m.written_in_oska && m.exports_name(name));
    let module = owners.next().filter(|_| owners.next().is_none())?;
    Some(Diagnostic::new(
        code,
        format!(
            "unknown {noun} `{name}`: it is in `{path}`; add `use {path}.{{{name}}}`",
            path = module.path
        ),
        span,
    ))
}

/// `module.name`, where `module` does not export `name`, at `span`. The
/// fix uses the closest export.
pub fn not_exported(module: &StdModule, name: &str, span: Span) -> Diagnostic {
    unknown(
        codes::NOT_EXPORTED,
        format!("`{}` has no `{name}`", module.path),
        name,
        span,
        &module.exports(),
    )
}

/// The single candidate closest to `name`, if one is close enough: at
/// most a third of the name's length in edits (at least one), ignoring
/// case. A tie means no suggestion.
pub(crate) fn closest<'c>(name: &str, candidates: &[&'c str]) -> Option<&'c str> {
    let limit = (name.chars().count() / 3).max(1);
    let mut best: Option<(usize, &str)> = None;
    let mut tied = false;
    for &candidate in candidates {
        let d = distance(&name.to_lowercase(), &candidate.to_lowercase());
        if d > limit {
            continue;
        }
        match best {
            Some((best_d, best_name)) if d == best_d && best_name != candidate => tied = true,
            Some((best_d, _)) if d >= best_d => {}
            _ => {
                best = Some((d, candidate));
                tied = false;
            }
        }
    }
    if tied {
        None
    } else {
        best.map(|(_, candidate)| candidate)
    }
}

/// Up to `max` candidates close to `name`, nearest first, then in
/// alphabetical order: the same closeness as [`closest`], but every name
/// within the limit rather than a single one, and a tie is kept.
pub(crate) fn closest_many<'c>(name: &str, candidates: &[&'c str], max: usize) -> Vec<&'c str> {
    let limit = (name.chars().count() / 3).max(1);
    let lowered = name.to_lowercase();
    let mut near: Vec<(usize, &str)> = candidates
        .iter()
        .map(|&c| (distance(&lowered, &c.to_lowercase()), c))
        .filter(|(d, _)| *d <= limit)
        .collect();
    near.sort_unstable();
    near.dedup();
    near.into_iter().take(max).map(|(_, c)| c).collect()
}

/// Edit distance, counting an adjacent transposition as one edit.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use oska_syntax::Span;

    use crate::codes;
    use crate::prelude;

    /// No `std` module declares a private item yet, so the private case is
    /// tested here rather than through a module.
    #[test]
    fn a_private_name_has_its_own_code_and_no_fix() {
        let sql = prelude::std_module("std.sql").expect("std.sql exists");
        let span = Span { start: 0, end: 4 };
        let private = super::qualify(sql, span, "Conn");
        assert_eq!(private.code, codes::PRIVATE_TO_MODULE);
        assert!(private.fix.is_none());
        let export = super::qualify(sql, span, "Db");
        assert_eq!(export.code, codes::QUALIFIED_ONLY);
        assert!(export.fix.is_some());
    }
}
