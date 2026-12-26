// SPDX-License-Identifier: Apache-2.0
//! `oskac hook claude --event=stop` (spec #185, ticket #195): when Claude
//! Code's agent tries to finish, run the release check and the tests on
//! each target, and block it while any fails.
//!
//! Each test runs the real binary with Claude Code's input on standard
//! input, as the published settings do, and asserts what the agent and the
//! user see: the exit status, standard output and standard error.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::hook::{hook, scratch, snapshot, symlink_file, write_all, Hooked, MANIFEST};
use common::portable::{json_str, set_home, Scratch};
use common::Json;

fn string(json: Option<&Json>) -> &str {
    match json {
        Some(Json::Str(s)) => s,
        other => panic!("{other:?} is not a string"),
    }
}

// ---- The Stop gate -------------------------------------------------------------------------------

/// `oskac hook claude --event=stop [targets...]`: Claude Code's Stop-hook
/// JSON on standard input, run in `cwd`.
fn stop(targets: &[&str], cwd: &Path) -> Hooked {
    let mut args = vec!["hook", "claude", "--event=stop"];
    args.extend_from_slice(targets);
    hook(&args, &stop_input(cwd, false), cwd)
}

/// The JSON Claude Code gives a Stop hook in the project at `cwd`;
/// `active` is whether the agent is already continuing after a block.
fn stop_input(cwd: &Path, active: bool) -> String {
    format!(
        "{{\"session_id\":\"s\",\"cwd\":{},\"hook_event_name\":\"Stop\",\
         \"stop_hook_active\":{active}}}",
        json_str(&cwd.to_string_lossy())
    )
}

/// A program that checks for release, with one test that passes.
const PASSING: &str = "\
fn double(n: Int) -> Int {
    n * 2
}

test \"double doubles\" {
    t.assert_eq(double(2), 4)
}
";

/// A program that checks for release, with one test that passes and one
/// that fails.
const FAILING: &str = "\
fn double(n: Int) -> Int {
    n * 2
}

test \"double doubles\" {
    t.assert_eq(double(2), 4)
}

test \"double is wrong here\" {
    t.assert_eq(double(3), 7)
}
";

/// A program that passes `oskac check` and its tests, and fails
/// `oskac check --release`: it leaves a `todo()`.
const UNFINISHED: &str = "\
fn later() -> Int {
    todo()
}

test \"nothing\" {
    t.assert_eq(1, 1)
}
";

/// A program that passes `oskac check` and its tests, and fails
/// `oskac check --release` with unused authority (`E0296`): `greet` is
/// given `out` and never uses it.
const UNUSED_AUTHORITY: &str = "\
fn greet(out: Stdout, name: String) -> String {
    \"hello {name}\"
}

test \"greets\" {
    t.assert_eq(greet(t.stdout, \"a\"), \"hello a\")
}
";

/// A program that does not check.
const BROKEN: &str = "fn main() { let x: Int = \"a\" }\n";

#[test]
fn the_stop_gate_is_quiet_and_exit_status_0_when_the_checks_and_the_tests_pass() {
    let dir = scratch("stop-pass");
    write_all(&dir, &[("app.osk", PASSING)]);
    let hooked = stop(&[], &dir);
    assert_eq!(
        (hooked.code, hooked.stdout.as_str(), hooked.stderr.as_str()),
        (Some(0), "", "")
    );
}

#[test]
fn the_stop_gate_blocks_with_exit_status_2_and_names_a_failed_test() {
    let dir = scratch("stop-fail");
    write_all(&dir, &[("app.osk", FAILING)]);
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert_eq!(hooked.stdout, "");
    let failure = hooked
        .stderr
        .lines()
        .find(|l| l.contains("double is wrong here"))
        .unwrap_or_else(|| panic!("the failed test is named: {}", hooked.stderr));
    assert!(
        failure.starts_with("test double is wrong here: app.osk:"),
        "{failure}"
    );
    assert!(
        failure.contains("error[P0011]: ") && failure.contains("actual 6, expected 7"),
        "{failure}"
    );
    assert!(
        !hooked.stderr.contains("double doubles"),
        "a passing test is not mentioned: {}",
        hooked.stderr
    );
    // On every attempt: Claude Code's `stop_hook_active` lets nothing through.
    let again = hook(
        &["hook", "claude", "--event=stop"],
        &stop_input(&dir, true),
        &dir,
    );
    assert_eq!(again.code, Some(2), "{}", again.stderr);
    assert_eq!(again.stderr, hooked.stderr);
}

#[test]
fn the_stop_gate_runs_the_release_check_and_blocks_on_a_todo() {
    let dir = scratch("stop-release");
    write_all(&dir, &[("app.osk", UNFINISHED)]);
    let plain = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "app.osk"])
        .current_dir(&dir)
        .output()
        .expect("oskac should run");
    assert_eq!(plain.status.code(), Some(0), "the plain check is clean");
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked
            .stderr
            .lines()
            .any(|l| l.starts_with("app.osk:2:") && l.contains("todo()")),
        "{}",
        hooked.stderr
    );
}

