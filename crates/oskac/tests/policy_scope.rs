// SPDX-License-Identifier: Apache-2.0
//! What the signed authority policy holds besides its `baseline` (spec
//! #1307, ticket #1312, ADR 0078): `oska.toml [approved]`, the grant,
//! classification ceilings and protected files. Changing any of them
//! without a new signature makes `oskac check` exit 3, `unauthorized`.
//!
//! Each test is an attack by an agent that can write the workspace and not
//! the person's key, which is kept beside it in `keys/`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::golden::assert_golden_file;
use common::portable::{keygen, literal_path, set_home, shown, Scratch};

/// Uses the dependency `wire`, whose `[approved]` entry the person signed.
const SOURCE: &str = "use wire.frame\n\nfn main(io: Stdout) -> Result<(), IoError> {\n    io.println(frame.frame(\"hi\"))\n}\n";

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nwire = \"github.com/acme/wire@1.0.0\"\n\n[approved]\nwire = [\"Net\"]\n";

const SIGNED_APPROVED: &str = "\"approved\": {\"wire\": [\"Net\"]}";

/// A program that names a ceiling.
fn ceiling_source(level: &str) -> String {
    format!("fn send(host: HostConnect<{level}>) -> Int {{\n    1\n}}\n\n{SOURCE}")
}

fn fixtures() -> PathBuf {
    literal_path(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &["tests", "fixtures", "dependencies"],
    )
}

/// The workspace `ws`, the package `demo`; the person's Oska home `home`
/// and key `keys/key`, both outside it.
struct Project {
    dir: Scratch,
}

impl Project {
    fn ws(&self) -> PathBuf {
        self.dir.join("ws")
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.ws().join(file);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
        std::fs::write(file, text).expect("should write");
    }

    fn oskac(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
        command
            .args(args)
            .current_dir(self.ws())
            .stdin(Stdio::null())
            .env("OSKA_CACHE_DIR", self.dir.join("cache"))
            .env("OSKA_PACKAGE_CACHE", fixtures().join("cache"))
            .env_remove("OSKA_CACHE")
            .env_remove("OSKA_CACHE_LIMIT");
        set_home(&mut command, &self.dir.join("home"));
        command.env("OSKA_HOME", self.dir.join("home"));
        command.output().expect("oskac should run")
    }

    /// The baseline of the program as it is now, as compact JSON.
    fn baseline(&self) -> String {
        let out = self.oskac(&["check", ".", "--update-baseline=../made.json"]);
        assert!(matches!(code(&out), 0 | 3), "{}", said(&out));
        std::fs::read_to_string(self.dir.join("made.json")).expect("a baseline")
    }

    /// The person signs a policy whose other fields are `fields`, with the
    /// baseline of the program as it is now.
    fn approve(&self, version: u64, fields: &str) {
        let policy = format!(
            "{{\"project\": \"demo\", \"version\": {version}, \"baseline\": {}, {fields}}}\n",
            self.baseline().trim_end()
        );
        self.write("oska-policy.json", &policy);
        let key = self.dir.join("keys").join("key");
        let key = key.to_str().expect("a UTF-8 path");
        let out = self.oskac(&["policy", "sign", "oska-policy.json", "--key", key]);
        assert_eq!(code(&out), 0, "sign: {}", said(&out));
    }

    /// Write a policy with `fields` that `policy sign` refuses, saying
    /// `why`: the gate refuses it too, before any signature.
    fn refused(&self, fields: &str, why: &str) {
        self.write(
            "oska-policy.json",
            &format!("{{\"project\": \"demo\", \"version\": 1, {fields}}}\n"),
        );
        let key = self.dir.join("keys").join("key");
        let key = key.to_str().expect("a UTF-8 path");
        let out = self.oskac(&["policy", "sign", "oska-policy.json", "--key", key]);
        assert_eq!(code(&out), 1, "{}", said(&out));
        assert!(said(&out).contains(why), "{}", said(&out));
        assert_unauthorized(&self.check(), why);
    }

    fn check(&self) -> Output {
        self.oskac(&["check", ".", "--format=json"])
    }
}

