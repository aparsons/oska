// SPDX-License-Identifier: Apache-2.0
//! `oskac policy sign` and `oskac policy verify` (spec #1307, ticket #1310,
//! ADR 0078): a person signs a canonical authority policy file with an SSH
//! Ed25519 key, and the verifier in `oskac` checks it against a public key
//! kept outside the workspace. Attack tests: a changed byte, an older signed
//! version, a missing or wrong key, a private key given to the verifier.
//!
//! The signer is the person's own `ssh-keygen`, as `oskac release` uses it;
//! the verifier is `std.sshsig` run by `oskac`, never `ssh-keygen`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::golden::assert_golden_file;
use common::portable::{set_home, Scratch};

const POLICY: &str = "{\n  \"project\": \"demo\",\n  \"version\": 1,\n  \"approved\": {\"std.http\": [\"Net\"]},\n  \"protected\": [\"authority.json\", \"oska.toml\"]\n}\n";

fn golden(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/policy_sign")
        .join(name)
}

/// A new directory for `case` with a policy, a home for the verifier's
/// state, and two ed25519 keys without a passphrase: `key` and `other`
/// (each with its `.pub`).
fn try_workspace(case: &str, policy: &str) -> Option<Scratch> {
    let dir = Scratch::new("oskac-policy", case);
    std::fs::write(dir.join("policy.json"), policy).expect("should write the policy");
    std::fs::create_dir_all(dir.join("home")).expect("a home");
    for name in ["key", "other"] {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "policy-test", "-f"])
            .arg(name)
            .current_dir(&dir)
            .stdin(Stdio::null())
            .output();
        match made {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: `ssh-keygen` is not installed, and these tests need it");
                return None;
            }
            made => {
                let made = made.expect("ssh-keygen should run");
                assert!(made.status.success(), "ssh-keygen: {made:?}");
            }
        }
    }
    Some(dir)
}

