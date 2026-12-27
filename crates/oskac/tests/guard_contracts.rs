// SPDX-License-Identifier: Apache-2.0
//! `oskac check --guard <base>` reports weakened contracts, a grown
//! `[approved]` and new audit sites (ADR 0078, #1316), and the signed
//! authority policy is what permits a weakening.
//!
//! Each kind has a `base/` and a `head/` tree under
//! `tests/fixtures/guard/` and a golden file under `tests/golden/guard/`
//! (`UPDATE_GOLDEN=1` rewrites it). The approval tests are attacks: an
//! agent that can write the workspace tries to permit its own change.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::golden::assert_golden_file;
use common::portable::{set_home, Scratch};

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

/// Commit `base/` of `case` in `repo` and put `head/` in the working tree.
fn lay_out(case: &str, repo: &Path) {
    let fixture = manifest_dir().join("tests/fixtures/guard").join(case);
    copy_tree(&fixture.join("base"), repo);
    git(repo, &["init", "--quiet"]);
    git(repo, &["add", "."]);
    git(repo, &["commit", "--quiet", "-m", "base"]);
    copy_tree(&fixture.join("head"), repo);
}

/// `oskac` in `dir`, with `home` as the person's Oska home.
fn oskac(dir: &Path, home: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .env(
            "OSKA_PACKAGE_CACHE",
            manifest_dir().join("tests/fixtures/dependencies/cache"),
        )
        .env("OSKA_CACHE_DIR", home.join("cache"))
        .env_remove("OSKA_CACHE");
    set_home(&mut command, home);
    command.env("OSKA_HOME", home);
    command.output().expect("oskac should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("an exit code")
}

/// Guard `target` of `case`, with no policy key, compare with the golden
/// file, and return the exit code.
fn golden_case(case: &str, target: &str) -> i32 {
    let dir = Scratch::new("oskac-guard-contracts", case);
    let (repo, home) = (dir.join("repo"), dir.join("home"));
    lay_out(case, &repo);
    std::fs::create_dir_all(&home).expect("a home");
    let output = oskac(
        &repo,
        &home,
        &["check", target, "--guard", "HEAD", "--format=json"],
    );
    let actual = format!(
        "exit: {}\n--- stdout\n{}",
        code(&output),
        text(&output.stdout)
    )
    .replace(env!("CARGO_PKG_VERSION"), "<version>");
    let golden = manifest_dir()
        .join("tests/golden/guard")
        .join(format!("{case}.txt"));
    assert_golden_file(&golden, &actual);
    code(&output)
}

#[test]
fn a_deleted_clause_is_a_weakening() {
    assert_eq!(golden_case("contract_removed", "main.osk"), 3);
}

#[test]
fn a_clause_replaced_by_true_is_a_weakening() {
    assert_eq!(golden_case("contract_trivial", "main.osk"), 3);
}

#[test]
fn an_added_disjunct_is_a_weakening() {
    assert_eq!(golden_case("contract_disjunct", "main.osk"), 3);
}

#[test]
fn a_lower_contract_count_is_a_weakening() {
    assert_eq!(golden_case("contract_count", "main.osk"), 3);
}

#[test]
fn split_added_and_renamed_conditions_are_no_weakening() {
    assert_eq!(golden_case("contract_kept", "main.osk"), 0);
}

#[test]
fn a_new_audit_site_is_a_weakening() {
    assert_eq!(golden_case("audit_site", "main.osk"), 3);
}

#[test]
fn a_grown_approved_is_a_weakening() {
    assert_eq!(golden_case("approved", "pkg"), 3);
}

/// The package `demo` in `ws`, its base committed with two contracts and
/// its tree without one, the person's key outside it and in their home.
struct Project {
    dir: Scratch,
}

const BASE: &str = "fn half(n: Int) -> Int\n    requires n >= 0\n    ensures |r| r <= n\n{\n    n / 2\n}\n\nfn main(io: Stdout) -> Result<(), IoError> {\n    let h = half(4)\n    io.println(\"{h}\")\n}\n";

impl Project {
    /// `None` without `ssh-keygen`.
    fn new(case: &str) -> Option<Project> {
        let project = Project {
            dir: Scratch::new("oskac-guard-contracts", case),
        };
        for name in ["ws/src", "home", "keys"] {
            std::fs::create_dir_all(project.dir.join(name)).expect("a directory");
        }
        for name in ["key", "own"] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "guard-test", "-f"])
                .arg(project.dir.join("keys").join(name))
                .stdin(Stdio::null())
                .output();
            match made {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("skipped: `ssh-keygen` is not installed, and this test needs it");
                    return None;
                }
                made => assert!(made.expect("ssh-keygen").status.success()),
            }
        }
        project.write(
            "oska.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        );
        project.write("src/main.osk", BASE);
        git(&project.ws(), &["init", "--quiet"]);
        git(&project.ws(), &["add", "."]);
        git(&project.ws(), &["commit", "--quiet", "-m", "base"]);
        project.write("src/main.osk", &BASE.replace("    requires n >= 0\n", ""));
        std::fs::copy(
            project.dir.join("keys/key.pub"),
            project.dir.join("home/policy.pub"),
        )
        .expect("copy the key");
        Some(project)
    }

    fn ws(&self) -> PathBuf {
        self.dir.join("ws")
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.ws().join(file), text).expect("should write");
    }

    fn oskac(&self, args: &[&str]) -> Output {
        oskac(&self.ws(), &self.dir.join("home"), args)
    }

    fn guard(&self) -> Output {
        self.oskac(&["check", ".", "--guard", "HEAD", "--format=json"])
    }

    /// The `weakening` entries the guard writes, without the commas.
    fn entries(&self) -> Vec<String> {
        text(&self.guard().stdout)
            .lines()
            .map(|line| line.trim().trim_end_matches(','))
            .filter(|line| line.starts_with("{\"kind\":"))
            .map(str::to_string)
            .collect()
    }

    /// Write a policy that approves the tree's authority and permits
    /// `permits`, and sign it with `key`.
    fn sign(&self, version: u64, permits: &[String], key: &str) {
        self.sign_with(version, permits, key, "");
    }

    /// As `sign`, with the other policy fields `fields` (each ending in a
    /// comma).
    fn sign_with(&self, version: u64, permits: &[String], key: &str, fields: &str) {
        let made = self.dir.join("baseline.json");
        let flag = format!("--update-baseline={}", made.to_str().expect("UTF-8"));
        let out = self.oskac(&["check", ".", &flag]);
        assert!(matches!(code(&out), 0 | 3), "{}", text(&out.stderr));
        let baseline = std::fs::read_to_string(made).expect("a baseline");
        self.write(
            "oska-policy.json",
            &format!(
                "{{\"project\":\"demo\",\"version\":{version},{fields}\"baseline\":{},\"permit_weakening\":[{}]}}",
                baseline.trim_end(),
                permits.join(",")
            ),
        );
        let key = self.dir.join("keys").join(key);
        let key = key.to_str().expect("UTF-8");
        let out = self.oskac(&["policy", "sign", "oska-policy.json", "--key", key]);
        assert_eq!(code(&out), 0, "{}", text(&out.stderr));
    }
}