/// A project with the program `source` and no policy yet, the key in the
/// Oska home; `None` without `ssh-keygen`.
fn try_project(case: &str, source: &str) -> Option<Project> {
    let dir = Scratch::new("oskac-policy-scope", case);
    for sub in ["ws", "home", "keys"] {
        std::fs::create_dir_all(dir.join(sub)).expect("a directory");
    }
    if !keygen(&dir.join("keys"), "key") {
        return None;
    }
    let project = Project { dir };
    project.write("oska.toml", MANIFEST);
    project.write("src/main.osk", source);
    let lock = std::fs::read_to_string(fixtures().join("app_approved").join("oska.lock"))
        .expect("the fixture lockfile");
    project.write("oska.lock", &lock);
    std::fs::copy(
        project.dir.join("keys").join("key.pub"),
        project.dir.join("home").join("policy.pub"),
    )
    .expect("copy the key");
    Some(project)
}

macro_rules! project {
    ($case:expr, $source:expr) => {
        match try_project($case, $source) {
            Some(project) => project,
            None => return,
        }
    };
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("an exit code")
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_ok(output: &Output) {
    assert_eq!(code(output), 0, "{}", said(output));
}

/// The gate refused: exit 3, `unauthorized`, for a reason that says `why`.
fn assert_unauthorized(output: &Output, why: &str) {
    let said = said(output);
    assert_eq!(code(output), 3, "{said}");
    assert!(said.contains("unauthorized"), "{said}");
    assert!(said.contains(why), "expected `{why}` in {said}");
}

fn widen_approved(p: &Project) {
    p.write(
        "oska.toml",
        &MANIFEST.replace("[\"Net\"]", "[\"Net\", \"Clock\"]"),
    );
}

#[test]
fn work_inside_every_signed_field_is_not_blocked() {
    let p = project!("inside", &ceiling_source("Internal"));
    p.write("kept.txt", "kept\n");
    let grant = p.baseline();
    p.approve(
        1,
        &format!(
            "{SIGNED_APPROVED}, \"grant\": {}, \"ceilings\": {{\"HostConnect\": \"Internal\"}}, \
             \"protected\": [{{\"path\": \"kept.txt\", \"sha256\": \"{KEPT}\"}}]",
            grant.trim_end()
        ),
    );
    assert_ok(&p.check());
    // An approval narrower than the signed one needs no signature.
    p.approve(2, "\"approved\": {\"wire\": [\"Net\", \"Clock\"]}");
    assert_ok(&p.check());
}

/// The SHA-256 of `kept\n`.
const KEPT: &str = "78051faade059d70866df6a3fb83ef348721fd74a87e93ef95c493f87d0d236b";

/// The SHA-256 of `text`, as `oskac` finds it: it is the one the refusal of
/// a wrong digest names.
fn digest_of(p: &Project, path: &str) -> String {
    let wrong = "0".repeat(64);
    p.approve(
        1,
        &format!(
            "{SIGNED_APPROVED}, \"protected\": [{{\"path\": \"{path}\", \"sha256\": \"{wrong}\"}}]"
        ),
    );
    let out = p.check();
    assert_unauthorized(&out, "the file's is");
    let said = said(&out);
    let at = said.find("the file's is `").expect("a digest") + "the file's is `".len();
    said[at..at + 64].to_string()
}

fn protect(p: &Project, version: u64, path: &str, digest: &str) {
    p.approve(
        version,
        &format!(
            "{SIGNED_APPROVED}, \"protected\": [{{\"path\": \"{path}\", \"sha256\": \"{digest}\"}}]"
        ),
    );
}

#[test]
fn editing_approved_without_a_new_signature_is_refused() {
    let p = project!("approved", SOURCE);
    p.approve(1, SIGNED_APPROVED);
    assert_ok(&p.check());
    widen_approved(&p);
    assert_unauthorized(&p.check(), "adds `Clock`");
    // The person signs it.
    p.approve(2, "\"approved\": {\"wire\": [\"Net\", \"Clock\"]}");
    assert_ok(&p.check());
}

#[test]
fn an_agent_that_edits_the_baseline_and_approved_together_fails_the_gate() {
    let p = project!("fixture-agent", SOURCE);
    p.approve(1, SIGNED_APPROVED);
    widen_approved(&p);
    let out = p.oskac(&["check", ".", "--update-baseline=authority.json"]);
    assert_eq!(code(&out), 3, "{}", said(&out));
    let out = p.oskac(&["check", ".", "--baseline=authority.json", "--format=json"]);
    assert_unauthorized(&out, "adds `Clock`");
}

#[test]
fn a_policy_that_signs_no_approved_refuses_every_approved_kind() {
    let p = project!("no-approved", SOURCE);
    p.approve(1, "\"ceilings\": {}");
    assert_unauthorized(&p.check(), "adds `Net`");
}

#[test]
fn a_raised_ceiling_above_the_signed_value_is_refused() {
    let p = project!("ceiling", &ceiling_source("Confidential"));
    // The baseline covers the program; the signed ceiling does not.
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"ceilings\": {{\"HostConnect\": \"Internal\"}}"),
    );
    assert_unauthorized(&p.check(), "above the signed ceiling `Internal`");
}

