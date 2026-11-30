// SPDX-License-Identifier: Apache-2.0
//! `oskac profile` (spec #986): the steps each function takes, from the
//! package's tests, as JSON. The expected output is in
//! `tests/golden/profile/`. To regenerate it after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test profile` and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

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

/// `oskac profile` with `args`, as JSON.
fn profile(dir: &Path, args: &[&str]) -> Output {
    profile_as(dir, &["--format=json"], args)
}

fn profile_as(dir: &Path, format: &[&str], args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("profile")
        .args(format)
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
    let output = profile(&dir, &[]);
    assert_eq!(output.status.code(), Some(0));
    assert_golden_file(&golden("steps.json"), &stdout(&output));
}

#[test]
fn the_table_lists_the_functions_by_steps() {
    let dir = package("table", LIB);
    let output = profile_as(&dir, &[], &[]);
    assert_eq!(output.status.code(), Some(0));
    assert_golden_file(&golden("steps.txt"), &stdout(&output));
}

#[test]
fn format_json_is_the_json_report_whatever_else_is_given() {
    let dir = package("format", LIB);
    let json = stdout(&profile_as(&dir, &["--format=json"], &[]));
    assert!(json.starts_with("{\"version\":1,"));
    let text = stdout(&profile_as(&dir, &["--format=text"], &[]));
    assert!(text.starts_with("Profile of 3 tests"), "{text}");
}

#[test]
fn a_name_with_control_characters_is_escaped_in_the_table() {
    // A test's name may hold any character the source can write.
    let dir = package(
        "escape",
        "test \"a\u{1b}[31mred\" {\n    var i = 0\n    while i < 1 {\n        i = i + 1\n    }\n}\n",
    );
    let text = stdout(&profile_as(&dir, &[], &[]));
    assert!(!text.contains('\u{1b}'), "{text:?}");
    assert!(text.contains("red"), "{text:?}");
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

const MAIN_PACKAGE: &str = "fn greet(io: Stdout) -> Result<(), IoError> {\n    io.println(\"RAN-MAIN\")\n}\n\nfn main(io: Stdout) -> Result<(), IoError> {\n    greet(io)\n}\n";

fn main_package(name: &str) -> Scratch {
    let dir = Scratch::new("oskac-profile", name);
    std::fs::create_dir_all(dir.join("src")).expect("src");
    std::fs::write(dir.join("oska.toml"), MANIFEST).expect("manifest");
    std::fs::write(dir.join("src/main.osk"), MAIN_PACKAGE).expect("main");
    dir
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("UTF-8")
}

#[test]
fn a_package_with_no_tests_says_to_use_main() {
    let dir = main_package("notests");
    let output = profile_as(&dir, &[], &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("--main"), "{}", stderr(&output));
    assert!(output.stdout.is_empty());
}

#[test]
fn one_test_can_be_profiled_by_name() {
    let dir = package("one", LIB);
    let text = stdout(&profile(&dir, &["--filter", "recursion"]));
    assert!(text.contains("\"name\":\"recursion\""), "{text}");
    assert!(!text.contains("\"name\":\"loop\""), "{text}");
    assert!(!text.contains("pkg.lib.count"), "{text}");
    let missing = profile(&dir, &["--filter", "nope"]);
    assert_eq!(missing.status.code(), Some(1));
}

#[test]
fn main_is_profiled_with_its_real_capabilities() {
    let dir = main_package("main");
    let output = profile(&dir, &["--main"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    let (program, report) = text.split_once('\n').expect("program output first");
    assert_eq!(program, "RAN-MAIN");
    assert!(report.starts_with("{\"version\":1,"), "{report}");
    assert!(
        report.contains("\"target\":\"main\",\"exit_code\":0"),
        "{report}"
    );
    assert!(report.contains("pkg.main.greet"), "{report}");
}

#[test]
fn main_takes_the_run_limits() {
    let dir = package("mainlimit", "");
    std::fs::remove_file(dir.join("src/lib.osk")).expect("remove");
    std::fs::write(
        dir.join("src/main.osk"),
        "fn main() {\n    while true {}\n}\n",
    )
    .expect("main");
    let output = profile(&dir, &["--main", "--max-steps=100"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stderr(&output).contains("P0038"), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("\"steps\":100"),
        "{}",
        stdout(&output)
    );
}

fn grant(dir: &Path, authority: &str) -> std::path::PathBuf {
    let file = dir.join("grant.json");
    std::fs::write(
        &file,
        format!(
            "{{\n  \"format\": 1,\n  \"functions\": [\n    {{\"name\":\"main\",\"authority\":[{authority}],\"pure\":false}}\n  ],\n  \"audit\": [],\n  \"attenuations\": []\n}}\n"
        ),
    )
    .expect("grant");
    file
}

#[test]
fn main_is_refused_past_its_grant_as_run_refuses_it_and_never_runs() {
    let dir = main_package("attack");
    let file = grant(&dir, "");
    let flag = format!("--grant={}", file.display());
    let output = profile(&dir, &["--main", &flag]);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(!stdout(&output).contains("RAN-MAIN"), "{}", stdout(&output));
    // `oskac run` refuses the same program the same way.
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["run", &flag])
        .current_dir(&*dir)
        .output()
        .expect("oskac should run");
    assert_eq!(run.status.code(), Some(3));
    // Within the grant it runs.
    let file = grant(&dir, "\"Stdout\"");
    let flag = format!("--grant={}", file.display());
    let output = profile(&dir, &["--main", &flag]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).starts_with("RAN-MAIN\n"));
}

#[test]
fn a_grant_or_main_on_another_command_is_a_usage_error() {
    let dir = package("usage", LIB);
    let flag = "--grant=x.json";
    assert_eq!(profile(&dir, &[flag]).status.code(), Some(2));
    let check = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "--main"])
        .current_dir(&*dir)
        .output()
        .expect("oskac should run");
    assert_eq!(check.status.code(), Some(2));
}