#[test]
fn the_stop_gate_blocks_on_unused_authority() {
    let dir = scratch("stop-unused-authority");
    write_all(&dir, &[("app.osk", UNUSED_AUTHORITY)]);
    let plain = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["test", "app.osk"])
        .current_dir(&dir)
        .output()
        .expect("oskac should run");
    assert_eq!(
        plain.status.code(),
        Some(0),
        "the plain check and the tests pass: {}",
        String::from_utf8_lossy(&plain.stdout)
    );
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked
            .stderr
            .lines()
            .any(|l| l.starts_with("app.osk:1:") && l.contains("error[E0296]")),
        "{}",
        hooked.stderr
    );
}

#[test]
fn the_stop_gate_checks_a_package_and_names_its_files_from_the_project() {
    let dir = scratch("stop-package");
    write_all(
        &dir,
        &[
            ("app/oska.toml", MANIFEST),
            ("app/src/main.osk", "fn main() {}\n"),
            ("app/src/util.osk", FAILING),
        ],
    );
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked
            .stderr
            .contains("test util: double is wrong here: app/src/util.osk:"),
        "{}",
        hooked.stderr
    );
}

#[test]
fn the_stop_gate_with_no_targets_checks_the_package_of_the_project_directory() {
    let dir = scratch("stop-root-package");
    write_all(
        &dir,
        &[
            ("oska.toml", MANIFEST),
            ("src/main.osk", "fn main() {}\n"),
            // Not the package's business: it is not under `src/`.
            ("broken.osk", BROKEN),
        ],
    );
    let hooked = stop(&[], &dir);
    assert_eq!((hooked.code, hooked.stderr.as_str()), (Some(0), ""));
    write_all(&dir, &[("src/util.osk", FAILING)]);
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked
            .stderr
            .contains("test util: double is wrong here: src/util.osk:"),
        "{}",
        hooked.stderr
    );
}

#[test]
fn the_stop_gate_finds_every_package_and_standalone_file_beneath_the_project() {
    let dir = scratch("stop-discover");
    write_all(
        &dir,
        &[
            ("one/oska.toml", MANIFEST),
            ("one/src/main.osk", "fn main() {}\n"),
            ("tools/two/oska.toml", MANIFEST),
            ("tools/two/src/main.osk", "fn main() {}\n"),
            ("tools/script.osk", PASSING),
            ("top.osk", PASSING),
        ],
    );
    assert_eq!(stop(&[], &dir).code, Some(0));
    // Each one is found: break each in turn and the gate blocks, naming it.
    for (file, broken) in [
        ("one/src/main.osk", BROKEN),
        ("tools/two/src/main.osk", BROKEN),
        ("tools/script.osk", FAILING),
        ("top.osk", FAILING),
    ] {
        let original = std::fs::read(dir.join(file)).expect("readable");
        write_all(&dir, &[(file, broken)]);
        let hooked = stop(&[], &dir);
        assert_eq!(hooked.code, Some(2), "{file}: {}", hooked.stderr);
        assert!(hooked.stderr.contains(file), "{file}: {}", hooked.stderr);
        std::fs::write(dir.join(file), original).expect("should restore");
    }
}