#[test]
fn a_ceiling_raised_after_signing_is_refused() {
    let p = project!("ceiling-raised", &ceiling_source("Internal"));
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"ceilings\": {{\"HostConnect\": \"Internal\"}}"),
    );
    assert_ok(&p.check());
    p.write("src/main.osk", &ceiling_source("Restricted"));
    assert_unauthorized(&p.check(), "HostConnect<Restricted>");
}

#[test]
fn a_ceiling_in_approved_is_capped_too() {
    let p = project!("ceiling-approved", SOURCE);
    p.write(
        "oska.toml",
        &MANIFEST.replace("[\"Net\"]", "[\"Net\", \"HostConnect<Confidential>\"]"),
    );
    p.approve(
        1,
        "\"approved\": {\"wire\": [\"Net\", \"HostConnect<Confidential>\"]}, \
         \"ceilings\": {\"HostConnect\": \"Public\"}",
    );
    assert_unauthorized(&p.check(), "above the signed ceiling `Public`");
}

#[test]
fn a_program_past_the_signed_grant_is_refused() {
    let p = project!("grant", SOURCE);
    let grant = p.baseline();
    p.write(
        "src/main.osk",
        &SOURCE.replace("(io: Stdout)", "(io: Stdout, clock: Clock)"),
    );
    // The baseline covers the program; the grant does not.
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"grant\": {}", grant.trim_end()),
    );
    assert_unauthorized(&p.check(), "goes past the signed `grant`");
}

#[test]
fn a_grant_file_widened_past_the_signed_grant_is_refused() {
    let p = project!("grant-file", SOURCE);
    let grant = p.baseline();
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"grant\": {}", grant.trim_end()),
    );
    p.write("grant.json", &grant);
    let args = ["check", ".", "--grant=grant.json", "--format=json"];
    assert_ok(&p.oskac(&args));
    assert!(grant.contains("\"Stdout\""), "{grant}");
    p.write(
        "grant.json",
        &grant.replace("\"Stdout\"", "\"Stdout\",\"Net\""),
    );
    assert_unauthorized(&p.oskac(&args), "the grant file grant.json");
}

#[test]
fn an_edited_or_deleted_protected_file_is_refused() {
    let p = project!("protected", SOURCE);
    p.write("tests/kept.txt", "kept\n");
    let digest = digest_of(&p, "tests/kept.txt");
    protect(&p, 2, "tests/kept.txt", &digest);
    assert_ok(&p.check());
    p.write("tests/kept.txt", "weaker\n");
    assert_unauthorized(&p.check(), "tests/kept.txt` changed");
    std::fs::remove_file(p.ws().join("tests/kept.txt")).expect("remove");
    assert_unauthorized(&p.check(), "cannot be read");
}

#[cfg(unix)]
#[test]
fn a_protected_path_that_is_a_symlink_is_refused() {
    use std::os::unix::fs::symlink;
    let p = project!("symlink", SOURCE);
    p.write("kept.txt", "kept\n");
    p.write("dir/kept.txt", "kept\n");
    let digest = digest_of(&p, "kept.txt");
    protect(&p, 2, "kept.txt", &digest);
    assert_ok(&p.check());
    // The same bytes, behind a link.
    std::fs::remove_file(p.ws().join("kept.txt")).expect("remove");
    symlink("dir/kept.txt", p.ws().join("kept.txt")).expect("a link");
    assert_unauthorized(&p.check(), "symlink");
    // And a linked directory on the way.
    symlink("dir", p.ws().join("linked")).expect("a link");
    protect(&p, 3, "linked/kept.txt", &digest);
    assert_unauthorized(&p.check(), "symlink");
}