/// Profile `lib` as JSON into `name.json` in `dir`.
fn save(dir: &Path, name: &str, lib: &str) -> std::path::PathBuf {
    let pkg = package(name, lib);
    let out = profile(&pkg, &[]);
    assert_eq!(out.status.code(), Some(0));
    let file = dir.join(format!("{name}.json"));
    std::fs::write(&file, &out.stdout).expect("saved profile");
    file
}

fn compare(dir: &Path, args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("profile")
        .arg("--compare")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

#[test]
fn compare_lists_the_biggest_changes_and_exits_zero() {
    let dir = Scratch::new("oskac-profile", "compare");
    let before = save(&dir, "before", LIB);
    // `count` loops 5 times in `before`, 50 in `after`; `top` calls `leaf` once.
    let changed = LIB
        .replace("count(5)", "count(50)")
        .replace("assert_eq(count(50), 5)", "assert_eq(count(50), 50)")
        .replace(
            "fn top() -> Int { leaf() + leaf() }",
            "fn top() -> Int { leaf() }",
        )
        .replace("assert_eq(top(), 2)", "assert_eq(top(), 1)");
    let after = save(&dir, "after", &changed);
    let output = compare(
        &dir,
        &[
            before.to_str().expect("a UTF-8 path"),
            after.to_str().expect("a UTF-8 path"),
        ],
    );
    assert_eq!(output.status.code(), Some(0), "never a gate");
    assert_golden_file(&golden("compare.txt"), &stdout(&output));
    let json = compare(
        &dir,
        &[
            before.to_str().expect("a UTF-8 path"),
            after.to_str().expect("a UTF-8 path"),
            "--format=json",
        ],
    );
    assert_golden_file(&golden("compare.json"), &stdout(&json));
    // The same profile twice: nothing changed, still 0.
    let same = compare(
        &dir,
        &[
            before.to_str().expect("a UTF-8 path"),
            before.to_str().expect("a UTF-8 path"),
        ],
    );
    assert_eq!(same.status.code(), Some(0));
    assert_eq!(stdout(&same), "No function changed.\n");
}

#[test]
fn compare_refuses_profiles_of_different_schema_versions() {
    let dir = Scratch::new("oskac-profile", "schema");
    let before = save(&dir, "v1", LIB);
    let other = dir.join("v2.json");
    let text = std::fs::read_to_string(&before).expect("read").replacen(
        "{\"version\":1,",
        "{\"version\":2,",
        1,
    );
    std::fs::write(&other, text).expect("write");
    let output = compare(&dir, &["v1.json", "v2.json"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_golden_file(&golden("compare_schema.txt"), &stderr(&output));
}

#[test]
fn compare_needs_two_files() {
    let dir = Scratch::new("oskac-profile", "two");
    assert_eq!(compare(&dir, &["one.json"]).status.code(), Some(2));
}