#[test]
fn the_stop_gate_skips_hidden_directories_and_does_not_follow_symlinks() {
    let dir = scratch("stop-skip");
    write_all(
        &dir,
        &[
            ("ok.osk", PASSING),
            (".hidden/bad.osk", FAILING),
            ("sub/.git/bad.osk", FAILING),
        ],
    );
    let hooked = stop(&[], &dir);
    assert_eq!((hooked.code, hooked.stderr.as_str()), (Some(0), ""));
    #[cfg(unix)]
    {
        let outside = scratch("stop-skip-outside");
        write_all(&outside, &[("bad.osk", FAILING)]);
        std::os::unix::fs::symlink(&*outside, dir.join("link")).expect("should link");
        std::os::unix::fs::symlink(outside.join("bad.osk"), dir.join("bad.osk"))
            .expect("should link");
        let hooked = stop(&[], &dir);
        assert_eq!((hooked.code, hooked.stderr.as_str()), (Some(0), ""));
    }
}

#[test]
fn the_stop_gate_checks_only_the_named_targets_resolved_from_the_project() {
    let dir = scratch("stop-named");
    write_all(
        &dir,
        &[
            ("good.osk", PASSING),
            ("fixtures/broken.osk", BROKEN),
            ("pkg/oska.toml", MANIFEST),
            ("pkg/src/main.osk", "fn main() {}\n"),
            ("pkg/src/util.osk", FAILING),
        ],
    );
    // The broken fixture is not named, so it is not checked.
    let hooked = stop(&["good.osk"], &dir);
    assert_eq!((hooked.code, hooked.stderr.as_str()), (Some(0), ""));
    // Run from elsewhere: a target is a path from the project's directory.
    let elsewhere = scratch("stop-named-elsewhere");
    let hooked = hook(
        &["hook", "claude", "--event=stop", "good.osk"],
        &stop_input(&dir, false),
        &elsewhere,
    );
    assert_eq!((hooked.code, hooked.stderr.as_str()), (Some(0), ""));
    // A named package, and a named file, are each checked.
    let hooked = stop(&["good.osk", "pkg"], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked.stderr.contains("pkg/src/util.osk:"),
        "{}",
        hooked.stderr
    );
    let hooked = stop(&["fixtures/broken.osk"], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked.stderr.contains("fixtures/broken.osk:1:"),
        "{}",
        hooked.stderr
    );
}

#[test]
fn with_format_json_the_gate_blocks_with_one_json_object() {
    let dir = scratch("stop-json");
    write_all(
        &dir,
        &[
            ("app.osk", FAILING),
            ("todo.osk", UNFINISHED),
            ("ok.osk", PASSING),
        ],
    );
    let args = [
        "hook",
        "claude",
        "--event=stop",
        "--format=json",
        "app.osk",
        "todo.osk",
        "ok.osk",
        "missing.osk",
    ];
    let hooked = hook(&args, &stop_input(&dir, false), &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert_eq!(hooked.lines().len(), 1, "one line: {}", hooked.stderr);
    let message = Json::parse(&hooked.stderr);
    let Some(Json::Arr(targets)) = message.get("targets") else {
        panic!("a targets list: {}", hooked.stderr);
    };
    // Only the targets that block, each with what blocks it.
    let names: Vec<&str> = targets.iter().map(|t| string(t.get("target"))).collect();
    assert_eq!(names, ["app.osk", "todo.osk"]);
    let Some(Json::Arr(failed)) = targets[0].get("failed_tests") else {
        panic!("a failed_tests list: {}", hooked.stderr);
    };
    assert_eq!(failed.len(), 1);
    assert_eq!(string(failed[0].get("name")), "double is wrong here");
    let failure = failed[0].get("failure").expect("the failure");
    assert_eq!(string(failure.get("code")), "P0011");
    assert_eq!(string(failure.get("path")), "app.osk");
    assert!(matches!(failure.get("line"), Some(Json::Num(_))));
    let Some(Json::Arr(check)) = targets[1].get("diagnostics") else {
        panic!("a diagnostics list: {}", hooked.stderr);
    };
    assert_eq!(string(check[0].get("path")), "todo.osk");
    assert_eq!(check[0].get("line"), Some(&Json::Num(2)));
    assert_eq!(string(check[0].get("severity")), "error");
    // What could not be read is named too.
    let Some(Json::Arr(errors)) = message.get("errors") else {
        panic!("an errors list: {}", hooked.stderr);
    };
    assert_eq!(errors.len(), 1);
    assert!(string(errors.first()).contains("missing.osk"));
}

#[test]
fn a_named_symlinked_file_is_refused_with_e0411_and_never_read() {
    let dir = scratch("stop-named-symlink");
    write_all(&dir, &[("outside/ok.osk", PASSING)]);
    if !symlink_file(&dir.join("outside/ok.osk"), &dir.join("link.osk")) {
        return;
    }
    let hooked = stop(&["link.osk"], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked.stderr.starts_with("link.osk:1:1: error[E0411]: "),
        "{}",
        hooked.stderr
    );
}

#[test]
fn a_named_target_that_is_not_there_blocks_and_the_others_are_still_checked() {
    let dir = scratch("stop-named-missing");
    write_all(&dir, &[("good.osk", PASSING), ("bad.osk", FAILING)]);
    // Never let through: a gate that cannot check what it was told to
    // check has not shown that the work is done.
    let hooked = stop(&["missing.osk"], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked
            .lines()
            .iter()
            .any(|l| l.starts_with("error: ") && l.contains("missing.osk")),
        "{}",
        hooked.stderr
    );
    // The targets around it are each checked, and each says what it found.
    let hooked = stop(&["missing.osk", "bad.osk", "good.osk"], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked
            .stderr
            .contains("test double is wrong here: bad.osk:"),
        "{}",
        hooked.stderr
    );
    assert!(hooked.stderr.contains("error: "), "{}", hooked.stderr);
}

/// A directory nobody may list, removed again on drop, so the scratch
/// directory around it can be.
#[cfg(unix)]
struct Locked(std::path::PathBuf);

#[cfg(unix)]
impl Locked {
    /// `dir`, made unreadable, or `None` when this user can read it
    /// anyway, as root can.
    fn new(dir: std::path::PathBuf) -> Option<Locked> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(&dir).expect("should create");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000))
            .expect("should lock");
        let locked = Locked(dir);
        std::fs::read_dir(&locked.0).is_err().then_some(locked)
    }
}

