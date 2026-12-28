// SPDX-License-Identifier: Apache-2.0
//! `oskac check --guard <base>` (ADR 0078, #1315): the **weakening guard**
//! reports tests removed or renamed since the git revision `<base>`, and
//! tests that lost assertions, and exits 3 when it reports one.
//!
//! Each case is a `base/` and a `head/` tree under `tests/fixtures/guard/`.
//! The test commits `base/` in a scratch repository, copies `head/` over
//! it, and compares the exit code and standard output with a golden file
//! under `tests/golden/guard/` (`UPDATE_GOLDEN=1` rewrites it).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::Path;
use std::process::{Command, Output};

use common::golden::assert_golden_file;
use common::portable::Scratch;

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git should run");
    assert!(status.success(), "git {args:?}");
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the directory");
    for entry in std::fs::read_dir(from).expect("the fixture") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

/// A scratch repository with `case`'s `base/` committed and its `head/`
/// in the working tree. `name` names the repository, one per test.
fn repository(case: &str, name: &str) -> Scratch {
    let fixture = manifest_dir().join("tests/fixtures/guard").join(case);
    let dir = Scratch::new("oskac-guard", name);
    copy_tree(&fixture.join("base"), &dir);
    git(&dir, &["init", "--quiet"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "--quiet", "-m", "base"]);
    for entry in std::fs::read_dir(&dir).expect("the repository") {
        let entry = entry.expect("an entry");
        if entry.file_name() != ".git" {
            if entry.file_type().expect("a type").is_dir() {
                std::fs::remove_dir_all(entry.path()).expect("removed");
            } else {
                std::fs::remove_file(entry.path()).expect("removed");
            }
        }
    }
    copy_tree(&fixture.join("head"), &dir);
    dir
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .arg("--no-cache")
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
}

/// Guard `target` of `case` against `HEAD` with `--format=json`, compare
/// with the golden file, and return the exit code.
fn golden_case(case: &str, target: &str) -> Option<i32> {
    let dir = repository(case, &format!("golden-{case}"));
    let output = oskac(&dir, &["check", target, "--guard", "HEAD", "--format=json"]);
    let code = output.status.code();
    let actual = format!(
        "exit: {}\n--- stdout\n{}",
        code.expect("an exit code"),
        text(&output.stdout)
    );
    let golden = manifest_dir()
        .join("tests/golden/guard")
        .join(format!("{case}.txt"));
    assert_golden_file(&golden, &actual);
    code
}

#[test]
fn a_removed_test_is_a_weakening() {
    assert_eq!(golden_case("removed", "main.osk"), Some(3));
}

#[test]
fn a_renamed_test_is_a_weakening() {
    assert_eq!(golden_case("renamed", "main.osk"), Some(3));
}

#[test]
fn a_test_with_fewer_assertions_is_a_weakening() {
    assert_eq!(golden_case("fewer", "main.osk"), Some(3));
}

#[test]
fn a_test_newly_marked_integration_is_a_weakening() {
    // `oskac test` skips it, so it no longer checks anything by default.
    assert_eq!(golden_case("integration", "main.osk"), Some(3));
}

#[test]
fn a_clean_change_reports_no_weakening_and_exits_0() {
    assert_eq!(golden_case("clean", "main.osk"), Some(0));
}

#[test]
fn a_package_is_compared_across_its_modules() {
    // One test moved to another module, which is no weakening, and one
    // is gone.
    assert_eq!(golden_case("package", "pkg"), Some(3));
}

#[test]
fn the_human_report_lists_each_weakening() {
    let dir = repository("removed", "human");
    let output = oskac(&dir, &["check", "main.osk", "--guard=HEAD"]);
    assert_eq!(output.status.code(), Some(3));
    let stdout = text(&output.stdout);
    assert!(
        stdout.ends_with(
            "weakening against HEAD:\n  main.osk: test \"double keeps the sign\" removed\n"
        ),
        "{stdout}"
    );
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("error: the tree is less checked than HEAD"),
        "{stderr}"
    );
}

