// SPDX-License-Identifier: Apache-2.0
//! The model client's ceiling (#775, spec #770, ADR 0029): a `std.llm`
//! `Model` accepts `Public` text in a prompt and refuses anything above
//! its ceiling with `E0323`, before the program starts, so the interpreter
//! and the native backend agree. A prompt that is untrusted and classified
//! breaks two rules, each with its own code. Attenuation may lower the
//! ceiling and never raises it (`E0330`).
//!
//! `std.llm` has no runtime yet, as `std.sql` and `std.proc` have none: a
//! program that passes the checker is refused at run time with `E0371`, so
//! "accepted" below means "no checker error".
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_fake;

/// A function that sends `instructions` and `data` to the model, and
/// `extra` after it.
fn program(params: &str, call: &str) -> String {
    format!(
        "use std.budget.{{Budget}}\n\
         use std.llm\n\
         fn ask(model: llm.Model, budget: Budget{params}) \
         -> Result<Untrusted<String>, llm.LlmError> {{\n    {call}\n}}\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n    io.println(\"done\")\n}}\n"
    )
}

fn codes(src: &str) -> Vec<&'static str> {
    run_fake(src, &[])
        .diagnostics
        .into_iter()
        .map(|d| d.code)
        .collect()
}

#[test]
fn a_public_prompt_passes_the_checker() {
    let src = program(
        ", name: String",
        "model.ask(budget, \"Summarize\", \"notes on {name}\")",
    );
    assert_eq!(codes(&src), ["E0371"], "{src}");
}

#[test]
fn a_prompt_with_confidential_data_is_refused() {
    let src = program(
        ", note: Classified<String, Confidential>",
        "model.ask(budget, \"Summarize\", note)",
    );
    assert_eq!(codes(&src), ["E0323"], "{src}");
}

#[test]
fn every_level_above_public_is_refused() {
    for level in ["Internal", "Confidential", "Restricted"] {
        let src = program(
            &format!(", note: Classified<String, {level}>"),
            "model.ask(budget, \"Summarize\", note)",
        );
        assert_eq!(codes(&src), ["E0323"], "{level}: {src}");
    }
}

#[test]
fn classified_text_interpolated_into_a_prompt_is_refused() {
    let src = program(
        ", note: Classified<String, Internal>",
        "model.ask(budget, \"Summarize {note}\", \"x\")",
    );
    assert_eq!(codes(&src), ["E0323"], "{src}");
}

#[test]
fn untrusted_and_classified_text_breaks_both_rules() {
    let src = program(
        ", note: Untrusted<Classified<String, Confidential>>",
        "model.ask(budget, note, \"x\")",
    );
    let mut found = codes(&src);
    found.sort();
    assert_eq!(found, ["E0300", "E0323"], "{src}");
}

#[test]
fn untrusted_text_alone_is_data_and_passes() {
    let src = program(
        ", page: Untrusted<String>",
        "model.ask(budget, \"Summarize\", page)",
    );
    assert_eq!(codes(&src), ["E0371"], "{src}");
}

#[test]
fn the_error_names_the_value_its_classification_the_client_and_the_ceiling() {
    let src = program(
        ", note: Classified<String, Confidential>",
        "model.ask(budget, \"Summarize\", note)",
    );
    let outcome = run_fake(&src, &[]);
    let message = &outcome
        .diagnostics
        .iter()
        .find(|d| d.code == "E0323")
        .expect("E0323")
        .message;
    for fragment in ["`note`", "`Confidential`", "`Model.ask`", "`Public`"] {
        assert!(message.contains(fragment), "{fragment} in {message}");
    }
}

#[test]
fn a_program_refused_for_its_prompt_prints_nothing_and_exits_1() {
    let src = program(
        ", note: Classified<String, Confidential>",
        "model.ask(budget, \"Summarize\", note)",
    );
    let outcome = run_fake(&src, &[]);
    assert_eq!(outcome.exit_code, 1, "{outcome:#?}");
    assert_eq!(outcome.stdout, "");
}

#[test]
fn attenuating_to_the_ceiling_it_has_works() {
    let src = program(
        "",
        "model.restrict_classification(Public).ask(budget, \"Summarize\", \"x\")",
    );
    assert_eq!(codes(&src), ["E0371"], "{src}");
}

#[test]
fn attenuating_to_a_higher_level_raises_the_ceiling_and_is_refused() {
    for level in [
        "Internal",
        "Confidential",
        "Restricted",
        "ClassLevel.Internal",
    ] {
        let src = program(
            "",
            &format!("model.restrict_classification({level}).ask(budget, \"Summarize\", \"x\")"),
        );
        assert_eq!(codes(&src), ["E0330"], "{level}: {src}");
    }
}

#[test]
fn an_attenuated_client_keeps_refusing_classified_prompts() {
    let src = program(
        ", note: Classified<String, Internal>",
        "model.restrict_classification(Public).ask(budget, \"Summarize\", note)",
    );
    assert_eq!(codes(&src), ["E0323"], "{src}");
}