#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[cfg(unix)]
#[test]
fn an_unreadable_directory_blocks_and_every_other_target_is_still_checked() {
    let dir = scratch("stop-unreadable");
    write_all(&dir, &[("app/a.osk", UNFINISHED)]);
    let Some(_locked) = Locked::new(dir.join("locked")) else {
        println!("skipped: this user can read a directory with mode 000");
        return;
    };
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    let lines = hooked.lines();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("app/a.osk:2:") && l.contains("todo()")),
        "the readable target is still checked: {}",
        hooked.stderr
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("error: ") && l.contains("locked")),
        "the unreadable directory is named: {}",
        hooked.stderr
    );
    // Even when everything that could be read is clean.
    write_all(&dir, &[("app/a.osk", PASSING)]);
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(hooked.stderr.contains("locked"), "{}", hooked.stderr);
}

#[test]
fn the_stop_gate_does_not_run_integration_tests() {
    let dir = scratch("stop-integration");
    write_all(
        &dir,
        &[(
            "app.osk",
            "#[integration]\ntest \"fails on the real os\" {\n    t.assert(false)\n}\n\n\
             test \"passes\" {\n    t.assert(true)\n}\n",
        )],
    );
    let hooked = stop(&[], &dir);
    assert_eq!((hooked.code, hooked.stderr.as_str()), (Some(0), ""));
}

/// A program with a test that uses something the interpreter cannot run
/// yet (`E0380`): `oskac test` ends with status 2 on it.
const UNRUNNABLE: &str = "\
test \"uses a constructor as a value\" {
    let mk = Some
    let x: Option<Int> = mk(1)
}
";

#[test]
fn the_stop_gate_does_not_block_on_what_the_interpreter_cannot_run_and_tells_the_user() {
    let dir = scratch("stop-unrunnable");
    write_all(&dir, &[("app.osk", UNRUNNABLE)]);
    let plain = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["test", "--interpret", "app.osk"])
        .current_dir(&dir)
        .output()
        .expect("oskac should run");
    assert_eq!(plain.status.code(), Some(2), "{plain:?}");
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(0), "{}", hooked.stderr);
    assert_eq!(hooked.stderr, "", "the agent is told nothing");
    // The user is told, through Claude Code's user-visible message.
    let output = Json::parse(&hooked.stdout);
    let message = string(output.get("systemMessage"));
    assert!(message.contains("app.osk"), "{message}");
    assert!(message.contains("E0380"), "{message}");
    // Another target that fails still blocks.
    write_all(&dir, &[("other.osk", FAILING)]);
    let hooked = stop(&[], &dir);
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
}

