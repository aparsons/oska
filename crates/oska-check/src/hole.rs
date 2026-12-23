// SPDX-License-Identifier: Apache-2.0
//! The hole note: what a `todo()` tells the author in a normal check.
//!
//! A `todo()` marks code that is not written yet. In a normal check it
//! refuses nothing; this note says what belongs there: the type the call
//! must give, the names of that type in scope, and the capabilities the
//! code there may use, so an agent can fill the hole without asking
//! (spec #1389). Under `--release` the note is not made: `E0293` refuses
//! the call there, as it always did.
//!
//! The facts come from the position index (`position.rs`), which records
//! them in its one walk of the checked module.

use oska_syntax::{Diagnostic, Severity};

use crate::codes;
use crate::link::Modules;
use crate::position::{Hole, PositionIndex};

/// One note per `todo()` call of the program's own code, in source order.
/// `modules` leaves out a call in a `std` module written in Oska, which is
/// the toolchain's code.
pub(crate) fn notes(index: &PositionIndex, modules: &Modules) -> Vec<Diagnostic> {
    index
        .holes
        .iter()
        .filter(|hole| !modules.in_std(hole.span.start))
        .map(note)
        .collect()
}

/// The note of one hole.
fn note(hole: &Hole) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(codes::HOLE, message(hole), hole.span);
    diagnostic.severity = Severity::Note;
    diagnostic
}

/// The values of the hole's expected type in scope, then its capabilities,
/// in the one wording `docs/checker.md` shows.
fn message(hole: &Hole) -> String {
    let mut text = String::from("`todo()` is not written yet");
    match &hole.expected {
        Some(expected) => {
            text.push_str(&format!("; it must give a value of type `{expected}`."));
            let same: Vec<String> = hole
                .names
                .iter()
                .filter(|n| n.ty.as_deref() == Some(expected.as_str()))
                .map(|n| format!("`{}`", n.name))
                .collect();
            if same.is_empty() {
                text.push_str(" No name of that type is in scope.");
            } else {
                text.push_str(&format!(
                    " Names of that type in scope: {}.",
                    same.join(", ")
                ));
            }
        }
        None => text.push_str("; the type it must give is not known here."),
    }
    let held: Vec<String> = hole
        .names
        .iter()
        .filter(|n| n.authority)
        .map(|n| match &n.ty {
            Some(ty) => format!("`{}: {ty}`", n.name),
            None => format!("`{}`", n.name),
        })
        .collect();
    if held.is_empty() {
        text.push_str(" No capability is available here.");
    } else {
        text.push_str(&format!(
            " Capabilities available here: {}.",
            held.join(", ")
        ));
    }
    text
}
