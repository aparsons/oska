// SPDX-License-Identifier: Apache-2.0
//! FIPS mode (ticket #1374): `oskac check --fips`, or `[crypto] fips = true`,
//! refuses X25519 used alone (`E0460`) and passes the hybrid X25519MLKEM768
//! and ML-KEM-768 and -1024. Oska is not FIPS 140-3 validated, and the
//! error says so.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::PathBuf;
use std::process::{Command, Output};

const X25519_ALONE: &str = r#"use std.x25519

fn main(io: Stdout, env: Env) -> Result<(), IoError> {
    let secret = env.secret("KEY").to_bytes()
    match x25519.public_key(secret) {
        Some(_) => io.println("ok")
        None => io.println("no")
    }
}
"#;

const HYBRID: &str = r#"use std.hybrid

fn main(io: Stdout, env: Env) -> Result<(), IoError> {
    let random = env.secret("KEY").to_bytes()
    match hybrid.client_keygen(random) {
        Ok(_) => io.println("ok")
        Err(_) => io.println("no")
    }
}
"#;

const ML_KEM: &str = r#"use std.mlkem

fn main(io: Stdout) -> Result<(), IoError> {
    let d: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    let z: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    match d {
        Ok(dd) => match z {
            Ok(zz) => match mlkem.keygen_SET(dd, zz) {
                Ok(_) => io.println("ok")
                Err(_) => io.println("err")
            }
            Err(_) => io.println("z")
        }
        Err(_) => io.println("d")
    }
}
"#;

const TLS: &str = include_str!("fixtures/crypto/tls_mldsa.osk");

fn package(name: &str, crypto: &str, main: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("oska-fips-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("a directory");
    let manifest = format!("[package]\nname = \"fips_test\"\nversion = \"0.1.0\"\n\n{crypto}\n");
    std::fs::write(dir.join("oska.toml"), manifest).expect("a manifest");
    std::fs::write(dir.join("src/main.osk"), main).expect("a program");
    dir
}

fn check(dir: &PathBuf, extra: &[&str]) -> (Option<i32>, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "--no-cache", "--today", "2026-12-28"])
        .args(extra)
        .current_dir(dir)
        .output()
        .expect("oskac runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), text)
}

#[test]
fn x25519_alone_is_refused_in_fips_mode_and_allowed_outside_it() {
    let dir = package("x25519", "", X25519_ALONE);
    let (code, text) = check(&dir, &[]);
    assert_eq!(code, Some(0), "{text}");
    let (code, text) = check(&dir, &["--fips"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("E0460"), "{text}");
    assert!(text.contains("X25519"), "{text}");
    assert!(text.contains("not FIPS 140-3 validated"), "{text}");
}

#[test]
fn the_manifest_turns_fips_mode_on() {
    let dir = package("manifest", "[crypto]\nfips = true", X25519_ALONE);
    let (code, text) = check(&dir, &[]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("E0460"), "{text}");
}

#[test]
fn the_hybrid_and_ml_kem_pass_in_fips_mode() {
    let dir = package("hybrid", "", HYBRID);
    let (code, text) = check(&dir, &["--fips"]);
    assert_eq!(code, Some(0), "{text}");
    for set in ["768", "1024"] {
        let dir = package(&format!("kem{set}"), "", &ML_KEM.replace("SET", set));
        let (code, text) = check(&dir, &["--fips"]);
        assert_eq!(code, Some(0), "ML-KEM-{set}: {text}");
    }
}

#[test]
fn tls_passes_with_the_hybrid_on_and_is_refused_with_it_off() {
    let dir = package("tls", "", TLS);
    let (code, text) = check(&dir, &["--fips"]);
    assert_eq!(code, Some(0), "{text}");
    let dir = package("tls-off", "[crypto]\ntls_hybrid = false", TLS);
    let (code, text) = check(&dir, &["--fips"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("E0460") && text.contains("tls_hybrid"),
        "{text}"
    );
}

#[test]
fn only_check_takes_the_flag_and_the_value_must_be_a_boolean() {
    let dir = package("flag", "", HYBRID);
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["run", "--fips"])
        .current_dir(&dir)
        .output()
        .expect("oskac runs");
    assert_eq!(output.status.code(), Some(2));
    let dir = package("bad", "[crypto]\nfips = \"yes\"", HYBRID);
    let (code, text) = check(&dir, &[]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("E0405"), "{text}");
}
