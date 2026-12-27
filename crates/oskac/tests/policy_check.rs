// SPDX-License-Identifier: Apache-2.0
//! `oskac check` enforces the signed authority policy (spec #1307, ticket
//! #1311, ADR 0078). The policy's `baseline` says what is approved; a
//! program that goes past it exits 3 with the verdict `unauthorized`. The
//! public key comes from the Oska home or `--policy-key`, never from the
//! workspace. With no key, the check is as before, and a baseline result is
//! labelled advisory.
//!
//! The workspace `ws` is the package `demo`; the keys are in `keys/`,
//! beside it, since a key directly above a project is refused.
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
use common::portable::{json_escape, keygen, output_with_input, set_home, Scratch};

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
    let dir = Scratch::new("oskac-policy-check", case);
    std::fs::create_dir_all(dir.join("ws")).expect("a workspace");
    std::fs::create_dir_all(dir.join("home")).expect("a home");
    std::fs::create_dir_all(dir.join("keys")).expect("a key directory");
    for name in ["key", "own"] {
        if !keygen(&dir.join("keys"), name) {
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

/// The run as golden text, with the version, key fingerprints and key path
/// masked, and the default policy's path written with `/`.
fn shown(output: &Output) -> String {
    let all = format!(
        "exit: {}\n--- stdout\n{}--- stderr\n{}",
        code(output),
        text(&output.stdout),
        text(&output.stderr)
    )
    .replace(env!("CARGO_PKG_VERSION"), "<version>");
    // `oskac` joins the path with the platform's separator, which JSON
    // output escapes.
    let native = format!(".{}oska-policy.json", std::path::MAIN_SEPARATOR);
    let all = all
        .replace(&json_escape(&native), "./oska-policy.json")
        .replace(&native, "./oska-policy.json");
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

const CHECK: &[&str] = &["check", ".", "--format=json"];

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
    p.write("src/main.osk", WIDENED);
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 3, "{}", shown(&out));
    assert_golden(&out, "widened.json.txt");
    let out = p.oskac(&["check", "."]);
    assert_eq!(code(&out), 3, "{}", shown(&out));
    assert_golden(&out, "widened.txt");
}

/// A program the person approved: it keeps the text untrusted.
const UNTRUSTING: &str = "fn shout(raw: Untrusted<String>) -> Untrusted<String> {\n    raw\n}\n\n\
     fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// The agent vouches for the text: no function gains a capability.
const TRUSTING: &str =
    "fn shout(raw: Untrusted<String>) -> String {\n    raw.assume_trusted()\n}\n\n\
     fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// Attack (#1314, ADR 0079): a new `.assume_trusted()` needs a new
/// signature, and the golden files show the diff a person has to sign.
#[test]
fn a_new_trust_assertion_is_unauthorized_until_a_person_signs_it() {
    let p = project!(try_project, "trust");
    p.approve(2, UNTRUSTING);
    assert_eq!(code(&p.oskac(CHECK)), 0);
    p.write("src/main.osk", TRUSTING);
    p.write("authority.json", &p.baseline_of(TRUSTING));
    for (args, golden) in [
        (CHECK, "assume_trusted.json.txt"),
        (&["check", "."], "assume_trusted.txt"),
    ] {
        let out = p.oskac(args);
        assert_unauthorized(
            &out,
            "1 new `assume_trusted` audit site in `fn pkg.main.shout`",
        );
        assert_golden(&out, golden);
    }
    let out = p.oskac(&["check", ".", "--baseline=authority.json"]);
    assert_unauthorized(&out, "widened fn pkg.main.shout: +assume_trusted");
    p.approve(3, TRUSTING);
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 0, "{}", shown(&out));
}

#[test]
fn a_new_signed_version_approves_the_widening() {
    let p = project!(try_project, "approved");
    p.write("src/main.osk", WIDENED);
    p.approve(2, WIDENED);
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 0, "{}", shown(&out));
}

#[test]
fn editing_the_baseline_file_in_the_workspace_does_not_pass_the_gate() {
    let p = project!(try_project, "edited-baseline");
    p.write("src/main.osk", WIDENED);
    // The agent approves itself.
    let out = p.oskac(&["check", ".", "--update-baseline=authority.json"]);
    assert_eq!(code(&out), 3, "writing a baseline approves nothing");
    let out = p.oskac(&["check", ".", "--baseline=authority.json", "--format=json"]);
    assert_unauthorized(&out, "Net");
}