/// The workspace, or the end of the test when `ssh-keygen` is missing.
macro_rules! workspace {
    ($($arg:tt)*) => {
        match try_workspace($($arg)*) {
            Some(dir) => dir,
            None => return,
        }
    };
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .env("OSKA_HOME", dir.join("home"));
    set_home(&mut command, &dir.join("home"));
    command.output().expect("oskac should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("an exit code")
}

fn sign(dir: &Path) {
    let signed = oskac(dir, &["policy", "sign", "policy.json", "--key", "key"]);
    assert_eq!(code(&signed), 0, "sign: {}", text(&signed.stderr));
}

fn verify(dir: &Path) -> Output {
    oskac(
        dir,
        &["policy", "verify", "policy.json", "--policy-key", "key.pub"],
    )
}

#[test]
fn a_signed_policy_verifies_against_its_public_key() {
    let dir = workspace!("verifies", POLICY);
    sign(&dir);
    assert!(dir.join("policy.json.sig").is_file());
    let out = verify(&dir);
    assert_eq!(code(&out), 0, "verify: {}", text(&out.stderr));
    let said = text(&out.stdout);
    assert!(said.contains("version 1"), "{said}");
    assert!(said.contains("SHA256:"), "the key's fingerprint: {said}");
}

#[test]
fn the_key_is_read_from_the_oska_home_when_no_flag_names_one() {
    let dir = workspace!("home-key", POLICY);
    sign(&dir);
    std::fs::copy(dir.join("key.pub"), dir.join("home/policy.pub")).expect("copy the key");
    let out = oskac(&dir, &["policy", "verify", "policy.json"]);
    assert_eq!(code(&out), 0, "verify: {}", text(&out.stderr));
}

#[test]
fn a_changed_byte_makes_the_policy_fail() {
    let dir = workspace!("tamper", POLICY);
    sign(&dir);
    // An agent widens the policy by one word.
    let widened = POLICY.replace("Net", "Fs");
    assert_ne!(widened, POLICY);
    std::fs::write(dir.join("policy.json"), widened).expect("should write");
    let out = verify(&dir);
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("does not verify"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_changed_signature_makes_the_policy_fail() {
    let dir = workspace!("tamper-sig", POLICY);
    sign(&dir);
    let sig = std::fs::read_to_string(dir.join("policy.json.sig")).expect("the signature");
    // Break the base64 in the middle of the armor, keeping its shape.
    let mut lines: Vec<String> = sig.lines().map(str::to_string).collect();
    let middle = lines.len() / 2;
    let flipped = if lines[middle].starts_with('A') {
        'B'
    } else {
        'A'
    };
    lines[middle].replace_range(0..1, &flipped.to_string());
    std::fs::write(dir.join("policy.json.sig"), lines.join("\n") + "\n").expect("write");
    let out = verify(&dir);
    assert_eq!(code(&out), 1, "{}", text(&out.stdout));
}

#[test]
fn a_reformatted_policy_has_the_same_canonical_form_and_still_verifies() {
    let dir = workspace!("canonical", POLICY);
    sign(&dir);
    // Another editor, another platform: CRLF line ends, other indentation,
    // other key order.
    let reformatted = "{\r\n\t\"protected\": [\"authority.json\", \"oska.toml\"],\r\n\t\"approved\": {\"std.http\": [\"Net\"]},\r\n\t\"version\": 1,\r\n\t\"project\": \"demo\"\r\n}\r\n";
    std::fs::write(dir.join("policy.json"), reformatted).expect("should write");
    let out = verify(&dir);
    assert_eq!(code(&out), 0, "verify: {}", text(&out.stderr));
}

#[test]
fn the_canonical_form_is_one_golden_text_on_every_platform() {
    let dir = workspace!("golden", POLICY);
    let crlf = POLICY.replace('\n', "\r\n");
    std::fs::write(dir.join("crlf.json"), crlf).expect("should write");
    let plain = oskac(&dir, &["policy", "canonical", "policy.json"]);
    let crlf = oskac(&dir, &["policy", "canonical", "crlf.json"]);
    assert_eq!(code(&plain), 0, "{}", text(&plain.stderr));
    assert_eq!(plain.stdout, crlf.stdout, "line ends are not part of it");
    assert_golden_file(&golden("canonical.txt"), &text(&plain.stdout));
}

#[test]
fn a_signed_policy_with_a_lower_version_than_the_last_accepted_is_refused() {
    let dir = workspace!(
        "rollback",
        &POLICY.replace("\"version\": 1", "\"version\": 2"),
    );
    sign(&dir);
    assert_eq!(code(&verify(&dir)), 0, "version 2 is accepted");
    // The agent puts back an older policy that was signed, once, by the person.
    std::fs::write(dir.join("policy.json"), POLICY).expect("should write");
    sign(&dir);
    let out = verify(&dir);
    assert_eq!(code(&out), 1);
    let said = text(&out.stderr);
    assert!(
        said.contains("version 1") && said.contains("last accepted version 2"),
        "{said}"
    );
    // The same version again, and a higher one, are accepted.
    std::fs::write(
        dir.join("policy.json"),
        POLICY.replace("\"version\": 1", "\"version\": 2"),
    )
    .expect("should write");
    sign(&dir);
    assert_eq!(code(&verify(&dir)), 0, "the same version");
    std::fs::write(
        dir.join("policy.json"),
        POLICY.replace("\"version\": 1", "\"version\": 3"),
    )
    .expect("should write");
    sign(&dir);
    assert_eq!(code(&verify(&dir)), 0, "a higher version");
}

#[test]
fn an_old_signed_policy_copied_to_another_path_is_refused_after_a_newer_one() {
    let dir = workspace!(
        "rollback-copy",
        &POLICY.replace("\"version\": 1", "\"version\": 2"),
    );
    // The person signed version 1 once; the agent kept a copy of it.
    let old = POLICY;
    std::fs::write(dir.join("old.json"), old).expect("should write");
    let signed = oskac(&dir, &["policy", "sign", "old.json", "--key", "key"]);
    assert_eq!(code(&signed), 0, "sign: {}", text(&signed.stderr));
    sign(&dir);
    assert_eq!(code(&verify(&dir)), 0, "version 2 is accepted");
    std::fs::create_dir_all(dir.join("elsewhere")).expect("a directory");
    std::fs::copy(dir.join("old.json"), dir.join("elsewhere/p.json")).expect("copy");
    std::fs::copy(dir.join("old.json.sig"), dir.join("elsewhere/p.json.sig")).expect("copy");
    let out = oskac(
        &dir,
        &[
            "policy",
            "verify",
            "elsewhere/p.json",
            "--policy-key",
            "key.pub",
        ],
    );
    assert_eq!(code(&out), 1, "{}", text(&out.stderr));
    let said = text(&out.stderr);
    assert!(said.contains("last accepted version 2"), "{said}");
}

#[test]
fn signing_over_an_existing_signature_leaves_no_temporary_file() {
    let dir = workspace!("resign", POLICY);
    sign(&dir);
    sign(&dir);
    assert_eq!(code(&verify(&dir)), 0);
    let stray: Vec<_> = std::fs::read_dir(&dir)
        .expect("read the directory")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp"))
        .collect();
    assert!(stray.is_empty(), "{stray:?}");
}

#[test]
fn a_missing_public_key_is_a_clear_error() {
    let dir = workspace!("no-key", POLICY);
    sign(&dir);
    // No flag and nothing in the Oska home.
    let out = oskac(&dir, &["policy", "verify", "policy.json"]);
    assert_eq!(code(&out), 1);
    let said = text(&out.stderr);
    assert!(
        said.contains("policy.pub") && said.contains("--policy-key"),
        "{said}"
    );
    // A flag that names no file.
    let out = oskac(
        &dir,
        &[
            "policy",
            "verify",
            "policy.json",
            "--policy-key",
            "nowhere.pub",
        ],
    );
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("nowhere.pub"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_wrong_public_key_is_a_clear_error() {
    let dir = workspace!("wrong-key", POLICY);
    sign(&dir);
    let out = oskac(
        &dir,
        &[
            "policy",
            "verify",
            "policy.json",
            "--policy-key",
            "other.pub",
        ],
    );
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("signed with a different key"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn the_verifier_never_reads_a_private_key() {
    let dir = workspace!("private", POLICY);
    sign(&dir);
    let out = oskac(
        &dir,
        &["policy", "verify", "policy.json", "--policy-key", "key"],
    );
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("private key"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn signing_needs_a_private_key_and_names_what_is_wrong() {
    let dir = workspace!("sign-errors", POLICY);
    // No --key is a usage error.
    let out = oskac(&dir, &["policy", "sign", "policy.json"]);
    assert_eq!(code(&out), 2);
    // A key that is not there.
    let out = oskac(&dir, &["policy", "sign", "policy.json", "--key", "nowhere"]);
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("nowhere"),
        "{}",
        text(&out.stderr)
    );
    // A public key is not a signing key.
    let out = oskac(&dir, &["policy", "sign", "policy.json", "--key", "key.pub"]);
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("not a private key"),
        "{}",
        text(&out.stderr)
    );
    assert!(!dir.join("policy.json.sig").exists(), "nothing is written");
}

#[test]
fn an_unsigned_policy_is_a_clear_error() {
    let dir = workspace!("unsigned", POLICY);
    let out = verify(&dir);
    assert_eq!(code(&out), 1);
    assert!(
        text(&out.stderr).contains("policy.json.sig"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_policy_that_is_not_in_the_canonical_subset_is_refused() {
    for (case, policy, why) in [
        ("no-version", "{\"approved\": []}", "version"),
        ("negative", "{\"version\": -1}", "version"),
        ("fractional", "{\"version\": 1.5}", "version"),
        ("not-an-object", "[1]", "object"),
        (
            "repeated-key",
            "{\"version\": 1, \"version\": 2}",
            "repeated",
        ),
        ("not-json", "version = 1", "JSON"),
        (
            "float-inside",
            "{\"version\": 1, \"x\": 0.5}",
            "whole number",
        ),
    ] {
        let dir = workspace!(case, policy);
        let out = oskac(&dir, &["policy", "sign", "policy.json", "--key", "key"]);
        assert_eq!(code(&out), 1, "{case}");
        assert!(
            text(&out.stderr).contains(why),
            "{case}: {}",
            text(&out.stderr)
        );
        assert!(
            !dir.join("policy.json.sig").exists(),
            "{case}: nothing is written"
        );
    }
}

#[test]
fn the_json_report_names_the_refusal() {
    let dir = workspace!("json", POLICY);
    sign(&dir);
    std::fs::write(dir.join("policy.json"), POLICY.replace("Net", "Fs")).expect("write");
    let out = oskac(
        &dir,
        &[
            "policy",
            "verify",
            "policy.json",
            "--policy-key",
            "key.pub",
            "--format=json",
        ],
    );
    assert_eq!(code(&out), 1);
    let said = text(&out.stdout);
    assert!(
        said.starts_with("{\"ok\":false,\"error\":\"bad_signature\""),
        "{said}"
    );
}
