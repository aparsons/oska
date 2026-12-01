// SPDX-License-Identifier: Apache-2.0
//! Ceilings and `Declassify` holders in the authority report and the
//! authority baseline (#776, spec #770, ADR 0029, ADR 0016): the report
//! names a `HostConnect` ceiling above `Public` in the capability's entry
//! (`HostConnect<Internal>`) and lists each function that holds
//! `Declassify`. A baseline written from a program records both, and a
//! later check against it exits with 3 when a ceiling goes up or a new
//! function holds `Declassify`, until a reviewer approves the widening
//! with `--update-baseline`. Lowering a ceiling is a narrowing and passes.
//!
//! The report is evidence for a self-assessment, not a certificate
//! (ADR 0017): no output here says a classification scheme was certified.
//!
//! To regenerate the golden files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test classification_authority`
//! and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::golden::assert_golden_file;
use common::portable::Scratch;
use std::path::Path;
use std::process::Output;

/// The sink's ceiling is `Public`, the default.
const PUBLIC: &str = "\
fn send(host: HostConnect) -> Int {
    1
}

fn main(out: Stdout) -> Result<(), IoError> {
    out.println(\"hi\")
}
";

/// The same program with the ceiling raised to `Internal`.
const INTERNAL: &str = "\
fn send(host: HostConnect<Internal>) -> Int {
    1
}

fn main(out: Stdout) -> Result<(), IoError> {
    out.println(\"hi\")
}
";

/// The ceiling raised further, to `Confidential`.
const CONFIDENTIAL: &str = "\
fn send(host: HostConnect<Confidential>) -> Int {
    1
}

fn main(out: Stdout) -> Result<(), IoError> {
    out.println(\"hi\")
}
";

/// No function holds `Declassify`.
const NO_HOLDER: &str = "\
fn release(email: String) -> String {
    email
}

fn main(out: Stdout) -> Result<(), IoError> {
    out.println(release(\"hi\"))
}
";

/// `release` and `main` hold `Declassify`.
const HOLDER: &str = "\
fn release(declass: Declassify, email: Classified<String, Confidential>) -> String {
    declass.lower(email, Public)
}

fn main(out: Stdout, declass: Declassify) -> Result<(), IoError> {
    let email: Classified<String, Confidential> = \"ada@example.com\"
    out.println(release(declass, email))
}
";

fn program(name: &str, text: &str) -> Scratch {
    let dir = Scratch::new("classification_authority", name);
    std::fs::write(dir.join("main.osk"), text).expect("program");
    dir
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

/// The golden form of one run: the command, exit code, stdout and stderr,
/// with `oskac`'s version written as a placeholder.
fn shown(args: &[&str], output: &Output) -> String {
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("output should be UTF-8");
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        text(&output.stdout),
        text(&output.stderr),
    )
    .replace(env!("CARGO_PKG_VERSION"), "<version>")
}

fn assert_golden(name: &str, actual: &str) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/classification_authority")
        .join(format!("{name}.txt"));
    assert_golden_file(&golden, actual);
}

/// Run `oskac args` in `dir` and compare with the golden file `name`.
fn run(name: &str, dir: &Path, args: &[&str]) -> Output {
    let output = oskac(dir, args);
    assert_golden(name, &shown(args, &output));
    output
}

/// Write the baseline of `text` as `baseline.json` in a fresh directory,
/// and return that directory.
fn approved(name: &str, text: &str) -> Scratch {
    let dir = program(name, text);
    let output = oskac(
        &dir,
        &["check", "main.osk", "--update-baseline=baseline.json"],
    );
    assert!(output.status.success(), "{}", shown(&[], &output));
    dir
}

/// Replace `main.osk` in `dir` with `text`.
fn edit(dir: &Path, text: &str) {
    std::fs::write(dir.join("main.osk"), text).expect("program");
}

