// SPDX-License-Identifier: Apache-2.0
//! `oskac check` enforces the signed authority policy (spec #1307, ticket
//! #1311, ADR 0078). The policy's `baseline` says what is approved; a
//! program that goes past it exits 3 with the verdict `unauthorized`. The
//! public key comes from the Oska home or `--policy-key`, never from the
//! workspace. With no key, the check is as before, and a baseline result is
//! labelled advisory.
//!
//! Most tests are attacks: an agent that can write the workspace tries to
//! make the gate pass. Outputs are golden files under
//! `tests/golden/policy_check/`; `UPDATE_GOLDEN=1` rewrites them.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::golden::assert_golden_file;
use common::portable::{output_with_input, set_home, Scratch};

/// What the person approved: `main` writes to standard output.
const APPROVED: &str =
    "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// The agent gives `main` the network.
const WIDENED: &str =
    "fn main(io: Stdout, net: Net) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// A workspace (`ws`), the person's Oska home (`home`) outside it, and two
/// keys outside it: the person's (`key`) and the agent's (`own`).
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

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.ws().join(file), text).expect("should write");
    }

    fn oskac_env(&self, args: &[&str], env: &[(&str, &Path)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command
            .args(args)
            .current_dir(self.ws())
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

    /// The baseline of `source`, as `check --update-baseline` writes it.
    fn baseline_of(&self, source: &str) -> String {
        self.write("approved.osk", source);
        let out = self.oskac(&["check", "approved.osk", "--update-baseline=made.json"]);
        // With a key configured the file is written and the check still
        // says the program is not approved (3).
        assert!(matches!(code(&out), 0 | 3), "{}", text(&out.stderr));
        let made = std::fs::read_to_string(self.ws().join("made.json")).expect("a baseline");
        std::fs::remove_file(self.ws().join("made.json")).expect("remove");
        std::fs::remove_file(self.ws().join("approved.osk")).expect("remove");
        made
    }

    fn sign(&self, policy: &str, key: &str) {
        let key = self.dir.join(key);
        let key = key.to_str().expect("a UTF-8 path");
        let out = self.oskac(&["policy", "sign", policy, "--key", key]);
        assert_eq!(code(&out), 0, "sign: {}", text(&out.stderr));
    }

    fn policy_text(&self, version: u64, approved: &str) -> String {
        format!(
            "{{\n  \"version\": {version},\n  \"baseline\": {}\n}}\n",
            self.baseline_of(approved).trim_end()
        )
    }

    /// The person signs a policy that approves `approved`.
    fn approve(&self, version: u64, approved: &str) {
        let policy = self.policy_text(version, approved);
        self.write("oska-policy.json", &policy);
        self.sign("oska-policy.json", "key");
    }

    /// The person puts the public key in their Oska home.
    fn configure_key(&self) {
        std::fs::copy(self.dir.join("key.pub"), self.home().join("policy.pub"))
            .expect("copy the key");
    }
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
    let dir = Scratch::new("oskac-policy-check", case);
    std::fs::create_dir_all(dir.join("ws")).expect("a workspace");
    std::fs::create_dir_all(dir.join("home")).expect("a home");
    for name in ["key", "own"] {
        if !keygen(&dir.join(name)) {
            return None;
        }
    }
    let project = Project { dir };
    project.write("main.osk", APPROVED);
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

/// The run as golden text, with the version, key fingerprints and key path
/// masked.
fn shown(output: &Output) -> String {
    let all = format!(
        "exit: {}\n--- stdout\n{}--- stderr\n{}",
        code(output),
        text(&output.stdout),
        text(&output.stderr)
    )
    .replace(env!("CARGO_PKG_VERSION"), "<version>");
    let mut out = String::new();
    let mut rest = all.as_str();
    while let Some(at) = rest.find("SHA256:") {
        out.push_str(&rest[..at]);
        out.push_str("<fingerprint>");
        rest = rest[at + 7..]
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '+' || c == '/');
    }
    out.push_str(rest);
    // The key's path is a temporary directory of this run.
    const KEY_FILE: &str = "\"key_file\":\"";
    if let Some(at) = out.find(KEY_FILE) {
        let start = at + KEY_FILE.len();
        if let Some(end) = out[start..].find('"') {
            out.replace_range(start..start + end, "<key_file>");
        }
    }
    out
}

fn assert_golden(output: &Output, name: &str) {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/policy_check")
        .join(name);
    assert_golden_file(&golden, &shown(output));
}

/// The gate refused: exit 3, `unauthorized`, for a reason that says `why`.
fn assert_unauthorized(output: &Output, why: &str) {
    let said = shown(output);
    assert_eq!(code(output), 3, "{said}");
    assert!(said.contains("unauthorized"), "{said}");
    assert!(said.contains(why), "expected `{why}` in {said}");
}

const CHECK: &[&str] = &["check", "main.osk", "--format=json"];

#[test]
fn work_inside_the_signed_policy_is_not_blocked() {
    let p = project!(try_project, "inside");
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    assert_golden(&out, "inside.json.txt");
}

#[test]
fn an_unsigned_widening_is_unauthorized_and_names_the_diff_to_sign() {
    let p = project!(try_project, "widened");
    p.write("main.osk", WIDENED);
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 3, "{}", shown(&out));
    assert_golden(&out, "widened.json.txt");
    let out = p.oskac(&["check", "main.osk"]);
    assert_eq!(code(&out), 3, "{}", shown(&out));
    assert_golden(&out, "widened.txt");
}

