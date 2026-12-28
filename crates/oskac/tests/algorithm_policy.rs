// SPDX-License-Identifier: Apache-2.0
//! The algorithm policy of `oskac check` (ADR 0061): which parameter sets a
//! profile allows, the dates a quantum-vulnerable algorithm is noted and
//! refused, and the `[crypto]` table of `oska.toml`. Dates come from
//! `--today` or `OSKA_TODAY`, the tests' fake clock.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::PathBuf;
use std::process::{Command, Output};

const ML_KEM_512: &str = r#"use std.mlkem

fn main(io: Stdout) -> Result<(), IoError> {
    let d: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    let z: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    match d {
        Ok(dd) => match z {
            Ok(zz) => match mlkem.keygen_512(dd, zz) {
                Ok(_) => io.println("ok")
                Err(_) => io.println("err")
            }
            Err(_) => io.println("z")
        }
        Err(_) => io.println("d")
    }
}
"#;

const ML_KEM_768: &str = r#"use std.mlkem

fn main(io: Stdout) -> Result<(), IoError> {
    let d: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    let z: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
    match d {
        Ok(dd) => match z {
            Ok(zz) => match mlkem.keygen_768(dd, zz) {
                Ok(_) => io.println("ok")
                Err(_) => io.println("err")
            }
            Err(_) => io.println("z")
        }
        Err(_) => io.println("d")
    }
}
"#;

const ED25519: &str = r#"use std.ed25519

fn main(io: Stdout) -> Result<(), IoError> {
    match ed25519.PublicKey.from_bytes(Bytes.zeroed(32)) {
        Some(k) => io.println(if ed25519.verify(k, Bytes.new(), Bytes.zeroed(64)) { "y" } else { "n" })
        None => io.println("none")
    }
}
"#;

/// A package with this `[crypto]` table (none when empty) and `main.osk`.
fn package(name: &str, crypto: &str, main: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("oska-policy-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("a directory");
    let manifest = format!("[package]\nname = \"policy_test\"\nversion = \"0.1.0\"\n\n{crypto}\n");
    std::fs::write(dir.join("oska.toml"), manifest).expect("a manifest");
    std::fs::write(dir.join("src/main.osk"), main).expect("a program");
    dir
}

fn check(dir: &PathBuf, today: &str) -> (bool, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "--no-cache", "--today", today])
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

#[test]
fn the_default_profile_refuses_ml_kem_512_and_says_how_to_fix_it() {
    let dir = package("k512", "", ML_KEM_512);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(!ok, "{text}");
    assert!(text.contains("E0458"), "{text}");
    assert!(text.contains("ML-KEM-512"), "{text}");
    assert!(text.contains("use ML-KEM-768 or ML-KEM-1024"), "{text}");
    assert!(text.contains("compat"), "{text}");
}

#[test]
fn the_compat_profile_allows_ml_kem_512() {
    let dir = package("k512-compat", "[crypto]\npolicy = \"compat\"", ML_KEM_512);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(ok, "{text}");
    assert!(!text.contains("E0458"), "{text}");
}

#[test]
fn the_cnsa_profile_allows_only_the_1024_parameter_set() {
    let dir = package("k768-cnsa", "[crypto]\npolicy = \"cnsa-2.0\"", ML_KEM_768);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(!ok, "{text}");
    assert!(text.contains("E0458"), "{text}");
    assert!(text.contains("cnsa-2.0"), "{text}");
}

#[test]
fn the_default_profile_allows_ml_kem_768() {
    let dir = package("k768", "", ML_KEM_768);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(ok, "{text}");
    assert!(!text.contains("E0458"), "{text}");
}

#[test]
fn a_quantum_vulnerable_algorithm_is_silent_then_a_note_then_an_error() {
    let dir = package("ed-default", "", ED25519);
    let (ok, text) = check(&dir, "2030-12-31");
    assert!(ok && !text.contains("E0459"), "{text}");
    let (ok, text) = check(&dir, "2031-01-01");
    assert!(ok, "a note refuses nothing: {text}");
    assert!(text.contains("note[E0459]"), "{text}");
    assert!(text.contains("2036-01-01"), "{text}");
    let (ok, text) = check(&dir, "2036-01-01");
    assert!(!ok, "{text}");
    assert!(text.contains("error[E0459]"), "{text}");
}

#[test]
fn the_cnsa_profile_dates_come_five_years_sooner() {
    let dir = package("ed-cnsa", "[crypto]\npolicy = \"cnsa-2.0\"", ED25519);
    let (ok, text) = check(&dir, "2026-12-31");
    assert!(ok && !text.contains("E0459"), "{text}");
    let (ok, text) = check(&dir, "2027-01-01");
    assert!(ok && text.contains("note[E0459]"), "{text}");
    let (ok, text) = check(&dir, "2031-01-01");
    assert!(!ok && text.contains("error[E0459]"), "{text}");
}

#[test]
fn the_compat_profile_dates_match_the_default() {
    let dir = package("ed-compat", "[crypto]\npolicy = \"compat\"", ED25519);
    let (ok, text) = check(&dir, "2036-01-01");
    assert!(!ok && text.contains("error[E0459]"), "{text}");
}

#[test]
fn the_tls_hybrid_switch_and_the_policy_are_read_from_the_manifest() {
    let dir = package(
        "switch",
        "[crypto]\npolicy = \"default\"\ntls_hybrid = false",
        ML_KEM_768,
    );
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(ok, "{text}");
}

#[test]
fn a_bad_crypto_value_is_refused_with_its_code() {
    let dir = package("bad-policy", "[crypto]\npolicy = \"strict\"", ML_KEM_768);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(!ok && text.contains("E0405"), "{text}");
    let dir = package("bad-key", "[crypto]\nwaive = \"E0458\"", ML_KEM_768);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(!ok && text.contains("E0402"), "{text}");
    let dir = package("bad-bool", "[crypto]\ntls_hybrid = \"no\"", ML_KEM_768);
    let (ok, text) = check(&dir, "2026-12-28");
    assert!(!ok && text.contains("E0405"), "{text}");
}

#[test]
fn a_single_file_without_a_manifest_is_held_to_the_default_profile() {
    let dir = std::env::temp_dir().join(format!("oska-policy-{}-single", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    let file = dir.join("alone.osk");
    std::fs::write(&file, ML_KEM_512).expect("a program");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "--no-cache", "--today", "2026-12-28"])
        .arg(&file)
        .output()
        .expect("oskac runs");
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("E0458"), "{text}");
}

#[test]
fn the_date_comes_from_the_environment_and_a_bad_one_is_refused() {
    let dir = package("env", "", ED25519);
    let run = |today: &str| {
        Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["check", "--no-cache"])
            .env("OSKA_TODAY", today)
            .current_dir(&dir)
            .output()
            .expect("oskac runs")
    };
    assert!(!run("2040-01-01").status.success());
    assert!(run("2020-01-01").status.success());
    let bad = run("soon");
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("a date such as"));
}

#[test]
fn a_run_is_not_held_to_the_policy_and_takes_no_date_flag() {
    let dir = package("run", "", ML_KEM_512);
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("run")
        .env("OSKA_TODAY", "2040-01-01")
        .current_dir(&dir)
        .output()
        .expect("oskac runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(!text.contains("E0458"), "{text}");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["run", "--today", "2040-01-01"])
        .current_dir(&dir)
        .output()
        .expect("oskac runs");
    assert_eq!(output.status.code(), Some(2));
}
