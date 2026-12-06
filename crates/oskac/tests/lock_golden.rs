// SPDX-License-Identifier: Apache-2.0
//! `oska.lock`, `--locked`, `--package-cache` and `oskac audit` (spec #926,
//! ticket #934), end to end with the real binary.
//!
//! Each case copies a fixture package into a scratch directory, runs
//! `oskac` there with the fixture package cache, and compares the exit
//! code, stdout, stderr and the lockfile left behind with
//! `tests/golden/lock/<case>.txt`. To regenerate the golden files after an
//! intended change, run `UPDATE_GOLDEN=1 cargo test -p oskac --test
//! lock_golden` and review the diff.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::portable::{literal_path, output_of, Scratch};

const FIXTURES: &str = "crates/oskac/tests/fixtures/dependencies";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

fn fixture_cache() -> PathBuf {
    repo_root().join(FIXTURES).join("cache")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

/// A scratch directory holding `app`, a copy of the fixture package
/// `fixture`, without the lockfile unless `keep_lock`.
fn workspace(name: &str, fixture: &str, keep_lock: bool) -> Scratch {
    let scratch = Scratch::new("oskac-lock", name);
    copy_dir(
        &repo_root().join(FIXTURES).join(fixture),
        &scratch.join("app"),
    );
    if !keep_lock {
        let _ = std::fs::remove_file(scratch.join("app/oska.lock"));
    }
    scratch
}

/// How a run sets `CI`.
#[derive(Clone, Copy)]
enum Ci {
    Unset,
    Set(&'static str),
}

fn run(work: &Path, args: &[&str], ci: Ci, cache: &Path) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(args)
        .env("OSKA_PACKAGE_CACHE", cache)
        .env_remove("CI")
        .current_dir(work);
    if let Ci::Set(value) = ci {
        command.env("CI", value);
    }
    output_of(&mut command)
}

fn transcript(work: &Path, args: &[&str], ci: Ci) -> String {
    transcript_with(work, args, ci, &fixture_cache())
}

fn transcript_with(work: &Path, args: &[&str], ci: Ci, cache: &Path) -> String {
    let output = run(work, args, ci, cache);
    let lock = std::fs::read_to_string(work.join("app/oska.lock"))
        .unwrap_or_else(|_| "(absent)\n".to_string());
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}--- oska.lock\n{lock}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        common::golden::mask_durations(&String::from_utf8_lossy(&output.stdout)),
        String::from_utf8_lossy(&output.stderr),
    )
}

fn assert_golden(name: &str, actual: &str) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/lock")
        .join(format!("{name}.txt"));
    common::golden::assert_golden_file(&golden, actual);
}

#[test]
fn a_command_that_finds_no_lockfile_writes_it() {
    for command in ["check", "run", "test", "build"] {
        let work = workspace(&format!("writes-{command}"), "app", false);
        let mut args = vec![command, "app"];
        let out;
        if command == "build" {
            out = work.join("app.out");
            args.extend(["-o", out.to_str().expect("utf-8")]);
        }
        let text = transcript(&work, &args, Ci::Unset);
        assert!(
            text.contains("exit: 0") || command == "test",
            "{command}: {text}"
        );
        let expected = std::fs::read_to_string(repo_root().join(FIXTURES).join("app/oska.lock"))
            .expect("fixture lock");
        let written = std::fs::read_to_string(work.join("app/oska.lock"))
            .unwrap_or_else(|_| panic!("{command} wrote no oska.lock: {text}"));
        assert_eq!(written, expected, "{command}");
    }
    let work = workspace("writes-golden", "app", false);
    assert_golden("written", &transcript(&work, &["check", "app"], Ci::Unset));
}

#[test]
fn a_current_lockfile_is_left_alone_under_locked() {
    let work = workspace("current", "app", true);
    let before = std::fs::read_to_string(work.join("app/oska.lock")).expect("lock");
    assert_golden(
        "locked_current",
        &transcript(&work, &["check", "app", "--locked"], Ci::Unset),
    );
    assert_eq!(
        std::fs::read_to_string(work.join("app/oska.lock")).expect("lock"),
        before
    );
}

