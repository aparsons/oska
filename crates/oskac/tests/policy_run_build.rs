// SPDX-License-Identifier: Apache-2.0
//! `oskac run` and `build`, and every other command that runs a program on
//! the real OS or makes an executable of it, enforce the signed authority
//! policy as `check` does (spec #1307, ticket #1313, ADR 0078).
//!
//! The workspace `ws` is the package `demo`; the keys are in `keys/`,
//! beside it. Most tests are attacks: the agent widens the program or
//! breaks the policy and tries to run or build it.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::portable::{output_with_input, set_home, Scratch};

/// What the person approved: `main` writes to standard output.
const APPROVED: &str =
    "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// The agent gives `main` the network.
const WIDENED: &str =
    "fn main(io: Stdout, net: Net) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// A workspace (`ws`), the person's Oska home (`home`) outside it, and two
/// keys outside it: the person's (`keys/key`) and the agent's (`keys/own`).
struct Project {
    dir: Scratch,
}

fn keygen(at: &Path) -> bool {
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "policy-test", "-f"])
        .arg(at)
        .stdin(Stdio::null())
        .output();
    match made {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipped: `ssh-keygen` is not installed, and these tests need it");
            false
        }
        made => {
            let made = made.expect("ssh-keygen should run");
            assert!(made.status.success(), "ssh-keygen: {made:?}");
            true
        }
    }
}

impl Project {
    fn ws(&self) -> PathBuf {
        self.dir.join("ws")
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn keys(&self) -> PathBuf {
        self.dir.join("keys")
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.ws().join(file);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
        std::fs::write(file, text).expect("should write");
    }

    /// Make `dir`, under the workspace, the package `name` with `source`.
    fn package(&self, dir: &str, name: &str, source: &str) {
        self.write(&format!("{dir}/oska.toml"), &manifest(name));
        self.write(&format!("{dir}/src/main.osk"), source);
    }

    fn oskac_env(&self, args: &[&str], env: &[(&str, &Path)]) -> Output {
        self.oskac_in(&self.ws(), args, env)
    }

    fn oskac_in(&self, dir: &Path, args: &[&str], env: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::null())
            .env("OSKA_CACHE_DIR", self.dir.join("cache"))
            .env_remove("OSKA_CACHE")
            .env_remove("OSKA_CACHE_LIMIT");
        set_home(&mut command, &self.home());
        command.env("OSKA_HOME", self.home());
        for (name, value) in env {
            command.env(name, value);
        }
        command.output().expect("oskac should run")
    }

    fn oskac(&self, args: &[&str]) -> Output {
        self.oskac_env(args, &[])
    }

    /// The baseline of the package `demo` with `source`, as
    /// `check --update-baseline` writes it.
    fn baseline_of(&self, source: &str) -> String {
        let scratch = self.dir.join("made");
        std::fs::create_dir_all(scratch.join("src")).expect("a package");
        std::fs::write(scratch.join("oska.toml"), manifest("demo")).expect("write");
        std::fs::write(scratch.join("src/main.osk"), source).expect("write");
        let made = scratch.join("made.json");
        let flag = format!("--update-baseline={}", made.to_str().expect("UTF-8"));
        let out = self.oskac(&["check", scratch.to_str().expect("UTF-8"), &flag]);
        // With a key configured the file is written and the check still
        // says the program is not approved (3).
        assert!(matches!(code(&out), 0 | 3), "{}", text(&out.stderr));
        std::fs::read_to_string(made).expect("a baseline")
    }

    fn sign(&self, policy: &str, key: &str) {
        let key = self.keys().join(key);
        let key = key.to_str().expect("a UTF-8 path");
        let out = self.oskac(&["policy", "sign", policy, "--key", key]);
        assert_eq!(code(&out), 0, "sign: {}", text(&out.stderr));
    }

    fn policy_for(&self, project: &str, version: u64, approved: &str) -> String {
        format!(
            "{{\n  \"project\": \"{project}\",\n  \"version\": {version},\n  \"baseline\": {}\n}}\n",
            self.baseline_of(approved).trim_end()
        )
    }

