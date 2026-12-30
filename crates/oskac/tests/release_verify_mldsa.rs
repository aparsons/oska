// SPDX-License-Identifier: Apache-2.0
//! Release signatures with ML-DSA-65 (ticket #1372, ADR 0061): a release is
//! signed twice, `SHA256SUMS.sig` (Ed25519) and `SHA256SUMS.mldsa.sig`
//! (ML-DSA-65), the Oska verifier checks both, and from v0.8.2 on a release
//! without the second is refused. The programs are the real ones in
//! `scripts/release` (`mldsa-keygen.osk`, `mldsa-sign.osk`, `verify.osk`),
//! built natively; the verifier is built with throwaway keys by
//! `build-verifier.sh`, as the release dry run builds it.
//!
//! The scripts are bash and the Ed25519 half needs `ssh-keygen`, so this
//! runs where they do.
#![cfg(unix)]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

mod common;

use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const OSKAC: &str = env!("CARGO_BIN_EXE_oskac");
const BINARY: &str = "oska test binary\n";

/// A file of `scripts/release`. Each is written out as a literal, so that
/// `scripts/check.sh` knows these files are inputs of this test.
fn script(name: &str) -> PathBuf {
    match name {
        "mldsa-keygen.osk" => {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release/mldsa-keygen.osk")
        }
        "mldsa-sign.osk" => {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release/mldsa-sign.osk")
        }
        "verify.osk" => {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release/verify.osk")
        }
        "build-verifier.sh" => {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release/build-verifier.sh")
        }
        other => panic!("{other} is not a script this test reads"),
    }
}

fn run(command: &mut Command) -> (bool, String) {
    let output = command.output().expect("a command runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output.status.success(), text)
}

fn build(source: &str, out: &Path) {
    let (ok, text) = run(Command::new(OSKAC)
        .args(["build"])
        .arg(script(source))
        .arg("-o")
        .arg(out));
    assert!(ok, "building {source}: {text}");
}

/// An ML-DSA-65 key: its public line and its seed.
struct MlDsaKey {
    public: String,
    seed: String,
}

struct Tools {
    /// The directory of the programs and keys; the last test removes it.
    dir: PathBuf,
    signer: PathBuf,
    verifier: PathBuf,
    ssh_key: PathBuf,
    mldsa: MlDsaKey,
    other: MlDsaKey,
}

fn make_key(keygen: &Path) -> MlDsaKey {
    let (ok, text) = run(&mut Command::new(keygen));
    assert!(ok, "mldsa-keygen: {text}");
    let mut lines = text.lines();
    let public = lines.next().expect("a public line").to_string();
    let seed = lines.next().expect("a seed line").to_string();
    assert!(public.starts_with("oska-mldsa65 ") && public.ends_with(" oska-release"));
    assert_eq!(seed.len(), 64, "{seed}");
    MlDsaKey { public, seed }
}

/// Dropped at the end of every test; the last one removes the tools, so the
/// temp-leak check finds nothing behind.
struct Last;

const TESTS: usize = 9;

impl Drop for Last {
    fn drop(&mut self) {
        static LEFT: AtomicUsize = AtomicUsize::new(TESTS);
        if LEFT.fetch_sub(1, Ordering::SeqCst) == 1 {
            if let Some(tools) = tools_if_built() {
                let _ = std::fs::remove_dir_all(&tools.dir);
            }
        }
    }
}

static TOOLS: OnceLock<Tools> = OnceLock::new();

fn tools_if_built() -> Option<&'static Tools> {
    TOOLS.get()
}

/// The programs, built once for the file.
fn tools() -> &'static Tools {
    TOOLS.get_or_init(|| {
        let scratch = Scratch::new("oska-release-mldsa", "tools");
        let dir = scratch.to_path_buf();
        // A static is never dropped: `Last` removes the directory instead.
        std::mem::forget(scratch);
        let keygen = dir.join("mldsa-keygen");
        let signer = dir.join("mldsa-sign");
        build("mldsa-keygen.osk", &keygen);
        build("mldsa-sign.osk", &signer);
        let mldsa = make_key(&keygen);
        let other = make_key(&keygen);
        assert_ne!(mldsa.public, other.public);
        let ssh_key = dir.join("ed25519");
        let (ok, text) = run(Command::new("ssh-keygen")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                "oska-release-test",
                "-f",
            ])
            .arg(&ssh_key));
        assert!(ok, "ssh-keygen: {text}");
        std::fs::write(dir.join("mldsa.pub"), format!("{}\n", mldsa.public)).expect("a key file");
        let verifier = dir.join("verify-release");
        let (ok, text) = run(Command::new("bash")
            .arg(script("build-verifier.sh"))
            .arg(OSKAC)
            .arg(dir.join("ed25519.pub"))
            .arg(&verifier)
            .arg(dir.join("mldsa.pub")));
        assert!(ok, "build-verifier.sh: {text}");
        Tools {
            dir,
            signer,
            verifier,
            ssh_key,
            mldsa,
            other,
        }
    })
}