#[test]
fn locked_refuses_a_missing_lockfile_with_a_fix_and_writes_nothing() {
    let work = workspace("locked-missing", "app", false);
    let text = transcript(&work, &["check", "app", "--locked"], Ci::Unset);
    assert_golden("locked_missing", &text);
    assert!(text.contains("E0435") && text.contains("--- oska.lock\n(absent)"));
    for command in ["run", "test", "build"] {
        let text = transcript(&work, &[command, "app", "--locked"], Ci::Unset);
        assert!(text.contains("E0435"), "{command}: {text}");
        assert!(text.ends_with("(absent)\n"), "{command}: {text}");
    }
}

#[test]
fn locked_refuses_a_stale_lockfile_and_says_what_changes() {
    let work = workspace("locked-stale", "app", true);
    let lock = work.join("app/oska.lock");
    let text = std::fs::read_to_string(&lock).expect("lock");
    std::fs::write(&lock, text.replace("\"1.2.0\"", "\"1.1.0\"")).expect("stale");
    let stale = std::fs::read_to_string(&lock).expect("lock");
    assert_golden(
        "locked_stale",
        &transcript(&work, &["check", "app", "--locked"], Ci::Unset),
    );
    assert_eq!(std::fs::read_to_string(&lock).expect("lock"), stale);
    // Without `--locked` the command rewrites it.
    let text = transcript(&work, &["check", "app"], Ci::Unset);
    assert_golden("stale_rewritten", &text);
}

#[test]
fn ci_makes_locked_the_default_and_an_empty_ci_does_not() {
    let work = workspace("ci", "app", false);
    let text = transcript(&work, &["check", "app"], Ci::Set("true"));
    assert_golden("ci_default", &text);
    assert!(text.contains("E0435") && text.ends_with("(absent)\n"));
    let empty = transcript(&work, &["check", "app"], Ci::Set(""));
    assert!(
        empty.contains("exit: 0") && !empty.ends_with("(absent)\n"),
        "{empty}"
    );
}

#[test]
fn a_format_1_lockfile_is_refused_with_e0427_and_left_alone() {
    let work = workspace("format-1", "app", true);
    let lock = work.join("app/oska.lock");
    let text = std::fs::read_to_string(&lock).expect("lock");
    let old = text.replace("\"format\": 2", "\"format\": 1");
    assert_ne!(old, text, "the fixture is format 2");
    std::fs::write(&lock, &old).expect("write a format 1 lock");
    let transcript = transcript(&work, &["check", "app"], Ci::Unset);
    assert_golden("format_1", &transcript);
    assert!(transcript.contains("E0427"), "{transcript}");
    assert_eq!(
        std::fs::read_to_string(&lock).expect("lock"),
        old,
        "a refused lock is not rewritten"
    );
}

#[test]
fn a_cached_package_that_is_not_the_locked_one_is_refused() {
    let work = workspace("tampered", "app", true);
    let lock = work.join("app/oska.lock");
    let text = std::fs::read_to_string(&lock).expect("lock");
    let hash = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("\"sha256\": \""))
        .and_then(|l| l.strip_suffix("\","))
        .expect("hash")
        .to_string();
    std::fs::write(&lock, text.replace(&hash, &"0".repeat(64))).expect("tamper");
    assert_golden(
        "tampered",
        &transcript(&work, &["check", "app"], Ci::Unset).replace(&hash, "<hash>"),
    );
}

#[test]
fn a_package_with_no_dependencies_gets_no_lockfile() {
    let work = Scratch::new("oskac-lock", "no-deps");
    std::fs::create_dir_all(work.join("app/src")).expect("dirs");
    std::fs::write(
        work.join("app/oska.toml"),
        "[package]\nname = \"plain\"\nversion = \"0.1.0\"\n",
    )
    .expect("manifest");
    std::fs::write(work.join("app/src/main.osk"), "fn main() {}\n").expect("main");
    let text = transcript(&work, &["check", "app", "--locked"], Ci::Unset);
    assert!(
        text.contains("exit: 0") && text.ends_with("(absent)\n"),
        "{text}"
    );
}

