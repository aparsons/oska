// SPDX-License-Identifier: Apache-2.0
//! `[crypto] tls_hybrid = false` (ADR 0061) turns the hybrid group off in
//! `TlsConfig.default()` of the checked program, and leaves it on otherwise.

use oska_check::program::{Expr, ExprKind};
use oska_check::{CheckOptions, CryptoSettings};

const PROGRAM: &str = r#"use std.tls

fn main(io: Stdout) -> Result<(), IoError> {
    let config = tls.TlsConfig.default()
    io.println("configured")
}
"#;

/// The `hybrid` field `TlsConfig.default()` builds, as the program has it.
fn default_hybrid(tls_hybrid: bool) -> Option<bool> {
    let report = oska_check::check_module_with(
        PROGRAM,
        CheckOptions {
            crypto: CryptoSettings {
                tls_hybrid,
                ..CryptoSettings::default()
            },
            ..CheckOptions::default()
        },
    );
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let program = report.program?;
    let (_, function) = program
        .functions
        .iter()
        .find(|(name, _)| name.ends_with("TlsConfig.default"))?;
    last_bool(&function.body)
}

fn last_bool(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::Construct { fields, .. } => match fields.last().map(|f| &f.kind) {
            Some(ExprKind::Bool(on)) => Some(*on),
            _ => None,
        },
        ExprKind::Block {
            value: Some(value), ..
        } => last_bool(value),
        _ => None,
    }
}

#[test]
fn the_hybrid_is_offered_unless_the_manifest_turns_it_off() {
    assert_eq!(default_hybrid(true), Some(true));
    assert_eq!(default_hybrid(false), Some(false));
}

/// `#[algorithm(..)]` is for the toolchain's own std modules: user code
/// that writes it to hide a call from the policy is refused (`E0132`).
#[test]
fn user_code_cannot_write_an_algorithm_tag() {
    let report = oska_check::check_module(
        "#[algorithm(\"ML-KEM\", \"768\")]\nfn hidden() -> Int {\n    1\n}\n",
    );
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0132"),
        "{:#?}",
        report.diagnostics
    );
}