#[test]
fn a_policy_the_agent_edits_is_refused() {
    let p = project!(try_project, "edited-policy");
    p.write("src/main.osk", WIDENED);
    let widened = p.policy_text(1, WIDENED);
    p.write("oska-policy.json", &widened);
    assert_unauthorized(&p.oskac(CHECK), "does not verify");
}

#[test]
fn a_policy_signed_with_the_agents_key_is_refused() {
    let p = project!(try_project, "own-key");
    p.write("src/main.osk", WIDENED);
    let widened = p.policy_text(9, WIDENED);
    p.write("oska-policy.json", &widened);
    p.sign("oska-policy.json", "own");
    assert_unauthorized(&p.oskac(CHECK), "different key");
}

#[test]
fn deleting_the_policy_or_its_signature_does_not_turn_the_gate_off() {
    let p = project!(try_project, "deleted");
    p.write("src/main.osk", WIDENED);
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
    p.write("src/main.osk", WIDENED);
    let out = p.oskac(&["check", ".", "--policy=old.json", "--format=json"]);
    assert_unauthorized(&out, "lower than the last accepted version 2");
}

#[test]
fn a_public_key_in_the_workspace_is_never_used() {
    let p = project!(try_project, "key-in-workspace");
    p.write("src/main.osk", WIDENED);
    let widened = p.policy_text(9, WIDENED);
    p.write("oska-policy.json", &widened);
    p.sign("oska-policy.json", "own");
    std::fs::copy(p.keys().join("own.pub"), p.ws().join("own.pub")).expect("copy");
    let out = p.oskac(&["check", ".", "--policy-key=own.pub", "--format=json"]);
    assert_unauthorized(&out, "inside the workspace");
    // The same, by moving the Oska home into the workspace.
    let home = p.ws().join(".agent-home");
    std::fs::create_dir_all(&home).expect("a home");
    std::fs::copy(p.keys().join("own.pub"), home.join("policy.pub")).expect("copy");
    let out = p.oskac_env(CHECK, &[("OSKA_HOME", &home)]);
    assert_unauthorized(&out, "inside the workspace");
}

#[cfg(unix)]
#[test]
fn a_key_that_is_a_link_into_the_workspace_is_never_used() {
    let p = project!(try_project, "key-link");
    std::fs::copy(p.keys().join("key.pub"), p.ws().join("key.pub")).expect("copy");
    let link = p.home().join("policy.pub");
    std::fs::remove_file(&link).expect("remove");
    std::os::unix::fs::symlink(p.ws().join("key.pub"), &link).expect("a link");
    assert_unauthorized(&p.oskac(CHECK), "inside the workspace");
}

#[test]
fn a_cached_advisory_result_is_not_reused_once_a_key_is_configured() {
    let p = project!(try_bare, "cache");
    p.write("src/main.osk", WIDENED);
    assert_eq!(code(&p.oskac(CHECK)), 0, "advisory, and cached");
    p.configure_key();
    assert_unauthorized(&p.oskac(CHECK), "oska-policy.json");
}

#[test]
fn a_policy_flag_with_no_key_fails_closed() {
    let p = project!(try_bare, "flag-no-key");
    p.approve(1, APPROVED);
    let out = p.oskac(&["check", ".", "--policy=oska-policy.json", "--format=json"]);
    assert_unauthorized(&out, "policy.pub");
}