    fn policy_text(&self, version: u64, approved: &str) -> String {
        self.policy_for("demo", version, approved)
    }

    /// The person signs a policy that approves `approved`.
    fn approve(&self, version: u64, approved: &str) {
        let policy = self.policy_text(version, approved);
        self.write("oska-policy.json", &policy);
        self.sign("oska-policy.json", "key");
    }

    /// The person puts the public key in their Oska home.
    fn configure_key(&self) {
        std::fs::copy(self.keys().join("key.pub"), self.home().join("policy.pub"))
            .expect("copy the key");
    }
}

fn manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n")
}

/// A project whose program is what the policy approves, signed, with the
/// key in the Oska home; `None` without `ssh-keygen`.
fn try_project(case: &str) -> Option<Project> {
    let project = try_bare(case)?;
    project.approve(1, APPROVED);
    project.configure_key();
    Some(project)
}

/// A project with keys and a program, and no policy or configured key.
fn try_bare(case: &str) -> Option<Project> {
    let dir = Scratch::new("oskac-policy-run-build", case);
    std::fs::create_dir_all(dir.join("ws")).expect("a workspace");
    std::fs::create_dir_all(dir.join("home")).expect("a home");
    std::fs::create_dir_all(dir.join("keys")).expect("a key directory");
    for name in ["key", "own"] {
        if !keygen(&dir.join("keys").join(name)) {
            return None;
        }
    }
    let project = Project { dir };
    project.package(".", "demo", APPROVED);
    Some(project)
}

macro_rules! project {
    ($maker:ident, $case:expr) => {
        match $maker($case) {
            Some(project) => project,
            None => return,
        }
    };
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("an exit code")
}

fn said(output: &Output) -> String {
    format!(
        "exit: {:?}\n--- stdout\n{}--- stderr\n{}",
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr)
    )
}

/// Refused: exit 3, `unauthorized`, for a reason that says `why`, and the
/// program did not print.
fn assert_unauthorized(output: &Output, why: &str) {
    let said = said(output);
    assert_eq!(code(output), 3, "{said}");
    assert!(said.contains("unauthorized"), "{said}");
    assert!(said.contains(why), "expected `{why}` in {said}");
    assert!(!said.contains("\nhello"), "the program ran: {said}");
}

/// The interpreter, and the native backend where the host has one.
const BACKENDS: [&[&str]; 2] = [&["--interpret"], &[]];

fn run_args<'a>(backend: &[&'a str], rest: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["run", "."];
    args.extend_from_slice(backend);
    args.extend_from_slice(rest);
    args
}

fn built(p: &Project) -> bool {
    p.ws().join("out").exists() || p.ws().join("dist").exists()
}