#[test]
fn the_package_cache_flag_beats_the_environment() {
    let work = workspace("flag", "app", true);
    let flag = format!("--package-cache={}", fixture_cache().display());
    let empty = Scratch::new("oskac-lock", "flag-empty");
    // The environment names an empty cache; the flag names the fixture's.
    let output = run(&work, &["check", "app", &flag], Ci::Unset, &empty);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    // Without the flag the empty cache is used, and the package is missing.
    let output = run(&work, &["check", "app"], Ci::Unset, &empty);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("E0420"));
}

#[cfg(unix)]
#[test]
fn a_read_only_cache_works() {
    use std::os::unix::fs::PermissionsExt;
    fn set_mode(dir: &Path, dir_mode: u32, file_mode: u32) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let entry = entry.expect("entry");
            if entry.file_type().expect("type").is_dir() {
                set_mode(&entry.path(), dir_mode, file_mode);
            } else {
                std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(file_mode))
                    .expect("chmod file");
            }
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(dir_mode)).expect("chmod");
    }
    let cache = Scratch::new("oskac-lock", "read-only-cache");
    copy_dir(&fixture_cache(), &cache.join("cache"));
    set_mode(&cache.join("cache"), 0o555, 0o444);
    let work = workspace("read-only", "app", false);
    let mut results = Vec::new();
    for args in [
        vec!["check", "app"],
        vec!["run", "app"],
        vec!["audit", "app"],
    ] {
        let output = run(&work, &args, Ci::Unset, &cache.join("cache"));
        results.push((args, output.status.code()));
    }
    // The cache must be writable again for the scratch to be removed.
    set_mode(&cache.join("cache"), 0o755, 0o644);
    for (args, code) in results {
        assert_eq!(code, Some(0), "{args:?}");
    }
}

#[test]
fn audit_lists_each_dependency_with_its_authority_and_covering_approval() {
    let work = workspace("audit", "app_approved", true);
    assert_golden("audit_text", &audit(&work, &["audit", "app"]));
    assert_golden(
        "audit_json",
        &audit(&work, &["audit", "app", "--format=json"]),
    );
    let pure = workspace("audit-pure", "app", true);
    assert_golden("audit_pure_text", &audit(&pure, &["audit", "app"]));
    assert_golden(
        "audit_pure_json",
        &audit(&pure, &["audit", "app", "--format=json"]),
    );
}

#[test]
fn audit_refuses_a_widening_below_an_approved_dependency() {
    let work = workspace("audit-widened", "app_widened", true);
    assert_golden("audit_widened", &audit(&work, &["audit", "app"]));
}

#[test]
fn audit_writes_nothing_and_takes_a_package_directory_only() {
    let work = workspace("audit-nowrite", "app", false);
    let text = audit(&work, &["audit", "app"]);
    assert!(text.contains("exit: 0"), "{text}");
    assert!(!work.join("app/oska.lock").exists());
    let output = run(
        &work,
        &["audit", "app/src/main.osk"],
        Ci::Unset,
        &fixture_cache(),
    );
    assert_eq!(output.status.code(), Some(2));
}

fn audit(work: &Path, args: &[&str]) -> String {
    let output = run(work, args, Ci::Unset, &fixture_cache());
    format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    )
}

#[test]
fn the_flags_belong_to_the_commands_that_read_dependencies() {
    let work = workspace("flags", "app", true);
    for args in [
        vec!["lex", "app/src/main.osk", "--locked"],
        vec!["doc", "--package-cache=x"],
        vec!["check", "app", "--package-cache="],
    ] {
        let output = run(&work, &args, Ci::Unset, &fixture_cache());
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

/// A package directory that cannot be written is `E0436`. A process that
/// ignores directory permissions (root) writes the file anyway, and then
/// there is nothing to refuse.
#[cfg(unix)]
#[test]
fn an_unwritable_package_directory_is_refused_with_e0436() {
    use std::os::unix::fs::PermissionsExt;
    let work = workspace("unwritable", "app", false);
    let app = work.join("app");
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let text = transcript(&work, &["check", "app"], Ci::Unset);
    let written = app.join("oska.lock").exists();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    if written {
        return;
    }
    assert!(text.contains("exit: 1") && text.contains("E0436"), "{text}");
}