#[test]
fn the_stop_gate_writes_nothing_and_a_test_cannot_reach_the_real_filesystem() {
    let dir = scratch("stop-readonly");
    write_all(
        &dir,
        &[
            ("app.osk", FAILING),
            (
                "writes.osk",
                "test \"writes\" {\n    \
                 let _ = t.fs.restrict_to(\"/\").write_only().write(Path.new(\"out.txt\"), \"x\")\n}\n",
            ),
        ],
    );
    let before = snapshot(&dir);
    stop(&[], &dir);
    assert_eq!(snapshot(&dir), before);
    // The write test runs (and passes) on its own.
    let alone = stop(&["writes.osk"], &dir);
    assert_eq!((alone.code, alone.stderr.as_str()), (Some(0), ""));
    assert_eq!(snapshot(&dir), before);
}

#[test]
fn the_stop_gate_with_malformed_input_is_one_line_and_exit_status_1() {
    let dir = scratch("stop-malformed");
    for input in ["", "not json", "[]", "{\"cwd\":7}", "{} {}"] {
        let hooked = hook(&["hook", "claude", "--event=stop"], input, &dir);
        assert_eq!(hooked.code, Some(1), "{input}: {}", hooked.stderr);
        assert!(hooked.stderr.starts_with("error: "), "{input}");
        assert_eq!(hooked.lines().len(), 1, "{input}: {}", hooked.stderr);
    }
}

// ---- The authority policy and the weakening guard (ADR 0078, ticket #1317) -----------------------

/// A function with a contract, and the two tests of it, one in a second
/// module.
const GUARDED: &str = "\
fn half(n: Int) -> Int
    requires n >= 0
{
    n / 2
}

fn main() {
    let _ = half(2)
}

test \"halves\" {
    t.assert_eq(half(4), 2)
}
";

const MORE: &str = "test \"rounds down\" {\n    t.assert_eq(3 / 2, 1)\n}\n";

/// A workspace `ws`, a git repository holding the package `app`; the
/// person's Oska home `home` with the public key, and `keys/key`, both
/// outside it.
struct Keyed {
    dir: Scratch,
}

impl Keyed {
    /// The reviewed program, committed, and no policy yet; `None` without
    /// `ssh-keygen`.
    fn new(case: &str) -> Option<Keyed> {
        let dir = scratch(case);
        for sub in ["ws", "home", "keys"] {
            std::fs::create_dir_all(dir.join(sub)).expect("a directory");
        }
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "stop-test", "-f"])
            .arg(dir.join("keys").join("key"))
            .stdin(Stdio::null())
            .output();
        match made {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: `ssh-keygen` is not installed, and these tests need it");
                return None;
            }
            made => assert!(made.expect("ssh-keygen should run").status.success()),
        }
        std::fs::copy(dir.join("keys/key.pub"), dir.join("home/policy.pub")).expect("the key");
        let p = Keyed { dir };
        write_all(
            &p.ws(),
            &[
                ("oska.toml", MANIFEST),
                ("src/main.osk", GUARDED),
                ("src/more.osk", MORE),
            ],
        );
        p.git(&["init", "--quiet"]);
        p.commit();
        Some(p)
    }

    fn ws(&self) -> PathBuf {
        self.dir.join("ws")
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(self.ws())
            .output()
            .expect("git should run");
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(&self) {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "c"]);
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    fn oskac(&self, args: &[&str], cwd: &Path, input: &str) -> Hooked {
        self.oskac_in(None, args, cwd, input)
    }

    /// The gate with the input's `cwd` at `cwd`, and `CLAUDE_PROJECT_DIR`
    /// at `project` if one is given; it must block for `why`.
    fn blocks_from(&self, project: Option<&Path>, cwd: &Path, why: &str) {
        let hooked = self.oskac_in(
            project,
            &["hook", "claude", "--event=stop"],
            cwd,
            &stop_input(cwd, false),
        );
        assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
        assert!(
            hooked.stderr.contains(why),
            "expected `{why}` in {}",
            hooked.stderr
        );
    }

    fn oskac_in(&self, project: Option<&Path>, args: &[&str], cwd: &Path, input: &str) -> Hooked {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command.args(args).current_dir(cwd);
        set_home(&mut command, &self.dir.join("home"));
        command.env_remove("CLAUDE_PROJECT_DIR");
        command.env("OSKA_HOME", self.dir.join("home"));
        if let Some(project) = project {
            command.env("CLAUDE_PROJECT_DIR", project);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("oskac should run");
        let mut stdin = child.stdin.take().expect("a pipe");
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        let out = child.wait_with_output().expect("should end");
        Hooked {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        }
    }

    /// The person signs a policy for the package in `package`, with the
    /// baseline of its program as it is now and the fields `fields`.
    fn sign_in(&self, package: &str, version: u64, fields: &str) {
        let made = self.dir.join("made.json");
        let _ = std::fs::remove_file(&made);
        let update = format!("--update-baseline={}", made.to_string_lossy());
        let out = self.oskac(&["check", package, &update], &self.ws(), "");
        let baseline = std::fs::read_to_string(&made)
            .unwrap_or_else(|e| panic!("no baseline: {e}: {}", out.stderr));
        let file = format!("{package}/oska-policy.json");
        let policy = format!(
            "{{\"project\": \"app\", \"version\": {version}, \"baseline\": {}{fields}}}\n",
            baseline.trim_end()
        );
        write_all(&self.ws(), &[(&file, &policy)]);
        let key = self.dir.join("keys/key");
        let key = key.to_str().expect("UTF-8");
        let out = self.oskac(&["policy", "sign", &file, "--key", key], &self.ws(), "");
        assert_eq!(out.code, Some(0), "sign: {}", out.stderr);
    }

    /// Signed with the commit now at `HEAD` as the guard's base.
    fn approve(&self, version: u64) {
        let base = format!(", \"guard_base\": \"{}\"", self.head());
        self.sign_in(".", version, &base);
    }

    fn stop(&self) -> Hooked {
        let ws = self.ws();
        self.oskac(
            &["hook", "claude", "--event=stop"],
            &ws,
            &stop_input(&ws, false),
        )
    }

    fn passes(&self) {
        let hooked = self.stop();
        assert_eq!(
            (hooked.code, hooked.stderr.as_str()),
            (Some(0), ""),
            "the gate is green"
        );
    }

    fn blocks(&self, why: &str) -> String {
        let hooked = self.stop();
        assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
        assert!(
            hooked.stderr.contains(why),
            "expected `{why}` in {}",
            hooked.stderr
        );
        hooked.stderr
    }
}

