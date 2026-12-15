// SPDX-License-Identifier: Apache-2.0
//! `std.store` end to end through `oskac run` (#848): a small program keeps
//! notes in a directory. It runs twice, so the second run shows that the
//! first run's records survived a restart, and it runs natively and with
//! `--interpret`, which must print the same. The output is the golden file
//! `tests/golden/store_notes.txt`.
//!
//! To regenerate it after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test store_golden` and review the
//! diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::path::Path;
use std::process::Command;

fn run(dir: &Path, interpret: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.arg("run");
    if interpret {
        command.arg("--interpret");
    }
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store_notes.osk");
    let output = command
        .arg(program)
        .current_dir(dir)
        .output()
        .expect("oskac should run");
    assert!(
        output.status.success(),
        "oskac run failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

fn two_runs(interpret: bool, name: &str) -> String {
    let scratch = Scratch::new("oska-store", name);
    std::fs::create_dir(scratch.join("notes")).expect("the notes directory");
    std::fs::create_dir(scratch.join("notes-checkpoint")).expect("the checkpoint directory");
    let first = run(&scratch, interpret);
    let second = run(&scratch, interpret);
    let log = std::fs::read_to_string(scratch.join("notes/log")).expect("the log");
    assert_eq!(log.lines().count(), 8, "four records a run: {log}");
    format!("first run\n{first}second run\n{second}")
}

#[test]
fn a_small_program_keeps_notes_across_runs_and_both_backends_agree() {
    let native = two_runs(false, "native");
    let interpreted = two_runs(true, "interpreted");
    assert_eq!(native, interpreted, "the backends print the same");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_notes.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &native).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        native == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{native}",
        golden.display()
    );
}

/// The authority report of a program that opens a new store lists the
/// checkpoint capability as its own line (ADR 0053, #1080), beside the
/// directories it was narrowed to.
#[test]
fn the_authority_report_lists_the_checkpoint_capability() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "crates/oskac/tests/fixtures/store_notes.osk"])
        .current_dir(&root)
        .output()
        .expect("oskac should run");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(
        text.contains("CheckpointCapability (cp)"),
        "the capability is a line of its own: {text}"
    );
    assert!(
        text.contains("restrict_to \"notes-checkpoint\""),
        "the directory it holds is narrowed in the open: {text}"
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/check_store_notes.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &text).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        text == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{text}",
        golden.display()
    );
}

/// `oskac check` on the agent fixture, in the human or the JSON report.
fn check_agent(format: Option<&str>) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(["check", "crates/oskac/tests/fixtures/store_agent.osk"])
        .current_dir(&root);
    if let Some(format) = format {
        command.arg(format);
    }
    let output = command.output().expect("oskac should run");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

fn assert_agent_golden(actual: &str, name: &str) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    common::golden::assert_golden_file(&golden, actual);
}

/// ADR 0081, #1138: each narrowed handle is an attenuation line of the
/// function that makes it, and a function that holds a handle or a toolset
/// over one shows what that reaches, which is less than the `Store`'s
/// `CheckpointCapability, DirRead, DirWrite`.
#[test]
fn the_authority_report_lists_each_narrowed_handle_and_toolset() {
    let text = check_agent(None);
    for line in [
        "Store -> Reader: read_only",
        "Store -> Scoped: within \"agent/\"",
        "Store -> Inbox: inbox",
        "fn agent_reads: DirRead (tools)",
        "fn agent_writes_under_a_prefix: Scoped (tools)",
        "fn agent_appends: Inbox (tools)",
    ] {
        assert!(text.contains(line), "missing `{line}`: {text}");
    }
    assert_agent_golden(&text, "check_store_agent.txt");
}

#[test]
fn the_json_report_lists_each_narrowed_handle() {
    let text = check_agent(Some("--format=json"));
    assert_agent_golden(&text, "check_store_agent.json");
}

/// A narrowed handle is less authority and never a widening: the diff takes
/// a `Store` to any of them as within, and takes none of them back to a
/// `Store`, or one to another it does not hold.
#[test]
fn a_narrowed_handle_is_never_a_widening() {
    use oska_check::authority_diff::covers;
    for narrowed in ["Scoped", "Inbox"] {
        assert!(covers("DirWrite", narrowed), "a Store covers {narrowed}");
        assert!(
            !covers(narrowed, "DirWrite"),
            "{narrowed} does not cover a Store"
        );
        assert!(!covers(narrowed, "CheckpointCapability"));
    }
    assert!(covers("DirRead", "Scoped"));
    assert!(
        !covers("Inbox", "Scoped"),
        "an inbox never becomes a scoped handle"
    );
    assert!(!covers("Scoped", "Inbox"));
    assert!(
        !covers("DirRead", "Inbox"),
        "a Reader does not cover an inbox"
    );
}