/// A release directory named `tag` with one listed file, signed with
/// Ed25519; its parent is returned with it.
fn release(tag: &str) -> (Scratch, PathBuf) {
    let tools = tools();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let parent = Scratch::new(
        "oska-release-mldsa",
        &format!("{tag}-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
    );
    let dir = parent.join(tag);
    std::fs::create_dir_all(&dir).expect("a release directory");
    std::fs::write(dir.join("oskac-linux-x86_64"), BINARY).expect("a file");
    std::fs::write(
        dir.join("SHA256SUMS"),
        format!("# oska-release {tag}\n{}  oskac-linux-x86_64\n", digest()),
    )
    .expect("sums");
    let (ok, text) = run(Command::new("ssh-keygen")
        .args(["-q", "-Y", "sign", "-n", "oska-release", "-f"])
        .arg(&tools.ssh_key)
        .arg(dir.join("SHA256SUMS")));
    assert!(ok, "ssh-keygen sign: {text}");
    (parent, dir)
}

fn digest() -> String {
    let (ok, text) = run(Command::new("bash").args([
        "-c",
        "printf 'oska test binary\\n' | (sha256sum 2>/dev/null || shasum -a 256) | cut -c1-64",
    ]));
    assert!(ok, "{text}");
    text.trim().to_string()
}

/// `mldsa-sign` with the seed on standard input.
fn sign(parent: &Path, tag: &str, key: &MlDsaKey, public: &str) -> (bool, String) {
    let tools = tools();
    // The signer takes paths relative to its working directory.
    let public_file = "signing.pub";
    std::fs::write(parent.join(public_file), format!("{public}\n")).expect("a key file");
    let mut child = Command::new(&tools.signer)
        .arg(tag)
        .arg(public_file)
        .current_dir(parent)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("mldsa-sign starts");
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().expect("a stdin");
        stdin
            .write_all(format!("{}\n", key.seed).as_bytes())
            .expect("a seed");
    }
    let output = child.wait_with_output().expect("mldsa-sign ends");
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output.status.success(), text)
}

fn verify(parent: &Path, tag: &str) -> (bool, String) {
    run(Command::new(&tools().verifier).arg(tag).current_dir(parent))
}

fn sign_ok(parent: &Path, tag: &str) {
    let tools = tools();
    let (ok, text) = sign(parent, tag, &tools.mldsa, &tools.mldsa.public);
    assert!(ok, "mldsa-sign: {text}");
}

#[test]
fn a_release_signed_with_both_keys_verifies_and_says_so() {
    let _last = Last;
    let (parent, _) = release("v0.8.2");
    sign_ok(&parent, "v0.8.2");
    let (ok, text) = verify(&parent, "v0.8.2");
    assert!(ok, "{text}");
    assert!(
        text.contains("signature: ok, namespace oska-release"),
        "{text}"
    );
    assert!(
        text.contains("ML-DSA-65 signature: ok, namespace oska-release"),
        "{text}"
    );
}

#[test]
fn a_tampered_ml_dsa_signature_is_refused() {
    let _last = Last;
    let (parent, dir) = release("v0.8.2");
    sign_ok(&parent, "v0.8.2");
    let file = dir.join("SHA256SUMS.mldsa.sig");
    let text = std::fs::read_to_string(&file).expect("a signature");
    let at = text.find("signature: ").expect("a signature line") + 11;
    let flipped = if &text[at..=at] == "0" { "1" } else { "0" };
    std::fs::write(
        &file,
        format!("{}{flipped}{}", &text[..at], &text[at + 1..]),
    )
    .expect("write");
    let (ok, text) = verify(&parent, "v0.8.2");
    assert!(!ok && text.contains("bad_signature"), "{text}");
}

