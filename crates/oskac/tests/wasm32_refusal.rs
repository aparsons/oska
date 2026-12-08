// SPDX-License-Identifier: Apache-2.0
//! The refused set of `oskac build --target wasm32` (ADR 0047, ticket
//! #981): a program whose `main` can reach a capability WASI 0.1 cannot
//! give is refused with `E0437`, under every flag, and writes no module.
//!
//! The cases compare the exit code, stdout, stderr and the files the
//! build left with `tests/golden/build_target/<case>.txt`; regenerate them
//! after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test wasm32_refusal` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output};

use common::golden::assert_golden_file;
use common::portable::Scratch;

/// A new, empty directory for `case`, holding `files`.
fn workspace(case: &str, files: &[(&str, &str)]) -> Scratch {
    let dir = Scratch::new("wasm32-refusal", case);
    for (path, text) in files {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
        std::fs::write(&file, text).expect("should write the file");
    }
    dir
}

/// Every file under `dir`, by relative path.
fn files_in(dir: &Path, prefix: &str, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("should list the directory") {
        let entry = entry.expect("a directory entry");
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            files_in(&entry.path(), &format!("{name}/"), out);
        } else {
            out.insert(name);
        }
    }
}

/// Run `oskac args` in `dir`.
fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

/// Run `oskac args` in a fresh directory holding `files`, and compare
/// with the golden file `case`. The directory, for a closer look.
fn assert_golden(case: &str, files: &[(&str, &str)], args: &[&str]) -> Scratch {
    let dir = workspace(case, files);
    let mut before = BTreeSet::new();
    files_in(&dir, "", &mut before);
    let output = oskac(&dir, args);
    let mut after = BTreeSet::new();
    files_in(&dir, "", &mut after);
    let written: Vec<&String> = after.difference(&before).collect();
    let actual = format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}--- written\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        written.iter().map(|w| format!("{w}\n")).collect::<String>(),
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/build_target")
        .join(format!("{case}.txt"));
    assert_golden_file(&golden, &actual);
    dir
}

/// A program whose `main` takes `capability` and writes one line.
fn needing(capability: &str) -> String {
    // `Spawn` and `Sched` are in `std` modules, which a program imports.
    let import = match capability {
        "Spawn" => "use std.proc.{Spawn}\n\n",
        "Sched" => "use std.sched.{Sched}\n\n",
        _ => "",
    };
    format!(
        "{import}fn main(held: {capability}, io: Stdout) -> Result<(), IoError> {{\n    io.println(\"hello\")\n}}\n"
    )
}

#[test]
fn each_refused_capability_is_refused_with_its_own_error() {
    for r in oska_check::wasm_refusal::REFUSED {
        let case = format!("refused_{}", r.capability.to_lowercase());
        let dir = assert_golden(
            &case,
            &[("app.osk", &needing(r.capability))],
            &["build", "app.osk", "--target", "wasm32"],
        );
        assert!(
            !dir.join("app.wasm").exists(),
            "{case}: a refused program writes no module"
        );
    }
}

#[test]
fn a_refused_capability_reached_through_calls_names_the_function_and_the_call() {
    let program = "fn dial(host: HostConnect) -> Result<(), IoError> {\n    let c = host.connect()?\n    c.close()\n    Ok(())\n}\n\n\
                   fn main(net: Net, io: Stdout) -> Result<(), IoError> {\n    dial(net.restrict_to(\"example.com\", 80))?\n    io.println(\"done\")\n}\n";
    assert_golden(
        "refused_reached",
        &[("app.osk", program)],
        &["build", "app.osk", "--target", "wasm32"],
    );
}

/// The refusal that comes from a call, not a parameter: `dial` takes only
/// `Net`, and gets `NetConnect` and `HostConnect` by calling `connect_only`
/// and `restrict_to`, so the checker names the intrinsic that needs each.
#[test]
fn a_refused_capability_needed_by_an_intrinsic_call_names_the_call() {
    let program = "fn dial(net: Net) -> Result<(), IoError> {\n    let narrow = net.connect_only()\n    let host = narrow.restrict_to(\"example.com\", 80)\n    let c = host.connect()?\n    c.close()\n    Ok(())\n}\n\n\
                   fn main(net: Net, io: Stdout) -> Result<(), IoError> {\n    dial(net)?\n    io.println(\"done\")\n}\n";
    assert_golden(
        "refused_intrinsic",
        &[("app.osk", program)],
        &["build", "app.osk", "--target", "wasm32"],
    );
}

#[test]
fn a_refused_program_is_refused_under_every_flag_and_in_json() {
    let program = needing("Spawn");
    assert_golden(
        "refused_json",
        &[("app.osk", &program)],
        &["build", "app.osk", "--target", "wasm32", "--format=json"],
    );
    let dir = workspace("refused_out", &[("app.osk", &program)]);
    let out = oskac(
        &dir,
        &["build", "app.osk", "--target", "wasm32", "-o", "x.wasm"],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("E0437"));
    assert!(!dir.join("x.wasm").exists());
}

/// Linked but never reached: `std.http` is imported and a function that
/// needs a refused capability is declared, and `main` calls neither.
#[test]
fn linked_code_that_main_never_reaches_does_not_block_the_build() {
    let program = "use std.http\n\nfn unused(host: HostConnect) -> Result<(), IoError> {\n    let c = host.connect()?\n    c.close()\n    Ok(())\n}\n\n\
                   fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";
    let dir = assert_golden(
        "refused_unused",
        &[("app.osk", program)],
        &["build", "app.osk", "--target", "wasm32"],
    );
    assert!(dir.join("app.wasm").exists());
}