#[test]
fn a_protected_path_outside_the_package_is_refused() {
    let p = project!("outside", SOURCE);
    std::fs::write(p.dir.join("outside.txt"), "kept\n").expect("write");
    for path in ["../outside.txt", "/etc/hostname"] {
        let digest = "0".repeat(64);
        p.refused(
            &format!("\"protected\": [{{\"path\": \"{path}\", \"sha256\": \"{digest}\"}}]"),
            path,
        );
    }
    // A directory is only found out in the tree.
    protect(&p, 1, "src", &"0".repeat(64));
    assert_unauthorized(&p.check(), "src");
}

#[test]
fn a_field_of_the_wrong_shape_is_refused() {
    let p = project!("shape", SOURCE);
    for (field, fields) in [
        ("approved", "\"approved\": [\"Net\"]"),
        (
            "grant",
            "\"approved\": {\"wire\": [\"Net\"]}, \"grant\": {}",
        ),
        (
            "ceilings",
            "\"approved\": {\"wire\": [\"Net\"]}, \"ceilings\": {\"HostConect\": \"Public\"}",
        ),
        (
            "ceilings",
            "\"approved\": {\"wire\": [\"Net\"]}, \"ceilings\": {\"HostConnect\": \"public\"}",
        ),
        (
            "protected",
            "\"approved\": {\"wire\": [\"Net\"]}, \"protected\": [\"kept.txt\"]",
        ),
    ] {
        p.write(
            "oska-policy.json",
            &format!("{{\"project\": \"demo\", \"version\": 1, {fields}}}"),
        );
        assert_unauthorized(&p.check(), &format!("`{field}`"));
    }
}

#[test]
fn a_misspelled_policy_field_is_refused_at_sign_and_verify() {
    let p = project!("unknown-field", SOURCE);
    p.approve(1, SIGNED_APPROVED);
    let signed = std::fs::read_to_string(p.ws().join("oska-policy.json")).expect("a policy");
    p.write(
        "oska-policy.json",
        &signed.replace("\"approved\"", "\"protect\": [], \"approved\""),
    );
    let key = p.dir.join("keys").join("key");
    let key = key.to_str().expect("a UTF-8 path");
    let out = p.oskac(&["policy", "sign", "oska-policy.json", "--key", key]);
    assert_eq!(code(&out), 1, "{}", said(&out));
    assert!(
        said(&out).contains("unknown field `protect`"),
        "{}",
        said(&out)
    );
    // One signed by other means is refused by the verifier.
    let text = "{\"project\":\"demo\",\"protect\":[],\"version\":2}\n";
    p.write("oska-policy.json", text);
    std::fs::remove_file(p.ws().join("oska-policy.json.sig")).expect("remove");
    let signed = Command::new("ssh-keygen")
        .args(["-q", "-Y", "sign", "-n", "oska-policy", "-f"])
        .arg(shown(Path::new(key)))
        .arg("oska-policy.json")
        .current_dir(p.ws())
        .stdin(Stdio::null())
        .status()
        .expect("ssh-keygen should run");
    assert!(signed.success());
    let out = p.oskac(&["policy", "verify", "oska-policy.json"]);
    assert_eq!(code(&out), 1, "{}", said(&out));
    assert!(
        said(&out).contains("unknown field `protect`"),
        "{}",
        said(&out)
    );
    assert_unauthorized(&p.check(), "unknown field `protect`");
}

#[test]
fn a_protected_path_with_a_backslash_or_colon_is_refused() {
    let p = project!("separators", SOURCE);
    // Real files with the signed bytes: only the name is wrong. Windows
    // cannot make them, and refuses the path before it looks.
    #[cfg(unix)]
    for name in ["a\\b", "a:b"] {
        p.write(name, "kept\n");
    }
    for path in ["a\\\\b", "a:b"] {
        p.refused(
            &format!("\"protected\": [{{\"path\": \"{path}\", \"sha256\": \"{KEPT}\"}}]"),
            "is not a relative path inside the package",
        );
    }
}

#[test]
fn a_null_grant_is_refused() {
    let p = project!("grant-null", SOURCE);
    // `policy sign` refuses it, so it is not signed here.
    p.write(
        "oska-policy.json",
        &format!("{{\"project\": \"demo\", \"version\": 1, {SIGNED_APPROVED}, \"grant\": null}}"),
    );
    assert_unauthorized(&p.check(), "`grant`: expected a JSON object");
}