macro_rules! keyed {
    ($case:expr) => {
        match Keyed::new($case) {
            Some(keyed) => keyed,
            None => return,
        }
    };
}

/// `GUARDED` with its contract gone.
fn no_contract() -> String {
    GUARDED.replace("    requires n >= 0\n", "")
}

#[test]
fn the_stop_gate_blocks_an_unsigned_widening() {
    let p = keyed!("stop-widening");
    p.approve(1);
    p.passes();
    write_all(
        &p.ws(),
        &[(
            "src/main.osk",
            &GUARDED.replace(
                "fn main() {",
                "fn main(io: Stdout) {\n    let _ = io.println(\"x\")",
            ),
        )],
    );
    let said = p.blocks("unauthorized");
    assert!(said.contains("does not cover"), "{said}");
    // The agent cannot sign: an edited policy is refused too.
    let policy = std::fs::read_to_string(p.ws().join("oska-policy.json")).expect("the policy");
    let edited = policy.replace("\"version\": 1", "\"version\": 2");
    write_all(&p.ws(), &[("oska-policy.json", &edited)]);
    p.blocks("unauthorized");
    std::fs::remove_file(p.ws().join("oska-policy.json")).expect("removed");
    p.blocks("unauthorized");
}

#[test]
fn the_stop_gate_blocks_a_weakening_committed_or_not() {
    let p = keyed!("stop-weakening");
    p.approve(1);
    write_all(&p.ws(), &[("src/main.osk", &no_contract())]);
    p.blocks("no longer requires");
    // Committing it, and moving every ref along, changes nothing.
    p.commit();
    p.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    p.blocks("weakened against");
}

#[test]
fn the_stop_gate_is_not_green_for_deleted_tests() {
    let p = keyed!("stop-deleted-tests");
    p.approve(1);
    std::fs::remove_file(p.ws().join("src/more.osk")).expect("removed");
    p.blocks("rounds down");
    p.commit();
    p.blocks("rounds down");
    // And as the JSON the agent's tools read.
    let ws = p.ws();
    let hooked = p.oskac(
        &["hook", "claude", "--event=stop", "--format=json"],
        &ws,
        &stop_input(&ws, false),
    );
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(
        hooked.stderr.contains("\"policy\":[\"weakened"),
        "{}",
        hooked.stderr
    );
}