#[test]
fn a_new_signed_version_approves_the_widening() {
    let p = project!(try_project, "approved");
    p.write("main.osk", WIDENED);
    p.approve(2, WIDENED);
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 0, "{}", shown(&out));
}

#[test]
fn editing_the_baseline_file_in_the_workspace_does_not_pass_the_gate() {
    let p = project!(try_project, "edited-baseline");
    p.write("main.osk", WIDENED);
    // The agent approves itself.
    let out = p.oskac(&["check", "main.osk", "--update-baseline=authority.json"]);
    assert_eq!(code(&out), 3, "writing a baseline approves nothing");
    let out = p.oskac(&[
        "check",
        "main.osk",
        "--baseline=authority.json",
        "--format=json",
    ]);
    assert_unauthorized(&out, "Net");
}

#[test]
fn a_policy_the_agent_edits_is_refused() {
    let p = project!(try_project, "edited-policy");
    p.write("main.osk", WIDENED);
    let widened = p.policy_text(1, WIDENED);
    p.write("oska-policy.json", &widened);
    assert_unauthorized(&p.oskac(CHECK), "does not verify");
}

#[test]
fn a_policy_signed_with_the_agents_key_is_refused() {
    let p = project!(try_project, "own-key");
    p.write("main.osk", WIDENED);
    let widened = p.policy_text(9, WIDENED);
    p.write("oska-policy.json", &widened);
    p.sign("oska-policy.json", "own");
    assert_unauthorized(&p.oskac(CHECK), "different key");
}

#[test]
fn deleting_the_policy_or_its_signature_does_not_turn_the_gate_off() {
    let p = project!(try_project, "deleted");
    p.write("main.osk", WIDENED);
    std::fs::remove_file(p.ws().join("oska-policy.json.sig")).expect("remove");
    assert_unauthorized(&p.oskac(CHECK), "not signed");
    std::fs::remove_file(p.ws().join("oska-policy.json")).expect("remove");
    assert_unauthorized(&p.oskac(CHECK), "oska-policy.json");
}

#[test]
fn a_policy_that_is_not_verified_blocks_even_work_that_widens_nothing() {
    let p = project!(try_project, "unverified-inside");
    std::fs::remove_file(p.ws().join("oska-policy.json.sig")).expect("remove");
    assert_unauthorized(&p.oskac(CHECK), "not signed");
}

#[test]
fn an_older_signed_policy_is_refused() {
    let p = project!(try_project, "rollback");
    p.approve(1, WIDENED);
    std::fs::copy(p.ws().join("oska-policy.json"), p.ws().join("old.json")).expect("copy");
    std::fs::copy(
        p.ws().join("oska-policy.json.sig"),
        p.ws().join("old.json.sig"),
    )
    .expect("copy");
    p.approve(2, APPROVED);
    assert_eq!(code(&p.oskac(CHECK)), 0);
    p.write("main.osk", WIDENED);
    let out = p.oskac(&["check", "main.osk", "--policy=old.json", "--format=json"]);
    assert_unauthorized(&out, "lower than the last accepted version 2");
}

#[test]
fn a_public_key_in_the_workspace_is_never_used() {
    let p = project!(try_project, "key-in-workspace");
    p.write("main.osk", WIDENED);
    let widened = p.policy_text(9, WIDENED);
    p.write("oska-policy.json", &widened);
    p.sign("oska-policy.json", "own");
    std::fs::copy(p.dir.join("own.pub"), p.ws().join("own.pub")).expect("copy");
    let out = p.oskac(&["check", "main.osk", "--policy-key=own.pub", "--format=json"]);
    assert_unauthorized(&out, "inside the workspace");
    // The same, by moving the Oska home into the workspace.
    let home = p.ws().join(".agent-home");
    std::fs::create_dir_all(&home).expect("a home");
    std::fs::copy(p.dir.join("own.pub"), home.join("policy.pub")).expect("copy");
    let out = p.oskac_env(CHECK, &[("OSKA_HOME", &home)]);
    assert_unauthorized(&out, "inside the workspace");
}

