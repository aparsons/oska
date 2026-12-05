// SPDX-License-Identifier: Apache-2.0
//! The sink ceiling (#772, spec #770, ADR 0029): `Stdout.println`,
//! `Stderr.println` (the log path) and `dbg` accept `Public` text and
//! refuse anything above it with `E0323`, before the program starts, so
//! the interpreter and the native backend agree. Interpolating classified
//! text into a printed string is refused too.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_fake};

/// A `main` with the capabilities the sinks need, and `body`.
fn program(body: &str) -> String {
    format!(
        "fn main(io: Stdout, log: Stderr) -> Result<(), IoError> {{\n\
         \x20   let secret: Classified<String, Internal> = \"ada@example.com\"\n\
         \x20   let card: Classified<String, Restricted> = \"4111\"\n\
         {body}\n    io.println(\"done\")\n}}"
    )
}

#[test]
fn public_text_is_printed_logged_and_shown() {
    let outcome = run_fake(
        "fn main(io: Stdout, log: Stderr) -> Result<(), IoError> {\n    \
         let name = \"ada\"\n    let shown = dbg(name)\n    \
         log.println(shown)?\n    io.println(\"hello {name}\")\n}",
        &[],
    );
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "hello ada\n");
}

#[test]
fn stdout_println_refuses_text_above_public() {
    assert_refused(&program("    io.println(secret)?"), "E0323");
    assert_refused(&program("    io.println(card)?"), "E0323");
}

#[test]
fn the_log_path_refuses_text_above_public() {
    assert_refused(&program("    log.println(secret)?"), "E0323");
}

#[test]
fn dbg_refuses_text_above_public() {
    assert_refused(&program("    let shown = dbg(secret)"), "E0323");
    assert_refused(&program("    let shown = dbg(card)"), "E0323");
}

#[test]
fn interpolating_classified_text_into_a_printed_string_is_refused() {
    assert_refused(&program("    io.println(\"user {secret}\")?"), "E0323");
    assert_refused(&program("    log.println(\"card {card}\")?"), "E0323");
    assert_refused(&program("    let shown = dbg(\"card {card}\")"), "E0323");
}

#[test]
fn a_value_that_holds_classified_text_is_refused_by_dbg() {
    assert_refused(&program("    let shown = dbg([secret])"), "E0323");
}

#[test]
fn the_error_names_the_value_its_classification_the_sink_and_the_ceiling() {
    let outcome = run_fake(&program("    io.println(secret)?"), &[]);
    let message = &outcome
        .diagnostics
        .iter()
        .find(|d| d.code == "E0323")
        .expect("E0323")
        .message;
    for fragment in ["`secret`", "`Internal`", "`Stdout.println`", "`Public`"] {
        assert!(message.contains(fragment), "{fragment} in {message}");
    }
}

#[test]
fn a_length_made_from_classified_text_may_be_printed() {
    // An `Int` is unclassified (ADR 0029): implicit flows are out of scope.
    let outcome = run_fake(
        &program("    let n = secret.len()\n    io.println(\"{n}\")?"),
        &[],
    );
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
}
