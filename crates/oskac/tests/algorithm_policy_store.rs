// SPDX-License-Identifier: Apache-2.0
//! The algorithm policy and `std.store`'s checkpoint keys (ticket #1372): a
//! program reaches the signature algorithm of the checkpoint capability it
//! makes and no other, so a `cnsa-2.0` program can keep a store signed with
//! ML-DSA-87.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
use common::portable::Scratch;
use std::path::Path;
use std::process::{Command, Output};

/// A program that opens a store under the capability that `make` builds from
/// `read`, `dir` and the 32-byte `seed`.
fn program(make: &str) -> String {
    format!(
        r#"use std.ed25519
use std.json
use std.mldsa
use std.store

fn to_value(n: Int) -> json.Value {{
    json.Value.Number(json.Number.from_int(n))
}}

fn from_value(v: json.Value) -> Option<Int> {{
    Some(1)
}}

fn open(read: DirRead, dir: DirWrite, cp: store.CheckpointCapability) -> String {{
    let key = Secret.new("store key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Int>| {{ "open" }})
    match r {{
        Ok(text) => text
        Err(_) => "refused"
    }}
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let cp_read = fs.read_only().restrict_to("/cp")
    let cp_dir = fs.write_only().restrict_to("/cp")
    let seed: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
{make}
}}
"#
    )
}

fn ml_dsa(set: &str, constructor: &str) -> String {
    program(&format!(
        r#"    match seed {{
        Ok(s) => match mldsa.keygen_{set}(s) {{
            Ok(pair) => io.println(open(read, dir, store.CheckpointCapability.{constructor}(cp_read, cp_dir, pair)))
            Err(_) => io.println("no key")
        }}
        Err(_) => io.println("no seed")
    }}"#
    ))
}

fn ed25519() -> String {
    program(
        r#"    match ed25519.SigningKey.from_seed(Secret.new(Bytes.zeroed(32))) {
        Some(k) => io.println(open(read, dir, store.CheckpointCapability.new(cp_read, cp_dir, k)))
        None => io.println("no key")
    }"#,
    )
}

fn package(name: &str, policy: &str, main: &str) -> Scratch {
    let dir = Scratch::new("oska-policy-store", name);
    std::fs::create_dir_all(dir.join("src")).expect("a directory");
    let manifest = format!(
        "[package]\nname = \"policy_store\"\nversion = \"0.1.0\"\n\n[crypto]\npolicy = \"{policy}\"\n"
    );
    std::fs::write(dir.join("oska.toml"), manifest).expect("a manifest");
    std::fs::write(dir.join("src/main.osk"), main).expect("a program");
    dir
}

fn oskac(dir: &Path, args: &[&str]) -> (bool, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

fn check(dir: &Path) -> (bool, String) {
    oskac(dir, &["check", "--no-cache", "--today", "2026-12-31"])
}

#[test]
fn a_cnsa_program_keeps_a_store_signed_with_ml_dsa_87() {
    let dir = package("cnsa-87", "cnsa-2.0", &ml_dsa("87", "new_mldsa87"));
    let (ok, text) = check(&dir);
    assert!(ok, "{text}");
    assert!(!text.contains("E0458"), "{text}");
}

#[test]
fn a_cnsa_program_is_refused_an_ml_dsa_65_store() {
    let dir = package("cnsa-65", "cnsa-2.0", &ml_dsa("65", "new_mldsa"));
    let (ok, text) = check(&dir);
    assert!(!ok, "{text}");
    assert!(
        text.contains("ML-DSA-65") && text.contains("E0458"),
        "{text}"
    );
}

#[test]
fn a_store_reaches_only_the_algorithm_of_its_checkpoint_key() {
    for (name, main, reached, others) in [
        (
            "report-87",
            ml_dsa("87", "new_mldsa87"),
            "ML-DSA-87",
            ["ML-DSA-65", "Ed25519"],
        ),
        (
            "report-65",
            ml_dsa("65", "new_mldsa"),
            "ML-DSA-65",
            ["ML-DSA-87", "Ed25519"],
        ),
        (
            "report-ed",
            ed25519(),
            "Ed25519",
            ["ML-DSA-65", "ML-DSA-87"],
        ),
    ] {
        let dir = package(name, "default", &main);
        let (ok, text) = oskac(&dir, &["crypto", "--today", "2026-12-31"]);
        assert!(ok, "{text}");
        assert!(text.contains(reached), "{name}: {text}");
        for other in others {
            assert!(!text.contains(other), "{name} {other}: {text}");
        }
    }
}