#[test]
fn a_signature_by_another_ml_dsa_key_is_refused() {
    let _last = Last;
    let tools = tools();
    let (parent, _) = release("v0.8.2");
    let (ok, text) = sign(&parent, "v0.8.2", &tools.other, &tools.other.public);
    assert!(ok, "{text}");
    let (ok, text) = verify(&parent, "v0.8.2");
    assert!(!ok && text.contains("bad_signature"), "{text}");
}

#[test]
fn the_signer_refuses_a_seed_that_is_not_the_published_key() {
    let _last = Last;
    let tools = tools();
    let (parent, dir) = release("v0.8.2");
    let (ok, text) = sign(&parent, "v0.8.2", &tools.other, &tools.mldsa.public);
    assert!(
        !ok && text.contains("not the one in the public key file"),
        "{text}"
    );
    assert!(!dir.join("SHA256SUMS.mldsa.sig").exists());
}

#[test]
fn a_release_changed_after_signing_is_refused() {
    let _last = Last;
    let (parent, dir) = release("v0.8.2");
    sign_ok(&parent, "v0.8.2");
    // The list changes: the Ed25519 signature no longer covers it.
    let sums = dir.join("SHA256SUMS");
    let text = std::fs::read_to_string(&sums).expect("sums");
    std::fs::write(
        &sums,
        text.replace("oskac-linux-x86_64", "oskac-linux-x86_65"),
    )
    .expect("write");
    let (ok, text) = verify(&parent, "v0.8.2");
    assert!(!ok && text.contains("bad_signature"), "{text}");
    // A file changes: the digest in the signed list no longer matches.
    let (parent, dir) = release("v0.8.2");
    sign_ok(&parent, "v0.8.2");
    std::fs::write(dir.join("oskac-linux-x86_64"), "changed\n").expect("write");
    let (ok, text) = verify(&parent, "v0.8.2");
    assert!(!ok && text.contains("checksum_mismatch"), "{text}");
}

#[test]
fn the_signature_is_bound_to_its_namespace() {
    let _last = Last;
    let (parent, dir) = release("v0.8.2");
    sign_ok(&parent, "v0.8.2");
    let file = dir.join("SHA256SUMS.mldsa.sig");
    let text = std::fs::read_to_string(&file).expect("a signature");
    std::fs::write(
        &file,
        text.replace("namespace: oska-release", "namespace: oska-index"),
    )
    .expect("write");
    let (ok, text) = verify(&parent, "v0.8.2");
    assert!(!ok && text.contains("bad_signature"), "{text}");
}

#[test]
fn an_ed25519_only_release_verifies_in_the_window_and_not_after_it() {
    let _last = Last;
    for tag in ["v0.7.0", "v0.8.0", "v0.8.1", "v0.8.2-rc.1x"] {
        let (parent, _) = release(tag);
        let (ok, text) = verify(&parent, tag);
        if tag == "v0.8.2-rc.1x" {
            assert!(
                !ok && text.contains("must carry SHA256SUMS.mldsa.sig"),
                "{tag}: {text}"
            );
        } else {
            assert!(ok, "{tag}: {text}");
            assert!(text.contains("ML-DSA-65 signature: none"), "{tag}: {text}");
        }
    }
    for tag in ["v0.8.2", "v0.9.0", "v1.0.0", "v0.8.10"] {
        let (parent, _) = release(tag);
        let (ok, text) = verify(&parent, tag);
        assert!(
            !ok && text.contains("must carry SHA256SUMS.mldsa.sig"),
            "{tag}: {text}"
        );
    }
}

#[test]
fn a_release_inside_the_window_that_has_a_bad_ml_dsa_signature_is_still_refused() {
    let _last = Last;
    let tools = tools();
    let (parent, _) = release("v0.8.0");
    let (ok, text) = sign(&parent, "v0.8.0", &tools.other, &tools.other.public);
    assert!(ok, "{text}");
    let (ok, text) = verify(&parent, "v0.8.0");
    assert!(!ok && text.contains("bad_signature"), "{text}");
}

#[test]
fn the_pinned_ml_dsa_key_is_the_one_the_site_publishes() {
    let _last = Last;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let site = std::fs::read_to_string(root.join("site/oska-release-mldsa.pub")).expect("a key");
    let source = std::fs::read_to_string(script("verify.osk")).expect("verify.osk");
    assert!(source.contains(&format!("\"{}\"", site.trim())));
}