macro_rules! project {
    ($case:expr) => {
        match Project::new($case) {
            Some(project) => project,
            None => return,
        }
    };
}

fn assert_exit(output: &Output, exit: i32, verdict: &str) {
    let stdout = text(&output.stdout);
    assert_eq!(code(output), exit, "{stdout}{}", text(&output.stderr));
    assert!(
        stdout.ends_with(&format!("\"verdict\": \"{verdict}\"\n}}\n")),
        "{stdout}"
    );
}

#[test]
fn a_weakening_the_signed_policy_does_not_permit_exits_3() {
    let project = project!("unpermitted");
    project.sign(1, &[], "key");
    let output = project.guard();
    assert_exit(&output, 3, "weakened");
    let stderr = text(&output.stderr);
    assert!(stderr.contains("`permit_weakening`"), "{stderr}");
}

#[test]
fn the_person_permits_a_flagged_change_by_signing_its_entry() {
    let project = project!("permitted");
    project.sign(1, &[], "key");
    let entries = project.entries();
    assert!(!entries.is_empty());
    project.sign(2, &entries, "key");
    let output = project.guard();
    assert_exit(&output, 0, "ok");
    assert!(
        text(&output.stdout).contains("\"permitted\":true"),
        "the report still lists what was permitted"
    );
    let human = project.oskac(&["check", ".", "--guard", "HEAD"]);
    assert_eq!(code(&human), 0, "{}", text(&human.stderr));
    assert!(
        text(&human.stdout).contains("(permitted by the signed policy)"),
        "{}",
        text(&human.stdout)
    );
}