#[test]
fn the_report_names_a_ceiling_above_public() {
    let dir = program("report", INTERNAL);
    let output = run("report", &dir, &["check", "main.osk"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("HostConnect<Internal> (host)"), "{stdout}");
}

#[test]
fn the_report_in_json_names_the_ceiling() {
    let dir = program("report_json", INTERNAL);
    let output = run("report_json", &dir, &["check", "main.osk", "--format=json"]);
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn a_public_ceiling_is_named_as_before() {
    let dir = program("public", PUBLIC);
    let output = run("public", &dir, &["check", "main.osk"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("HostConnect (host)"), "{stdout}");
    assert!(!stdout.contains('<'), "{stdout}");
}

#[test]
fn the_report_lists_each_declassify_holder() {
    let dir = program("holders", HOLDER);
    let output = run("holders", &dir, &["check", "main.osk"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Declassify (declass)"), "{stdout}");
}

#[test]
fn the_baseline_file_carries_the_ceiling_and_the_holders() {
    let dir = program("baseline_file", INTERNAL);
    let output = oskac(
        &dir,
        &["check", "main.osk", "--update-baseline=baseline.json"],
    );
    assert_eq!(output.status.code(), Some(0));
    let file = std::fs::read_to_string(dir.join("baseline.json")).expect("baseline");
    assert!(file.contains("\"HostConnect<Internal>\""), "{file}");
    assert_golden(
        "baseline_file",
        &file.replace(env!("CARGO_PKG_VERSION"), "<version>"),
    );
    let holders = approved("baseline_holders", HOLDER);
    let file = std::fs::read_to_string(holders.join("baseline.json")).expect("baseline");
    assert_eq!(file.matches("\"Declassify\"").count(), 2, "{file}");
}

#[test]
fn a_raised_ceiling_is_refused_until_a_reviewer_approves_it() {
    let dir = approved("raised", PUBLIC);
    edit(&dir, INTERNAL);
    let args = ["check", "main.osk", "--baseline=baseline.json"];
    let output = run("raised", &dir, &args);
    assert_eq!(output.status.code(), Some(3));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("HostConnect<Internal>"), "{stdout}");
    let json = run(
        "raised_json",
        &dir,
        &[
            "check",
            "main.osk",
            "--baseline=baseline.json",
            "--format=json",
        ],
    );
    assert_eq!(json.status.code(), Some(3));
    // The reviewer approves: the baseline is rewritten, and the check passes.
    let update = oskac(
        &dir,
        &["check", "main.osk", "--update-baseline=baseline.json"],
    );
    assert_eq!(update.status.code(), Some(0));
    assert_eq!(oskac(&dir, &args).status.code(), Some(0));
}

#[test]
fn a_higher_ceiling_is_a_widening_over_an_approved_lower_one() {
    let dir = approved("higher", INTERNAL);
    edit(&dir, CONFIDENTIAL);
    let output = oskac(&dir, &["check", "main.osk", "--baseline=baseline.json"]);
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn the_same_or_a_lower_ceiling_passes() {
    let dir = approved("same", INTERNAL);
    let args = ["check", "main.osk", "--baseline=baseline.json"];
    assert_eq!(oskac(&dir, &args).status.code(), Some(0));
    edit(&dir, PUBLIC);
    let lowered = run("lowered", &dir, &args);
    assert_eq!(lowered.status.code(), Some(0));
}

#[test]
fn a_new_declassify_holder_is_a_widening() {
    let dir = approved("new_holder", NO_HOLDER);
    edit(&dir, HOLDER);
    let output = run(
        "new_holder",
        &dir,
        &["check", "main.osk", "--baseline=baseline.json"],
    );
    assert_eq!(output.status.code(), Some(3));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Declassify"), "{stdout}");
}

#[test]
fn an_approved_holder_passes() {
    let dir = approved("approved_holder", HOLDER);
    let output = oskac(&dir, &["check", "main.osk", "--baseline=baseline.json"]);
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn nothing_claims_a_classification_scheme_was_certified() {
    for (name, text) in [("claim_internal", INTERNAL), ("claim_holder", HOLDER)] {
        let dir = approved(name, text);
        let mut seen = String::new();
        for args in [
            vec!["check", "main.osk"],
            vec!["check", "main.osk", "--format=json"],
            vec!["audit", "."],
        ] {
            seen.push_str(&String::from_utf8_lossy(&oskac(&dir, &args).stdout));
        }
        seen.push_str(&std::fs::read_to_string(dir.join("baseline.json")).expect("baseline"));
        let seen = seen.to_lowercase();
        for word in ["certif", "compliant", "compliance"] {
            assert!(!seen.contains(word), "`{word}` in\n{seen}");
        }
    }
}