#[cfg(unix)]
#[test]
fn a_key_that_is_a_link_into_the_workspace_is_never_used() {
    let p = project!(try_project, "key-link");
    std::fs::copy(p.dir.join("key.pub"), p.ws().join("key.pub")).expect("copy");
    let link = p.home().join("policy.pub");
    std::fs::remove_file(&link).expect("remove");
    std::os::unix::fs::symlink(p.ws().join("key.pub"), &link).expect("a link");
    assert_unauthorized(&p.oskac(CHECK), "inside the workspace");
}

#[test]
fn a_cached_advisory_result_is_not_reused_once_a_key_is_configured() {
    let p = project!(try_bare, "cache");
    p.write("main.osk", WIDENED);
    assert_eq!(code(&p.oskac(CHECK)), 0, "advisory, and cached");
    p.configure_key();
    assert_unauthorized(&p.oskac(CHECK), "oska-policy.json");
}

#[test]
fn a_policy_flag_with_no_key_fails_closed() {
    let p = project!(try_bare, "flag-no-key");
    p.approve(1, APPROVED);
    let out = p.oskac(&[
        "check",
        "main.osk",
        "--policy=oska-policy.json",
        "--format=json",
    ]);
    assert_unauthorized(&out, "policy.pub");
}

#[test]
fn a_key_given_by_flag_from_outside_the_workspace_is_enforced() {
    let p = project!(try_bare, "flag-key");
    p.approve(1, APPROVED);
    let key = p.dir.join("key.pub");
    let flag = format!("--policy-key={}", key.to_str().expect("UTF-8"));
    let out = p.oskac(&["check", "main.osk", &flag, "--format=json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    p.write("main.osk", WIDENED);
    let out = p.oskac(&["check", "main.osk", &flag, "--format=json"]);
    assert_unauthorized(&out, "Net");
}

#[test]
fn a_package_is_checked_against_the_policy_in_its_directory() {
    let p = project!(try_bare, "package");
    let pkg = p.ws().join("pkg");
    std::fs::create_dir_all(pkg.join("src")).expect("a package");
    p.write(
        "pkg/oska.toml",
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\n",
    );
    p.write("pkg/src/main.osk", APPROVED);
    let out = p.oskac(&["check", "pkg", "--update-baseline=made.json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    let made = std::fs::read_to_string(p.ws().join("made.json")).expect("a baseline");
    p.write(
        "pkg/oska-policy.json",
        &format!("{{\"version\": 1, \"baseline\": {made}}}"),
    );
    p.sign("pkg/oska-policy.json", "key");
    p.configure_key();
    let out = p.oskac(&["check", "pkg", "--format=json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    p.write("pkg/src/main.osk", WIDENED);
    assert_unauthorized(&p.oskac(&["check", "pkg", "--format=json"]), "Net");
}

#[test]
fn a_module_on_standard_input_is_enforced_too() {
    let p = project!(try_project, "stdin");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(["check", "-", "--format=json"])
        .current_dir(p.ws())
        .env("OSKA_CACHE_DIR", p.dir.join("cache"));
    set_home(&mut command, &p.home());
    command.env("OSKA_HOME", p.home());
    let out = output_with_input(&mut command, WIDENED.as_bytes());
    assert_unauthorized(&out, "Net");
}

#[test]
fn a_baseline_without_a_policy_warns_and_is_labelled_advisory() {
    let p = project!(try_bare, "advisory");
    let out = p.oskac(&["check", "main.osk", "--update-baseline=authority.json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    let out = p.oskac(&[
        "check",
        "main.osk",
        "--baseline=authority.json",
        "--format=json",
    ]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    assert_golden(&out, "advisory.json.txt");
}

#[test]
fn the_policy_flags_belong_to_check() {
    let p = project!(try_bare, "usage");
    let out = p.oskac(&["run", "main.osk", "--policy=oska-policy.json"]);
    assert_eq!(code(&out), 2, "{}", shown(&out));
    let out = p.oskac(&["check", "main.osk", "--policy="]);
    assert_eq!(code(&out), 2, "{}", shown(&out));
}