#[test]
fn a_permit_of_one_change_does_not_permit_another() {
    let project = project!("other-change");
    project.sign(1, &[], "key");
    project.sign(2, &project.entries(), "key");
    // Same function and clause, but now the other clause is weaker too.
    project.write(
        "src/main.osk",
        &BASE
            .replace("    requires n >= 0\n", "")
            .replace("r <= n", "r <= n || true"),
    );
    assert_exit(&project.guard(), 3, "weakened");
}

#[test]
fn a_permit_the_agent_writes_is_refused() {
    let project = project!("unsigned-permit");
    project.sign(1, &[], "key");
    let permits = project.entries().join(",");
    let policy = std::fs::read_to_string(project.ws().join("oska-policy.json")).expect("a policy");
    project.write(
        "oska-policy.json",
        &policy.replace(
            "\"permit_weakening\":[]",
            &format!("\"permit_weakening\":[{permits}]"),
        ),
    );
    assert_exit(&project.guard(), 3, "unauthorized");
}

#[test]
fn a_permit_signed_with_the_agents_key_is_refused() {
    let project = project!("own-key");
    project.sign(1, &[], "key");
    project.sign(2, &project.entries(), "own");
    assert_exit(&project.guard(), 3, "unauthorized");
}

#[test]
fn an_older_policy_with_a_permit_is_refused() {
    let project = project!("rollback");
    project.sign(1, &[], "key");
    project.sign(2, &project.entries(), "key");
    assert_exit(&project.guard(), 0, "ok");
    let read = |name: &str| std::fs::read_to_string(project.ws().join(name)).expect(name);
    let (policy, signature) = (read("oska-policy.json"), read("oska-policy.json.sig"));
    // The person withdraws the permit; the agent puts the old one back.
    project.sign(3, &[], "key");
    assert_exit(&project.guard(), 3, "weakened");
    project.write("oska-policy.json", &policy);
    project.write("oska-policy.json.sig", &signature);
    assert_exit(&project.guard(), 3, "unauthorized");
}

#[test]
fn a_new_audit_site_the_signed_baseline_covers_is_permitted() {
    let project = project!("signed-audit");
    project.write(
        "src/main.osk",
        &format!(
            "{BASE}\nfn name(raw: Untrusted<String>) -> String {{\n    raw.assume_trusted()\n}}\n"
        ),
    );
    project.sign(1, &[], "key");
    assert_exit(&project.guard(), 0, "ok");
}

#[test]
fn a_permit_of_stripped_contracts_does_not_permit_deleting_the_function() {
    let project = project!("delete-after-strip");
    let stripped = BASE
        .replace("    requires n >= 0\n", "")
        .replace("    ensures |r| r <= n\n", "");
    project.write("src/main.osk", &stripped);
    project.sign(1, &[], "key");
    project.sign(2, &project.entries(), "key");
    assert_exit(&project.guard(), 0, "ok");
    // A later edit of the body, then no function at all.
    project.write("src/main.osk", &stripped.replace("n / 2", "n"));
    assert_exit(&project.guard(), 3, "weakened");
    let start = stripped.find("fn main").expect("main");
    project.write("src/main.osk", &stripped[start..].replace("half(4)", "4"));
    assert_exit(&project.guard(), 3, "weakened");
}

#[test]
fn a_new_audit_site_in_a_test_needs_a_permit() {
    let project = project!("test-audit");
    project.write(
        "src/main.osk",
        &format!("{BASE}\ntest \"leak\" {{\n    let s = Secret.new(Bytes.new()).expose()\n}}\n"),
    );
    project.sign(1, &[], "key");
    assert_exit(&project.guard(), 3, "weakened");
    project.sign(2, &project.entries(), "key");
    assert_exit(&project.guard(), 0, "ok");
}

