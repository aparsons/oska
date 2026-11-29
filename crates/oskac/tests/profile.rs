// SPDX-License-Identifier: Apache-2.0
//! `oskac profile` (spec #986): the steps each function takes, from the
//! package's tests, as JSON. The expected output is in
//! `tests/golden/profile/`. To regenerate it after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test profile` and review the diff.

mod common;

use std::path::Path;
use std::process::Output;

use common::golden::assert_golden_file;
use common::portable::Scratch;

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";

/// A package with a loop, a recursion and a call chain, tested.
const LIB: &str = r#"fn count(n: Int) -> Int {
    var i = 0
    while i < n {
        i = i + 1
    }
    i
}

fn down(n: Int) -> Int {
    if n == 0 { 0 } else { down(n - 1) }
}

fn leaf() -> Int { 1 }

fn top() -> Int { leaf() + leaf() }

test "loop" {
    t.assert_eq(count(5), 5)
}

test "recursion" {
    t.assert_eq(down(3), 0)
}

test "chain" {
    t.assert_eq(top(), 2)
}
"#;

fn package(name: &str, lib: &str) -> Scratch {
    let dir = Scratch::new("oskac-profile", name);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
    std::fs::write(dir.join("src/lib.osk"), lib).expect("lib");
    dir
}

fn profile(dir: &Path, args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("profile")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("UTF-8")
}

fn golden(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/profile")
        .join(name)
}

#[test]
fn the_json_report_has_the_steps_per_function() {
    let dir = package("golden", LIB);
    let output = profile(&dir, &["--format=json"]);
    assert_eq!(output.status.code(), Some(0));
    assert_golden_file(&golden("steps.json"), &stdout(&output));
}

#[test]
fn the_same_package_gives_the_same_bytes_in_any_test_order() {
    let dir = package("again", LIB);
    let first = stdout(&profile(&dir, &[]));
    assert_eq!(first, stdout(&profile(&dir, &[])), "run twice");
    // The same tests, written in the other order.
    let (head, tests) = LIB.split_once("test \"loop\"").expect("a test");
    let mut blocks: Vec<String> = format!("test \"loop\"{tests}")
        .split("\n\n")
        .map(str::to_string)
        .collect();
    blocks.reverse();
    let other = package("reordered", &format!("{head}{}", blocks.join("\n\n")));
    let second = stdout(&profile(&other, &[]));
    let strip = |text: &str| -> String {
        // The positions of the functions differ with the text; the names
        // and steps must not.
        text.split("\"functions\":")
            .next()
            .expect("tests")
            .to_string()
    };
    assert_eq!(strip(&first), strip(&second));
    assert!(second.contains("\"name\":\"pkg.lib.count\""), "{second}");
}

#[test]
fn a_secret_value_in_the_program_is_not_in_the_report() {
    let dir = package(
        "secret",
        "fn keep(x: String) -> Int { x.len() }\n\ntest \"leak\" {\n    t.assert_eq(keep(\"hunter2-SECRET-VALUE\"), 19)\n}\n",
    );
    let output = profile(&dir, &[]);
    assert_eq!(output.status.code(), Some(0));
    let text = stdout(&output);
    assert!(!text.contains("hunter2"), "{text}");
    assert!(!text.contains("SECRET"), "{text}");
    assert!(text.contains("keep"), "{text}");
    assert!(text.contains("\"call_sites\":[{"), "{text}");
}

#[test]
fn each_call_site_names_caller_callee_and_position() {
    let dir = package("sites", LIB);
    let text = stdout(&profile(&dir, &[]));
    assert!(
        text.contains(
            "{\"caller\":\"pkg.lib.top\",\"callee\":\"pkg.lib.leaf\",\"file\":\"src/lib.osk\",\"line\":15,"
        ),
        "{text}"
    );
}

#[test]
fn the_profile_honours_the_step_limit() {
    let dir = package("limit", "test \"endless\" {\n    while true {}\n}\n");
    let output = profile(&dir, &["--max-steps=50"]);
    assert_eq!(output.status.code(), Some(0), "a profile never fails");
    let text = stdout(&output);
    assert!(text.contains("\"passed\":false,\"steps\":50"), "{text}");
}

#[test]
fn a_limit_flag_that_is_malformed_is_a_usage_error() {
    let dir = package("badlimit", LIB);
    assert_eq!(profile(&dir, &["--max-steps=0"]).status.code(), Some(2));
}