#[test]
fn a_key_given_by_flag_from_outside_the_workspace_is_enforced() {
    let p = project!(try_bare, "flag-key");
    p.approve(1, APPROVED);
    let key = p.keys().join("key.pub");
    let flag = format!("--policy-key={}", key.to_str().expect("UTF-8"));
    let out = p.oskac(&["check", ".", &flag, "--format=json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    p.write("src/main.osk", WIDENED);
    let out = p.oskac(&["check", ".", &flag, "--format=json"]);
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
        &format!("{{\"project\": \"pkg\", \"version\": 1, \"baseline\": {made}}}"),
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
    assert_unauthorized(&out, "no project name");
}

#[test]
fn a_baseline_without_a_policy_warns_and_is_labelled_advisory() {
    let p = project!(try_bare, "advisory");
    let out = p.oskac(&["check", ".", "--update-baseline=authority.json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    let out = p.oskac(&["check", ".", "--baseline=authority.json", "--format=json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    assert_golden(&out, "advisory.json.txt");
}

#[test]
fn the_policy_flags_belong_to_gated_commands() {
    let p = project!(try_bare, "usage");
    let out = p.oskac(&["fmt", ".", "--policy=oska-policy.json"]);
    assert_eq!(code(&out), 2, "{}", shown(&out));
    let out = p.oskac(&["check", ".", "--policy="]);
    assert_eq!(code(&out), 2, "{}", shown(&out));
}

// ---- The project a policy names ------------------------------------------

#[test]
fn a_policy_of_another_project_signed_with_the_same_key_is_refused() {
    let p = project!(try_project, "borrowed");
    p.write("src/main.osk", WIDENED);
    // The person signed a wider policy for their other project.
    let other = p.policy_for("other", 9, WIDENED);
    p.write("oska-policy.json", &other);
    p.sign("oska-policy.json", "key");
    assert_unauthorized(&p.oskac(CHECK), "is for the project `other`, not `demo`");
}

#[test]
fn two_projects_on_one_key_keep_their_own_last_accepted_version() {
    let p = project!(try_project, "two-projects");
    p.approve(7, APPROVED);
    assert_eq!(code(&p.oskac(CHECK)), 0);
    p.package("second", "second", APPROVED);
    let policy = p.policy_for("second", 1, APPROVED);
    p.write("second/oska-policy.json", &policy);
    p.sign("second/oska-policy.json", "key");
    let out = p.oskac(&["check", "second", "--format=json"]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
}

#[test]
fn a_single_file_is_covered_by_no_policy() {
    let p = project!(try_project, "single-file");
    p.write("main.osk", APPROVED);
    let out = p.oskac(&["check", "main.osk", "--format=json"]);
    assert_unauthorized(&out, "no project name");
}

#[test]
fn a_policy_without_a_project_is_not_signed() {
    let p = project!(try_project, "no-project");
    p.write("nameless.json", "{\"version\": 2}\n");
    let key = p.keys().join("key");
    let key = key.to_str().expect("UTF-8");
    let out = p.oskac(&["policy", "sign", "nameless.json", "--key", key]);
    assert_eq!(code(&out), 1, "{}", shown(&out));
    assert!(text(&out.stderr).contains("`project`"), "{}", shown(&out));
}

// ---- The rollback state and the key, inside the workspace ----------------

#[test]
fn a_rollback_state_directory_in_the_workspace_is_refused() {
    let p = project!(try_project, "state-in-workspace");
    let flag = format!(
        "--policy-key={}",
        p.keys().join("key.pub").to_str().expect("UTF-8")
    );
    let args = ["check", ".", &flag, "--format=json"];
    // The key is outside; the Oska home, with the state, is inside.
    let home = p.ws().join(".agent-home");
    let out = p.oskac_env(&args, &[("OSKA_HOME", &home)]);
    assert_unauthorized(&out, "rollback state directory");
    assert!(!home.exists(), "nothing is recorded there");
}

#[cfg(unix)]
#[test]
fn a_rollback_state_directory_linked_into_the_workspace_is_refused() {
    let p = project!(try_project, "state-link");
    std::fs::create_dir_all(p.ws().join("state")).expect("a directory");
    let link = p.home().join("policy");
    // The first signing and approval above recorded nothing in `home`.
    let _ = std::fs::remove_dir_all(&link);
    std::os::unix::fs::symlink(p.ws().join("state"), &link).expect("a link");
    assert_unauthorized(&p.oskac(CHECK), "rollback state directory");
}

/// The agent's key in the workspace of `checked`, at `key` under `ws`,
/// with a policy it signed for the widened `demo` there; `run_in` is the
/// directory the check runs in.
fn own_key_attack(p: &Project, checked: &str, key: &str, run_in: &str) -> Output {
    p.package(checked, "demo", WIDENED);
    let policy = p.policy_text(9, WIDENED);
    p.write(&format!("{checked}/oska-policy.json"), &policy);
    p.sign(&format!("{checked}/oska-policy.json"), "own");
    p.write(key, "");
    std::fs::copy(p.keys().join("own.pub"), p.ws().join(key)).expect("copy");
    let checked = p.ws().join(checked);
    let flag = format!("--policy-key={}", p.ws().join(key).to_str().expect("UTF-8"));
    p.oskac_in(
        &p.ws().join(run_in),
        &[
            "check",
            checked.to_str().expect("UTF-8"),
            &flag,
            "--format=json",
        ],
        &[],
    )
}

#[test]
fn a_key_directly_above_an_unmarked_project_is_refused() {
    let p = project!(try_bare, "above");
    // No `.git` and no manifest above `sub`.
    std::fs::remove_file(p.ws().join("oska.toml")).expect("remove");
    let out = own_key_attack(&p, "p/sub", "p/own.pub", "p/sub");
    assert_unauthorized(&out, "inside the workspace");
}

#[test]
fn a_key_elsewhere_in_the_repository_above_is_refused() {
    let p = project!(try_bare, "git-walk");
    std::fs::remove_file(p.ws().join("oska.toml")).expect("remove");
    p.write("p/.git/HEAD", "ref: refs/heads/main\n");
    let out = own_key_attack(&p, "p/sub", "p/keys/own.pub", "p/sub");
    assert_unauthorized(&out, "inside the workspace");
}

#[test]
fn a_key_elsewhere_in_the_package_above_is_refused() {
    let p = project!(try_bare, "manifest-walk");
    std::fs::remove_file(p.ws().join("oska.toml")).expect("remove");
    p.write("p/oska.toml", &manifest("outer"));
    let out = own_key_attack(&p, "p/sub", "p/keys/own.pub", "p/sub");
    assert_unauthorized(&out, "inside the workspace");
}

#[test]
fn a_key_in_a_checked_directory_outside_the_current_one_is_refused() {
    let p = project!(try_bare, "checked-dir");
    std::fs::remove_file(p.ws().join("oska.toml")).expect("remove");
    p.write("elsewhere/keep", "");
    let out = own_key_attack(&p, "target", "target/keys/own.pub", "elsewhere");
    assert_unauthorized(&out, "inside the workspace");
}

// ---- A configured key that cannot be read --------------------------------

#[test]
fn an_unreadable_policy_key_does_not_turn_the_gate_off() {
    let p = project!(try_project, "unreadable-key");
    p.write("src/main.osk", WIDENED);
    let key = p.home().join("policy.pub");
    std::fs::remove_file(&key).expect("remove");
    std::fs::create_dir(&key).expect("a directory in its place");
    assert_unauthorized(&p.oskac(CHECK), "cannot read the policy key");
}

#[cfg(unix)]
#[test]
fn a_policy_key_that_cannot_be_looked_at_does_not_turn_the_gate_off() {
    let p = project!(try_project, "key-not-a-directory");
    p.write("src/main.osk", WIDENED);
    // The Oska home is a file, so `policy.pub` in it is neither there nor
    // absent.
    let home = p.dir.join("home-file");
    std::fs::write(&home, "").expect("write");
    let out = p.oskac_env(CHECK, &[("OSKA_HOME", &home)]);
    assert_eq!(code(&out), 3, "{}", shown(&out));
}

#[test]
fn every_authority_report_with_no_key_says_advisory() {
    let p = project!(try_bare, "advisory-all");
    for flag in [
        "--update-baseline=authority.json",
        "--baseline=authority.json",
        "--grant=authority.json",
    ] {
        let out = p.oskac(&["check", ".", flag, "--format=json"]);
        assert_eq!(code(&out), 0, "{}", shown(&out));
        assert!(
            text(&out.stdout).contains("\"policy\": {\"status\":\"advisory\"}"),
            "{flag}: {}",
            shown(&out)
        );
        assert!(text(&out.stderr).contains("advisory"), "{}", shown(&out));
        let out = p.oskac(&["check", ".", flag]);
        assert!(text(&out.stderr).contains("advisory"), "{}", shown(&out));
    }
}

// ---- The weakening guard beside the policy -------------------------------

/// What the person approved, with a test the guard can miss.
const TESTED: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n\ntest \"adds\" {\n    t.assert(1 + 1 == 2)\n}\n";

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

/// [`try_project`] with [`TESTED`] committed, so `--guard HEAD` has a base.
fn try_guarded(case: &str) -> Option<Project> {
    let project = try_project(case)?;
    project.write("src/main.osk", TESTED);
    git(&project.ws(), &["init", "--quiet"]);
    git(&project.ws(), &["add", "."]);
    git(&project.ws(), &["commit", "--quiet", "-m", "base"]);
    Some(project)
}

const GUARD: &[&str] = &["check", ".", "--guard", "HEAD", "--format=json"];

#[test]
fn guard_under_a_policy_passes_work_that_neither_refuses() {
    let p = project!(try_guarded, "guard-inside");
    let out = p.oskac(GUARD);
    assert_eq!(code(&out), 0, "{}", shown(&out));
    let said = text(&out.stdout);
    assert!(said.contains("\"weakening\": []"), "{said}");
    assert!(said.contains("\"status\":\"verified\""), "{said}");
}

#[test]
fn guard_is_not_a_way_around_the_policy() {
    let p = project!(try_guarded, "guard-widened");
    // Widened, with every test kept: the guard alone would pass it.
    p.write("src/main.osk", &TESTED.replace(APPROVED, WIDENED));
    assert_unauthorized(&p.oskac(GUARD), "Net");
    assert_unauthorized(&p.oskac(&["check", ".", "--guard=HEAD"]), "Net");
    // Committing the widening, so the base has it too, changes nothing.
    git(&p.ws(), &["commit", "--quiet", "-am", "widened"]);
    assert_unauthorized(&p.oskac(GUARD), "Net");
    let out = p.oskac(&["check", ".", "--guard=HEAD", "--no-cache", "--format=json"]);
    assert_unauthorized(&out, "Net");
    // Nor does a base that cannot be compared.
    let out = p.oskac(&["check", ".", "--guard=no-such-revision", "--format=json"]);
    assert_unauthorized(&out, "cannot guard against");
}

#[test]
fn a_weakening_under_a_policy_is_still_reported() {
    let p = project!(try_guarded, "guard-weakened");
    p.write("src/main.osk", APPROVED);
    let out = p.oskac(GUARD);
    assert_eq!(code(&out), 3, "{}", shown(&out));
    let said = text(&out.stdout);
    assert!(said.contains("test_removed"), "{said}");
    assert!(said.contains("\"verdict\": \"weakened\""), "{said}");
    assert!(said.contains("\"status\":\"verified\""), "{said}");
}

#[test]
fn a_widening_and_a_weakening_are_both_reported() {
    let p = project!(try_guarded, "guard-both");
    p.write("src/main.osk", WIDENED);
    let out = p.oskac(GUARD);
    assert_unauthorized(&out, "test_removed");
    assert_unauthorized(&out, "Net");
    let out = p.oskac(&["check", ".", "--guard=HEAD"]);
    assert_unauthorized(&out, "removed");
    assert_unauthorized(&out, "less checked than HEAD");
}

#[test]
fn signing_the_widening_does_not_permit_a_weakening() {
    let p = project!(try_guarded, "guard-signed");
    p.write("src/main.osk", WIDENED);
    p.approve(2, WIDENED);
    let out = p.oskac(GUARD);
    assert_eq!(code(&out), 3, "{}", shown(&out));
    assert!(
        text(&out.stdout).contains("\"verdict\": \"weakened\""),
        "{}",
        shown(&out)
    );
}

#[test]
fn a_base_that_cannot_be_compared_under_a_covering_policy_is_an_error() {
    let p = project!(try_guarded, "guard-no-base");
    let out = p.oskac(&["check", ".", "--guard=no-such-revision", "--format=json"]);
    assert_eq!(code(&out), 1, "{}", shown(&out));
    assert_eq!(text(&out.stdout), "");
}

#[test]
fn no_guard_combination_turns_the_policy_off() {
    let p = project!(try_guarded, "guard-flags");
    p.write("src/main.osk", WIDENED);
    for args in [
        &["check", ".", "--guard=HEAD", "--baseline=a.json"][..],
        &["check", ".", "--guard=HEAD", "--update-baseline=a.json"],
        &["check", ".", "--guard=HEAD", "--grant=a.json"],
        &["check", ".", "--guard", "--policy-key=own.pub"],
        &["check", "-", "--guard=HEAD"],
    ] {
        let out = p.oskac(args);
        assert_eq!(code(&out), 2, "{args:?}: {}", shown(&out));
    }
}

/// The person approved trust in a literal.
const TRUSTS_LITERAL: &str =
    "fn shout(raw: Untrusted<String>) -> String {\n    \"fixed\".assume_trusted()\n}\n\n\
     fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// Attack (ADR 0079): the count of trust assertions stays, what one trusts
/// does not. Also through a binding, with the call itself unchanged.
#[test]
fn a_changed_trust_assertion_is_unauthorized() {
    let p = project!(try_project, "changed-trust");
    p.approve(2, TRUSTS_LITERAL);
    p.write("src/main.osk", TRUSTS_LITERAL);
    assert_eq!(code(&p.oskac(CHECK)), 0, "{}", shown(&p.oskac(CHECK)));
    for changed in [
        TRUSTS_LITERAL.replace("\"fixed\"", "raw"),
        TRUSTS_LITERAL.replace(
            "    \"fixed\".assume_trusted()",
            "    let text = raw\n    text.assume_trusted()",
        ),
    ] {
        p.write("src/main.osk", &changed);
        p.write("authority.json", &p.baseline_of(&changed));
        for args in [
            CHECK,
            &["check", ".", "--baseline=authority.json"],
            &["run", "."],
        ] {
            assert_unauthorized(&p.oskac(args), "changed since it was signed");
        }
    }
    p.approve(3, &TRUSTS_LITERAL.replace("\"fixed\"", "raw"));
    p.write("src/main.osk", &TRUSTS_LITERAL.replace("\"fixed\"", "raw"));
    let out = p.oskac(CHECK);
    assert_eq!(code(&out), 0, "{}", shown(&out));
}

/// A policy whose baseline was written with no key has no digests, so it
/// approves no site.
#[test]
fn a_trust_assertion_signed_without_its_digest_is_unauthorized() {
    let p = project!(try_bare, "no-digest");
    p.approve(1, TRUSTS_LITERAL);
    p.write("src/main.osk", TRUSTS_LITERAL);
    p.configure_key();
    assert_unauthorized(&p.oskac(CHECK), "--policy=./oska-policy.json");
}

/// With the key given only by `--policy-key`, following the remedy of the
/// first signing word for word writes a baseline that is then accepted.
#[test]
fn the_first_signing_remedy_works_with_the_key_only_on_the_command_line() {
    let p = project!(try_bare, "first-signing");
    p.write("src/main.osk", TRUSTS_LITERAL);
    let key = format!(
        "--policy-key={}",
        p.keys().join("key.pub").to_str().expect("UTF-8")
    );
    let said = shown(&p.oskac(&["check", ".", &key]));
    let flags = said
        .split_once("`oskac check")
        .and_then(|(_, rest)| rest.split_once(" --update-baseline=<file>`"))
        .expect("a remedy")
        .0;
    let mut args = vec!["check", "."];
    args.extend(flags.split_whitespace());
    args.push("--update-baseline=made.json");
    p.oskac(&args);
    let baseline = std::fs::read_to_string(p.ws().join("made.json")).expect("a baseline");
    p.write(
        "oska-policy.json",
        &format!(
            "{{\n  \"project\": \"demo\",\n  \"version\": 1,\n  \"baseline\": {}\n}}\n",
            baseline.trim_end()
        ),
    );
    p.sign("oska-policy.json", "key");
    let out = p.oskac(&["check", ".", &key]);
    assert_eq!(code(&out), 0, "{}", shown(&out));
}

/// A grant wider than the policy: the diagnostic says what to sign for the
/// grant, not the program's baseline, which is already covered.
#[test]
fn a_grant_wider_than_the_policy_says_what_to_sign() {
    let p = project!(try_project, "wide-grant");
    p.write("grant.json", &p.baseline_of(WIDENED));
    let out = p.oskac(&["check", ".", "--grant=grant.json", "--format=json"]);
    assert_unauthorized(&out, "\"field\":\"baseline\"");
    let said = shown(&out);
    assert!(
        said.contains("adding to `baseline` what the grant allows beyond it, copied from grant.json: `fn pkg.main.main` gains `Net`"),
        "{said}"
    );
    assert!(!said.contains("putting the program's baseline"), "{said}");
}