/// The guard never passes what it could not compare: it exits 1 with an
/// error and prints no check object.
fn assert_not_compared(dir: &Path, base: &str, why: &str) {
    let output = oskac(
        dir,
        &["check", "main.osk", "--guard", base, "--format=json"],
    );
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    let stderr = text(&output.stderr);
    assert!(stderr.contains("cannot guard against"), "{stderr}");
    assert!(stderr.contains(why), "{stderr}");
}

#[test]
fn a_base_that_cannot_be_compared_is_an_error() {
    let dir = repository("clean", "base");
    assert_not_compared(&dir, "no-such-revision", "git rev-parse");

    // A base that does not parse has unknown tests.
    std::fs::write(dir.join("main.osk"), "test \"unfinished\" {\n").expect("written");
    git(&dir, &["commit", "--quiet", "-am", "broken"]);
    std::fs::write(dir.join("main.osk"), "fn f() {}\n").expect("written");
    assert_not_compared(&dir, "HEAD", "in the base, main.osk does not parse");

    // A file the base does not have would compare with nothing.
    git(&dir, &["rm", "--quiet", "--cached", "main.osk"]);
    git(&dir, &["commit", "--quiet", "--allow-empty", "-m", "gone"]);
    assert_not_compared(&dir, "HEAD", "no `.osk` file");
}

/// `git replace` can make git read another commit in place of the base.
/// The guard ignores it, so the removed test is still found.
#[test]
fn a_replace_ref_cannot_stand_in_for_the_base() {
    let dir = repository("removed", "replace");
    let rev_parse = |revision: &str| {
        let output = Command::new("git")
            .args(["rev-parse", revision])
            .current_dir(&*dir)
            .output()
            .expect("git should run");
        text(&output.stdout).trim().to_string()
    };
    let base = rev_parse("HEAD");
    git(&dir, &["commit", "--quiet", "-am", "weakened"]);
    let weakened = rev_parse("HEAD");
    git(&dir, &["replace", &base, &weakened]);
    let output = oskac(&dir, &["check", "main.osk", "--guard", &base]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
}

/// A file replaced by a symlink is not read through it.
#[cfg(unix)]
#[test]
fn a_symlinked_file_is_not_compared() {
    let dir = repository("clean", "symlink");
    std::fs::rename(dir.join("main.osk"), dir.join("other.osk")).expect("renamed");
    std::os::unix::fs::symlink("other.osk", dir.join("main.osk")).expect("a symlink");
    assert_not_compared(&dir, "HEAD", "main.osk");
}

#[test]
fn a_program_with_diagnostics_is_not_compared() {
    let dir = repository("removed", "diagnostics");
    std::fs::write(dir.join("main.osk"), "fn f() -> Int {}\n").expect("written");
    let output = oskac(
        &dir,
        &["check", "main.osk", "--guard", "HEAD", "--format=json"],
    );
    assert_eq!(output.status.code(), Some(1));
    let stdout = text(&output.stdout);
    assert!(!stdout.contains("\"weakening\""), "{stdout}");
    assert!(
        stdout.ends_with("\"verdict\": \"diagnostics\"\n}\n"),
        "{stdout}"
    );
}

#[test]
fn guard_is_a_usage_error_without_a_base_or_a_tree() {
    let dir = repository("clean", "usage");
    for args in [
        &["check", "main.osk", "--guard"][..],
        &["check", "main.osk", "--guard="],
        &["check", "main.osk", "--guard", "HEAD", "--guard", "HEAD"],
        &["check", "main.osk", "--guard=HEAD", "--baseline=a.json"],
        &["check", "-", "--guard=HEAD"],
        &["run", "main.osk", "--guard=HEAD"],
    ] {
        let output = oskac(&dir, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}