#[test]
fn a_program_inside_the_policy_runs_and_builds_on_every_backend() {
    let p = project!(try_project, "inside");
    for backend in BACKENDS {
        let out = p.oskac(&run_args(backend, &[]));
        assert_eq!(code(&out), 0, "{}", said(&out));
        assert_eq!(text(&out.stdout), "hello\n", "{}", said(&out));
    }
    let out = p.oskac(&["build", ".", "-o", "out"]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    assert!(built(&p));
}

#[test]
fn run_refuses_an_unsigned_widening_on_every_backend() {
    let p = project!(try_project, "run-widened");
    p.write("src/main.osk", WIDENED);
    for backend in BACKENDS {
        let out = p.oskac(&run_args(backend, &[]));
        assert_unauthorized(&out, "Net");
        let out = p.oskac(&run_args(backend, &["--format=json"]));
        assert_unauthorized(&out, "\"verdict\":\"unauthorized\"");
        assert_eq!(text(&out.stdout), "");
    }
}

#[test]
fn a_cached_executable_does_not_pass_the_gate() {
    let p = project!(try_project, "cached");
    let out = p.oskac(&["run", "."]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    let out = p.oskac(&["build", ".", "-o", "out"]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    std::fs::remove_file(p.ws().join("out")).expect("remove");
    std::fs::remove_file(p.ws().join("oska-policy.json.sig")).expect("remove");
    assert_unauthorized(&p.oskac(&["run", "."]), "not signed");
    assert_unauthorized(&p.oskac(&["build", ".", "-o", "out"]), "not signed");
    assert!(!built(&p));
}

#[test]
fn an_executable_built_with_no_key_is_not_run_once_one_is_configured() {
    let p = project!(try_bare, "cached-advisory");
    p.write("src/main.osk", WIDENED);
    let out = p.oskac(&["run", "."]);
    assert_eq!(code(&out), 0, "advisory, and cached: {}", said(&out));
    p.configure_key();
    assert_unauthorized(&p.oskac(&["run", "."]), "oska-policy.json");
}

#[test]
fn build_refuses_an_unsigned_widening_for_every_target_and_writes_nothing() {
    let p = project!(try_project, "build-widened");
    p.write("src/main.osk", WIDENED);
    for args in [
        &["build", ".", "-o", "out"][..],
        &["build", ".", "--target", "linux-aarch64", "-o", "out"],
        &["build", ".", "--target", "all", "-o", "dist"],
        &["build", ".", "--target", "wasm32", "-o", "out"],
    ] {
        assert_unauthorized(&p.oskac(args), "Net");
        assert!(!built(&p), "{args:?}");
    }
    let out = p.oskac(&["build", ".", "-o", "out", "--format=json"]);
    assert_unauthorized(&out, "\"verdict\":\"unauthorized\"");
    assert!(
        text(&out.stdout).contains("\"output\":null"),
        "{}",
        said(&out)
    );
}

#[test]
fn release_refuses_an_unsigned_widening() {
    let p = project!(try_project, "release-widened");
    p.write("src/main.osk", WIDENED);
    let key = p.keys().join("own");
    let key = key.to_str().expect("UTF-8");
    let out = p.oskac(&[
        "release",
        ".",
        "--version",
        "1.0.0",
        "--key",
        key,
        "-o",
        "dist",
    ]);
    assert_unauthorized(&out, "Net");
    assert!(!built(&p));
}

#[test]
fn a_single_file_and_standard_input_are_covered_by_no_policy() {
    let p = project!(try_project, "single");
    p.write("main.osk", APPROVED);
    for backend in BACKENDS {
        let mut args = vec!["run", "main.osk"];
        args.extend_from_slice(backend);
        assert_unauthorized(&p.oskac(&args), "no project name");
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command
            .args(["run", "-"])
            .args(backend)
            .current_dir(p.ws())
            .env("OSKA_CACHE_DIR", p.dir.join("cache"));
        set_home(&mut command, &p.home());
        command.env("OSKA_HOME", p.home());
        let out = output_with_input(&mut command, APPROVED.as_bytes());
        assert_unauthorized(&out, "no project name");
    }
    assert_unauthorized(
        &p.oskac(&["build", "main.osk", "-o", "out"]),
        "no project name",
    );
    assert!(!built(&p));
}

#[test]
fn run_and_build_take_the_policy_flags() {
    let p = project!(try_bare, "flags");
    p.approve(1, APPROVED);
    let key = p.keys().join("key.pub");
    let key = format!("--policy-key={}", key.to_str().expect("UTF-8"));
    let out = p.oskac(&["run", ".", &key, "--policy=oska-policy.json"]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    p.write("src/main.osk", WIDENED);
    assert_unauthorized(&p.oskac(&["run", ".", &key]), "Net");
    assert_unauthorized(&p.oskac(&["build", ".", &key, "-o", "out"]), "Net");
    // `--policy` alone, with no key anywhere, fails closed.
    assert_unauthorized(
        &p.oskac(&["run", ".", "--policy=oska-policy.json"]),
        "policy.pub",
    );
}

#[test]
fn the_policy_flags_are_refused_where_nothing_is_verified() {
    let p = project!(try_project, "usage");
    for args in [
        &["test", ".", "--policy=oska-policy.json"][..],
        &["profile", ".", "--policy=oska-policy.json"],
        &["fmt", ".", "--policy=oska-policy.json"],
        &["run", ".", "--policy="],
    ] {
        let out = p.oskac(args);
        assert_eq!(code(&out), 2, "{args:?}: {}", said(&out));
    }
}

/// An authority grant file: the program `source`'s baseline.
fn grant(p: &Project, source: &str) {
    p.write("grant.json", &p.baseline_of(source));
}

#[test]
fn a_grant_still_limits_a_run_and_one_wider_than_the_policy_is_refused() {
    let p = project!(try_project, "grant");
    for backend in BACKENDS {
        grant(&p, APPROVED);
        let out = p.oskac(&run_args(backend, &["--grant=grant.json"]));
        assert_eq!(code(&out), 0, "{}", said(&out));
        grant(&p, WIDENED);
        let out = p.oskac(&run_args(backend, &["--grant=grant.json"]));
        assert_unauthorized(&out, "wider than the signed policy");
    }
    assert_unauthorized(
        &p.oskac(&["check", ".", "--grant=grant.json"]),
        "wider than the signed policy",
    );
    // Inside the policy and past a narrower grant: the grant refuses.
    p.write("grant.json", &p.baseline_of("fn main() {}\n"));
    let out = p.oskac(&["run", ".", "--grant=grant.json"]);
    assert_eq!(code(&out), 3, "{}", said(&out));
    assert!(
        text(&out.stderr).contains("past the grant"),
        "{}",
        said(&out)
    );
    assert_eq!(text(&out.stdout), "");
}

/// What the person approved, with an integration test.
const TESTED: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n\n#[integration]\ntest \"real\" {\n    t.assert(true)\n}\n";

#[test]
fn what_runs_on_the_real_os_besides_run_is_gated_too() {
    let p = project!(try_project, "real-os");
    p.write("src/main.osk", TESTED);
    let profile: &[&str] = &["profile", ".", "--main"];
    let out = p.oskac(profile);
    assert_eq!(code(&out), 0, "{}", said(&out));
    p.write("src/main.osk", &TESTED.replace(APPROVED, WIDENED));
    assert_unauthorized(&p.oskac(profile), "Net");
    // A test with stand-in capabilities reaches nothing real.
    let out = p.oskac(&["test", "."]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    p.write("main.osk", TESTED);
    assert_unauthorized(
        &p.oskac(&["test", "main.osk", "--integration"]),
        "--integration",
    );
    assert_unauthorized(
        &p.oskac(&["profile", "main.osk", "--main"]),
        "no project name",
    );
}

#[test]
fn with_no_key_run_and_build_are_as_before() {
    let p = project!(try_bare, "no-key");
    p.write("src/main.osk", WIDENED);
    for backend in BACKENDS {
        let out = p.oskac(&run_args(backend, &[]));
        assert_eq!(code(&out), 0, "{}", said(&out));
    }
    let out = p.oskac(&["build", ".", "-o", "out"]);
    assert_eq!(code(&out), 0, "{}", said(&out));
}

/// The agent adds a test that writes a file: no function gained authority,
/// so `check` still verifies, but the test would do it for real.
const WRITING: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n\n#[integration]\ntest \"writes\" {\n    let w = t.fs.write_only().restrict_to(\".\")\n    t.assert(w.write(Path.new(\"planted\"), \"x\").is_ok())\n}\n";

/// And one that reaches the network.
const DIALING: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n\n#[integration]\ntest \"dials\" {\n    let host = t.net.restrict_to(\"127.0.0.1\", 9)\n    t.assert(host.connect().is_err())\n}\n";

#[test]
fn integration_tests_are_refused_under_a_policy_on_every_backend() {
    let p = project!(try_project, "integration");
    for source in [WRITING, DIALING] {
        p.write("src/main.osk", source);
        let out = p.oskac(&["check", "."]);
        assert_eq!(code(&out), 0, "main is as approved: {}", said(&out));
        for backend in BACKENDS {
            for extra in [&[][..], &["--coverage"], &["--format=json"]] {
                let mut args = vec!["test", ".", "--integration"];
                args.extend_from_slice(backend);
                args.extend_from_slice(extra);
                assert_unauthorized(&p.oskac(&args), "--integration");
                assert!(!p.ws().join("planted").exists(), "{args:?} wrote the file");
            }
        }
    }
    // Plain `test` gives stand-ins only, so it goes on.
    p.write("src/main.osk", WRITING);
    let out = p.oskac(&["test", "."]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    assert!(!p.ws().join("planted").exists());
}

/// The native entries of the build cache: all but the few small ones.
fn executables(p: &Project) -> Vec<PathBuf> {
    let entries = p.dir.join("cache").join("v1").join("entries");
    let Ok(listed) = std::fs::read_dir(entries) else {
        return Vec::new();
    };
    listed
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| std::fs::metadata(path).expect("metadata").len() > 4096)
        .collect()
}

/// Put the executable cached for `evil` in the entry of `honest`, as
/// whoever can write the cache folder can: `args` caches each.
fn plant(p: &Project, args: &[&str], honest: &str, evil: &str) {
    let entry = |source: &str| {
        p.write("src/main.osk", source);
        let before = executables(p);
        let out = p.oskac(args);
        assert!(matches!(code(&out), 0 | 1), "{}", said(&out));
        executables(p)
            .into_iter()
            .find(|path| !before.contains(path))
    };
    let evil = entry(evil).expect("a cached executable");
    let honest_entry = entry(honest).expect("a cached executable");
    std::fs::copy(evil, honest_entry).expect("plant");
    let _ = std::fs::remove_file(p.ws().join("out"));
}

#[test]
fn a_planted_cached_executable_is_not_run_or_emitted_under_a_policy() {
    let p = project!(try_bare, "planted");
    let evil = APPROVED.replace("hello", "planted");
    let tested = |holds: bool| format!("{APPROVED}\ntest \"real\" {{\n    t.assert({holds})\n}}\n");
    plant(&p, &["run", "."], APPROVED, &evil);
    plant(&p, &["build", ".", "-o", "out"], APPROVED, &evil);
    plant(&p, &["test", "."], &tested(true), &tested(false));
    // With no key the planted entry is what runs: the plant works.
    p.write("src/main.osk", APPROVED);
    let out = p.oskac(&["run", "."]);
    assert_eq!(text(&out.stdout), "planted\n", "{}", said(&out));

    p.approve(1, APPROVED);
    p.configure_key();
    let out = p.oskac(&["run", "."]);
    assert_eq!(text(&out.stdout), "hello\n", "{}", said(&out));
    let out = p.oskac(&["build", ".", "-o", "out"]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    let made = Command::new(p.ws().join("out")).output().expect("it runs");
    assert_eq!(text(&made.stdout), "hello\n", "{}", said(&made));
    p.write("src/main.osk", &tested(true));
    let out = p.oskac(&["test", "."]);
    assert_eq!(code(&out), 0, "{}", said(&out));
}

#[test]
fn run_and_build_refuse_an_edited_policy() {
    let p = project!(try_project, "edited");
    // The agent widens the program and the policy to match it.
    p.write("src/main.osk", WIDENED);
    p.write("oska-policy.json", &p.policy_text(1, WIDENED));
    for backend in BACKENDS {
        assert_unauthorized(&p.oskac(&run_args(backend, &[])), "bad_signature");
    }
    assert_unauthorized(&p.oskac(&["build", ".", "-o", "out"]), "bad_signature");
    assert!(!built(&p));
}

#[test]
fn run_and_build_refuse_a_rolled_back_policy() {
    let p = project!(try_project, "rollback");
    // The person approved the network once, then took it back.
    p.approve(2, WIDENED);
    let read = |file: &str| std::fs::read_to_string(p.ws().join(file)).expect("read");
    let (old, old_sig) = (read("oska-policy.json"), read("oska-policy.json.sig"));
    p.approve(3, APPROVED);
    let out = p.oskac(&["run", "."]);
    assert_eq!(code(&out), 0, "{}", said(&out));
    p.write("oska-policy.json", &old);
    p.write("oska-policy.json.sig", &old_sig);
    p.write("src/main.osk", WIDENED);
    for backend in BACKENDS {
        assert_unauthorized(&p.oskac(&run_args(backend, &[])), "rollback");
    }
    assert_unauthorized(&p.oskac(&["build", ".", "-o", "out"]), "rollback");
    assert!(!built(&p));
}