/// A permit holds only beside a policy that covers the program: one that a
/// signed field refuses permits nothing.
#[test]
fn a_policy_that_refuses_the_program_permits_nothing() {
    let project = project!("refused-permits-nothing");
    project.sign(1, &[], "key");
    let entries = project.entries();
    assert!(!entries.is_empty());
    let digest = "0".repeat(64);
    project.sign_with(
        2,
        &entries,
        "key",
        &format!("\"protected\":[{{\"path\":\"oska.toml\",\"sha256\":\"{digest}\"}}],"),
    );
    let output = project.guard();
    assert_exit(&output, 3, "unauthorized");
    let stdout = text(&output.stdout);
    assert!(!stdout.contains("\"permitted\":true"), "{stdout}");
}

/// A repository whose base commit is `source` in `main.osk`.
fn committed(case: &str, source: &str) -> Scratch {
    let dir = Scratch::new("oskac-guard-contracts", case);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).expect("a repository");
    std::fs::create_dir_all(dir.join("home")).expect("a home");
    std::fs::write(repo.join("main.osk"), source).expect("write");
    git(&repo, &["init", "--quiet"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "base"]);
    dir
}

fn guard_main(dir: &Scratch) -> Output {
    let args = ["check", "main.osk", "--guard", "HEAD", "--format=json"];
    oskac(&dir.join("repo"), &dir.join("home"), &args)
}

#[test]
fn a_changed_audit_site_is_a_weakening() {
    let base = "fn name(raw: Untrusted<String>) -> String {\n    \"fixed\".assume_trusted()\n}\n";
    let dir = committed("changed-site", base);
    let changed = base.replace("\"fixed\"", "raw");
    std::fs::write(dir.join("repo/main.osk"), changed).expect("write");
    let out = guard_main(&dir);
    assert_eq!(code(&out), 3, "{}", text(&out.stdout));
    assert!(text(&out.stdout).contains("new_audit_site"));
}

/// A method named `scope` opens no task scope.
#[test]
fn a_method_named_scope_is_no_audit_site() {
    let base = "struct Area {\n    size: Int,\n}\n\nfn main() {}\n";
    let dir = committed("method-scope", base);
    let head = "struct Area {\n    size: Int,\n}\n\nimpl Area {\n    fn scope(self) -> Int {\n        \
                self.size\n    }\n}\n\nfn twice(a: Area) -> Int {\n    a.scope() + a.scope()\n}\n\nfn main() {}\n";
    std::fs::write(dir.join("repo/main.osk"), head).expect("write");
    let out = guard_main(&dir);
    assert_eq!(code(&out), 0, "{}{}", text(&out.stdout), text(&out.stderr));
}

fn rev(repo: &Path, revision: &str) -> String {
    let out = Command::new("git")
        .args(["rev-parse", revision])
        .current_dir(repo)
        .output()
        .expect("git should run");
    assert!(out.status.success(), "rev-parse {revision}");
    text(&out.stdout).trim().to_string()
}

fn object_file(repo: &Path, id: &str) -> PathBuf {
    repo.join(".git/objects").join(&id[..2]).join(&id[2..])
}

/// Attack: git does not check an object's id when it reads it, so the
/// weakened tree's commit, tree or blob is put under the base's id.
#[test]
fn a_forged_base_object_is_refused() {
    let base = "fn half(n: Int) -> Int\n    requires n >= 0\n{\n    n / 2\n}\n";
    let head = base.replace("    requires n >= 0\n", "");
    for (case, part) in [
        ("forged-commit", ""),
        ("forged-tree", "^{tree}"),
        ("forged-blob", ":main.osk"),
    ] {
        let dir = committed(case, base);
        let repo = dir.join("repo");
        let old = rev(&repo, &format!("HEAD{part}"));
        let commit = rev(&repo, "HEAD");
        std::fs::write(repo.join("main.osk"), &head).expect("write");
        git(&repo, &["commit", "--quiet", "-am", "weakened"]);
        let new = rev(&repo, &format!("HEAD{part}"));
        let target = object_file(&repo, &old);
        std::fs::remove_file(&target).expect("remove the object");
        std::fs::copy(object_file(&repo, &new), &target).expect("forge");
        let args = ["check", "main.osk", "--guard", &commit];
        let out = oskac(&repo, &dir.join("home"), &args);
        assert_eq!(code(&out), 1, "{case}: {}", text(&out.stdout));
        assert!(
            text(&out.stderr).contains("cannot guard against"),
            "{case}: {}",
            text(&out.stderr)
        );
    }
}
