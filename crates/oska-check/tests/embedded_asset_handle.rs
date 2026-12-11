// SPDX-License-Identifier: Apache-2.0
//! `std.embedded.asset` (ADR 0060, spec #1162, ticket #1177): the checker
//! treats the call specially, accepting only a literal string argument,
//! validated against the build's embedded-asset names
//! (`CheckOptions::embedded_assets`, from `--embed`/`[[embed]]`, ticket
//! #1172). A name the build never embeds, or a non-literal argument, is
//! a check-time error, never a runtime fallback.
use oska_check::{check_module_with, CheckOptions, CheckReport};

/// `src`, checked with `assets` as the build's embedded-asset names.
fn check(src: &str, assets: &[&str]) -> CheckReport {
    check_module_with(
        src,
        CheckOptions {
            embedded_assets: assets.iter().map(|a| a.to_string()).collect(),
            ..CheckOptions::default()
        },
    )
}

/// A program naming one embedded asset at `use_site`, e.g.
/// `embedded.asset("greeting")`.
fn program(use_site: &str) -> String {
    format!(
        "use std.embedded\n\nfn main(stdout: Stdout) {{\n    let h = {use_site}\n    let _ = stdout.println(\"ok\")\n}}\n"
    )
}

#[test]
fn an_embedded_name_type_checks() {
    let report = check(&program("embedded.asset(\"greeting\")"), &["greeting"]);
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
}

#[test]
fn an_unknown_name_fails_to_check_naming_it() {
    let report = check(&program("embedded.asset(\"typo\")"), &["greeting"]);
    assert_eq!(report.diagnostics.len(), 1, "{:#?}", report.diagnostics);
    let d = &report.diagnostics[0];
    assert_eq!(d.code, "E0441");
    assert!(
        d.message.contains("typo"),
        "message should name the unknown asset: {}",
        d.message
    );
}

#[test]
fn a_name_that_is_not_embedded_fails_even_with_no_build_assets() {
    let report = check(&program("embedded.asset(\"greeting\")"), &[]);
    assert_eq!(report.diagnostics.len(), 1, "{:#?}", report.diagnostics);
    assert_eq!(report.diagnostics[0].code, "E0441");
}

#[test]
fn a_non_literal_argument_fails_to_check() {
    let src = "use std.embedded\n\nfn main(stdout: Stdout) {\n    \
               let name = \"greeting\"\n    let h = embedded.asset(name)\n    \
               let _ = stdout.println(\"ok\")\n}\n";
    let report = check(src, &["greeting"]);
    assert_eq!(report.diagnostics.len(), 1, "{:#?}", report.diagnostics);
    assert_eq!(report.diagnostics[0].code, "E0440");
}

#[test]
fn a_concatenated_literal_is_still_not_a_literal_string() {
    // A hole in the string, even one that could be folded at compile
    // time, is not a literal: the checker refuses it rather than
    // evaluating it (ADR 0060's "never a runtime fallback").
    let src = "use std.embedded\n\nfn main(stdout: Stdout) {\n    \
               let suffix = \"ing\"\n    let h = embedded.asset(\"greet{suffix}\")\n    \
               let _ = stdout.println(\"ok\")\n}\n";
    let report = check(src, &["greeting"]);
    assert_eq!(report.diagnostics.len(), 1, "{:#?}", report.diagnostics);
    assert_eq!(report.diagnostics[0].code, "E0440");
}

/// Security: a name built from untrusted text at runtime can never reach
/// `std.embedded.asset` as if it were a literal. The checker rejects the
/// call as not a literal (`E0440`), before any question of trust, so
/// there is no way to launder an untrusted name into one.
#[test]
fn untrusted_text_cannot_reach_asset_as_a_literal() {
    let src = "use std.embedded\n\nfn named(env: Env) -> Option<()> {\n    \
               let name = env.get(\"ASSET\")?\n    let h = embedded.asset(name)\n    \
               Some(())\n}\n";
    let report = check(src, &["greeting"]);
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0440"),
        "the non-literal argument should fail as E0440: {:#?}",
        report.diagnostics
    );
}

#[test]
fn the_handle_cannot_be_constructed_outside_the_prelude() {
    let src = "use std.embedded\n\nfn main(stdout: Stdout) {\n    \
               let h = embedded.EmbeddedAssetHandle(name: \"greeting\")\n    \
               let _ = stdout.println(\"ok\")\n}\n";
    let report = check(src, &["greeting"]);
    // `std.embedded` is a prelude-mode module (ticket #1178, so `read`
    // can be a backend intrinsic): a sealed struct of a prelude-mode
    // module is refused the same way any other one is, `E0271`
    // ("forged"), not the ordinary-module `E0360`.
    assert!(
        report.diagnostics.iter().any(|d| d.code == "E0271"),
        "{:#?}",
        report.diagnostics
    );
}