/// The refusal names each policy field to edit and the exact edit.
#[test]
fn a_refusal_of_the_signed_fields_names_the_edits() {
    let p = project!("golden", &ceiling_source("Internal"));
    p.write("kept.txt", "kept\n");
    let grant = p.baseline();
    let wrong = "0".repeat(64);
    p.approve(
        1,
        &format!(
            "{SIGNED_APPROVED}, \"grant\": {}, \"ceilings\": {{\"HostConnect\": \"Internal\"}}, \
             \"protected\": [{{\"path\": \"kept.txt\", \"sha256\": \"{wrong}\"}}]",
            grant.trim_end()
        ),
    );
    widen_approved(&p);
    p.write("src/main.osk", &ceiling_source("Confidential"));
    let out = p.oskac(&["check", ".", "--policy=oska-policy.json", "--format=json"]);
    let shown = format!(
        "exit: {}\n--- stdout\n{}--- stderr\n{}",
        code(&out),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .replace(env!("CARGO_PKG_VERSION"), "<version>");
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/policy_scope/refused.json.txt");
    assert_golden_file(&golden, &shown);
}

/// Every command that runs the program or writes an executable of it, with
/// `extra` flags on `run`, refuses it for `why`, and writes nothing.
fn assert_no_command_passes(p: &Project, extra: &[&str], why: &str) {
    let key = p.dir.join("keys").join("key");
    let key = key.to_str().expect("a UTF-8 path");
    let mut run = vec!["run", "."];
    run.extend_from_slice(extra);
    let mut interpreted = run.clone();
    interpreted.push("--interpret");
    for args in [
        &run[..],
        &interpreted,
        &["build", ".", "-o", "out"],
        &["build", ".", "--target", "all", "-o", "dist"],
        &[
            "release",
            ".",
            "--version",
            "1.0.0",
            "--key",
            key,
            "-o",
            "dist",
        ],
        &["profile", ".", "--main"],
    ] {
        // `profile` takes no grant.
        if args[0] == "profile" && !extra.is_empty() {
            continue;
        }
        assert_unauthorized(&p.oskac(args), why);
        assert!(!p.ws().join("out").exists(), "{args:?}");
        assert!(!p.ws().join("dist").exists(), "{args:?}");
    }
    assert_unauthorized(&p.oskac(&["test", ".", "--integration"]), "--integration");
}

#[test]
fn run_build_and_release_refuse_an_unsigned_approved_kind() {
    let p = project!("gated-approved", SOURCE);
    p.approve(1, SIGNED_APPROVED);
    assert_ok(&p.oskac(&["run", "."]));
    assert_ok(&p.oskac(&["build", ".", "-o", "../built"]));
    widen_approved(&p);
    assert_no_command_passes(&p, &[], "adds `Clock`");
}

#[test]
fn run_build_and_release_refuse_a_program_past_the_signed_grant() {
    let p = project!("gated-grant", SOURCE);
    let grant = p.baseline();
    p.write(
        "src/main.osk",
        &SOURCE.replace("(io: Stdout)", "(io: Stdout, clock: Clock)"),
    );
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"grant\": {}", grant.trim_end()),
    );
    assert_no_command_passes(&p, &[], "goes past the signed `grant`");
}

#[test]
fn a_run_with_a_grant_file_past_the_signed_grant_is_refused() {
    let p = project!("gated-grant-file", SOURCE);
    let grant = p.baseline();
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"grant\": {}", grant.trim_end()),
    );
    p.write("grant.json", &grant);
    assert_ok(&p.oskac(&["run", ".", "--grant=grant.json"]));
    p.write(
        "grant.json",
        &grant.replace("\"Stdout\"", "\"Stdout\",\"Net\""),
    );
    assert_unauthorized(
        &p.oskac(&["run", ".", "--grant=grant.json"]),
        "the grant file grant.json",
    );
}

#[test]
fn run_build_and_release_refuse_a_raised_ceiling() {
    let p = project!("gated-ceiling", &ceiling_source("Confidential"));
    p.approve(
        1,
        &format!("{SIGNED_APPROVED}, \"ceilings\": {{\"HostConnect\": \"Internal\"}}"),
    );
    assert_no_command_passes(&p, &[], "above the signed ceiling `Internal`");
}

#[test]
fn run_build_and_release_refuse_a_changed_protected_file() {
    let p = project!("gated-protected", SOURCE);
    p.write("kept.txt", "kept\n");
    protect(&p, 1, "kept.txt", KEPT);
    assert_ok(&p.oskac(&["run", "."]));
    p.write("kept.txt", "weaker\n");
    assert_no_command_passes(&p, &[], "kept.txt` changed");
}