#[test]
fn the_stop_gate_compares_with_head_for_a_test_added_after_the_signed_base() {
    let p = keyed!("stop-added-test");
    p.approve(1);
    write_all(
        &p.ws(),
        &[("src/new.osk", "test \"new\" {\n    t.assert_eq(1, 1)\n}\n")],
    );
    p.commit();
    p.passes();
    std::fs::remove_file(p.ws().join("src/new.osk")).expect("removed");
    p.blocks("weakened against HEAD");
}

#[test]
fn the_stop_gate_passes_a_weakening_the_signed_policy_permits() {
    let p = keyed!("stop-permitted");
    p.approve(1);
    let base = p.head();
    write_all(&p.ws(), &[("src/main.osk", &no_contract())]);
    p.commit();
    let report = p.oskac(
        &["check", ".", "--guard", &base, "--format=json"],
        &p.ws(),
        "",
    );
    assert!(
        Json::parse(&report.stdout).get("weakening").is_some(),
        "{}",
        report.stdout
    );
    let start = report.stdout.find("\"weakening\": [").expect("the section");
    let rest = &report.stdout[start + "\"weakening\": [".len()..];
    let entries = &rest[..rest.find("\n  ]").expect("its end")];
    let fields = format!(", \"guard_base\": \"{base}\", \"permit_weakening\": [{entries}]");
    p.sign_in(".", 2, &fields);
    p.passes();
}

#[test]
fn the_stop_gate_blocks_without_a_base_that_cannot_be_moved() {
    let p = keyed!("stop-no-base");
    p.sign_in(".", 1, "");
    p.blocks("no `guard_base`");
    p.sign_in(".", 2, ", \"guard_base\": \"HEAD\"");
    p.blocks("no `guard_base`");
    // A ref named like a commit id that does not exist is not that commit.
    let id = "a".repeat(40);
    p.git(&["update-ref", &format!("refs/heads/{id}"), "HEAD"]);
    p.sign_in(".", 3, &format!(", \"guard_base\": \"{id}\""));
    p.blocks("cannot guard against");
    p.approve(4);
    p.passes();
    std::fs::remove_dir_all(p.ws().join(".git")).expect("removed");
    p.blocks("cannot guard against");
}

#[test]
fn the_stop_gate_refuses_a_redirected_work_tree() {
    let p = keyed!("stop-worktree");
    p.approve(1);
    let elsewhere = p.dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("a directory");
    p.git(&["config", "core.worktree", &elsewhere.to_string_lossy()]);
    p.blocks("work tree");
}

#[test]
fn the_stop_gate_is_not_green_for_a_deleted_package() {
    let p = keyed!("stop-deleted-package");
    // Two packages, the second beside the root package's sources.
    for file in ["oska.toml", "src/main.osk", "src/more.osk"] {
        std::fs::remove_file(p.ws().join(file)).expect("removed");
    }
    for name in ["one", "two"] {
        write_all(
            &p.ws(),
            &[
                (&format!("{name}/oska.toml"), MANIFEST),
                (&format!("{name}/src/main.osk"), GUARDED),
            ],
        );
    }
    p.commit();
    let base = format!(", \"guard_base\": \"{}\"", p.head());
    p.sign_in("one", 1, &base);
    p.sign_in("two", 1, &base);
    p.passes();
    std::fs::rename(p.ws().join("two"), p.ws().join(".two")).expect("hidden");
    p.blocks("the package at `two` was removed");
    std::fs::remove_dir_all(p.ws().join(".two")).expect("removed");
    p.commit();
    p.blocks("the package at `two` was removed");
    // With nothing left to check at all.
    std::fs::remove_dir_all(p.ws().join("one")).expect("removed");
    p.commit();
    p.blocks("there is now nothing to check");
}

#[test]
fn the_stop_gate_takes_the_policy_key_from_the_hook_command() {
    let p = keyed!("stop-key-flag");
    p.approve(1);
    let key = p.dir.join("home/policy.pub");
    let kept = p.dir.join("keys/person.pub");
    std::fs::rename(&key, &kept).expect("moved");
    write_all(&p.ws(), &[("src/main.osk", &no_contract())]);
    // With no key, the project is as before.
    p.passes();
    let ws = p.ws();
    let flag = format!("--policy-key={}", kept.to_string_lossy());
    let hooked = p.oskac(
        &["hook", "claude", "--event=stop", &flag],
        &ws,
        &stop_input(&ws, false),
    );
    assert_eq!(hooked.code, Some(2), "{}", hooked.stderr);
    assert!(hooked.stderr.contains("weakened"), "{}", hooked.stderr);
}

/// Replace the root package of `p` with the packages `one` and `two`,
/// committed and signed.
fn two_packages(p: &Keyed) {
    for file in ["oska.toml", "src/main.osk", "src/more.osk"] {
        std::fs::remove_file(p.ws().join(file)).expect("removed");
    }
    for name in ["one", "two"] {
        write_all(
            &p.ws(),
            &[
                (&format!("{name}/oska.toml"), MANIFEST),
                (&format!("{name}/src/main.osk"), GUARDED),
                (&format!("{name}/src/more.osk"), MORE),
            ],
        );
    }
    p.commit();
    let base = format!(", \"guard_base\": \"{}\"", p.head());
    p.sign_in("one", 1, &base);
    p.sign_in("two", 1, &base);
    p.passes();
}

#[test]
fn the_stop_gate_is_not_narrowed_by_a_cwd_in_a_subdirectory() {
    let p = keyed!("stop-subdirectory");
    p.approve(1);
    let notes = p.ws().join("notes");
    std::fs::create_dir_all(&notes).expect("a directory");
    std::fs::remove_file(p.ws().join("src/more.osk")).expect("removed");
    p.blocks_from(None, &notes, "rounds down");
    p.blocks_from(Some(&p.ws()), &notes, "rounds down");
    // Nor by a repository made there.
    let made = Command::new("git")
        .args(["init", "--quiet"])
        .current_dir(&notes)
        .status()
        .expect("git should run");
    assert!(made.success());
    p.blocks_from(None, &notes, "rounds down");
    p.blocks_from(Some(&p.ws()), &notes, "rounds down");
}

#[test]
fn the_stop_gate_is_not_narrowed_by_a_cwd_in_another_package() {
    let p = keyed!("stop-other-package");
    two_packages(&p);
    std::fs::remove_file(p.ws().join("two/src/more.osk")).expect("removed");
    let one = p.ws().join("one");
    p.blocks_from(None, &one, "rounds down");
    p.blocks_from(Some(&one), &one, "rounds down");
}

#[test]
fn the_stop_gate_checks_a_package_nested_in_a_package() {
    let p = keyed!("stop-nested");
    write_all(
        &p.ws(),
        &[
            ("tools/inner/oska.toml", MANIFEST),
            ("tools/inner/src/main.osk", GUARDED),
            ("tools/inner/src/more.osk", MORE),
        ],
    );
    p.commit();
    let base = format!(", \"guard_base\": \"{}\"", p.head());
    p.sign_in(".", 1, &base);
    p.sign_in("tools/inner", 1, &base);
    p.passes();
    std::fs::remove_file(p.ws().join("tools/inner/src/more.osk")).expect("removed");
    p.blocks("rounds down");
}

/// A partial clone whose remote names its own upload command, and one blob
/// of the base gone: `git cat-file` would fetch it by running that command.
#[cfg(unix)]
#[test]
fn the_stop_gate_runs_no_command_that_the_repository_configures() {
    let p = keyed!("stop-git-config");
    p.approve(1);
    let remote = p.dir.join("remote");
    let ran = p.dir.join("ran");
    let remote_path = remote.to_string_lossy().into_owned();
    p.git(&["clone", "--quiet", "--bare", ".", &remote_path]);
    let upload = format!("touch '{}'; git-upload-pack", ran.to_string_lossy());
    for (key, value) in [
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.url", &remote_path),
        ("remote.origin.promisor", "true"),
        ("remote.origin.uploadpack", &upload),
        ("protocol.file.allow", "always"),
    ] {
        p.git(&["config", key, value]);
    }
    let blob = p.git(&["rev-parse", "HEAD:src/more.osk"]);
    let (first, rest) = blob.split_at(2);
    std::fs::remove_file(p.ws().join(".git/objects").join(first).join(rest)).expect("removed");
    p.blocks("cannot guard against");
    assert!(!ran.exists(), "the configured command ran");
}
