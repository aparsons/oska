// SPDX-License-Identifier: Apache-2.0
//! `oskac crypto` (ADR 0062, ticket #1371): the CycloneDX crypto report of
//! a program, and the crypto baseline that compares it with a saved one.
//! Dates come from `--today`, the tests' fake clock.

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TLS_AND_MLDSA: &str = "tests/fixtures/crypto/tls_mldsa.osk";
const GOLDEN: &str = "tests/golden/crypto/tls_mldsa.json";

const ED25519: &str = r#"use std.ed25519

fn main(io: Stdout) -> Result<(), IoError> {
    match ed25519.PublicKey.from_bytes(Bytes.zeroed(32)) {
        Some(k) => io.println(if ed25519.verify(k, Bytes.new(), Bytes.zeroed(64)) { "y" } else { "n" })
        None => io.println("none")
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

fn crypto(file: &Path, today: &str, extra: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["crypto", "--today", today])
        .arg(file)
        .args(extra)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("oskac runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("oska-crypto-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory");
    dir
}

fn program(dir: &Path, text: &str) -> PathBuf {
    let file = dir.join("main.osk");
    std::fs::write(&file, text).expect("a program");
    file
}

#[test]
fn the_report_of_a_program_with_hybrid_tls_and_ml_dsa_matches_its_golden_file() {
    let output = crypto(Path::new(TLS_AND_MLDSA), "2026-12-28", &[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &text).expect("a golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("a golden file");
    assert_eq!(text, expected, "UPDATE_GOLDEN=1 to regenerate");
    for name in ["ML-KEM-768", "X25519", "ML-DSA-65"] {
        assert!(text.contains(&format!("\"name\": \"{name}\"")), "{name}");
    }
}

/// The parts of CycloneDX 1.6 the report writes, checked by their shape:
/// the required top-level fields, and each component's required fields and
/// enumerated values.
#[test]
fn the_report_has_the_shape_of_a_cyclonedx_1_6_bom() {
    let text = stdout(&crypto(Path::new(TLS_AND_MLDSA), "2026-12-28", &[]));
    assert!(text.starts_with("{\n  \"bomFormat\": \"CycloneDX\",\n  \"specVersion\": \"1.6\","));
    assert!(text.contains("\"version\": 1,"));
    let primitives = ["kem", "key-agree", "signature"];
    let mut components = 0;
    for line in text.lines() {
        let line = line.trim();
        if line == "\"type\": \"cryptographic-asset\"," {
            components += 1;
        }
        if let Some(value) = line.strip_prefix("\"primitive\": \"") {
            let value = value.trim_end_matches("\",");
            assert!(primitives.contains(&value), "{value}");
        }
        if let Some(level) = line.strip_prefix("\"nistQuantumSecurityLevel\": ") {
            assert!(level.parse::<u8>().is_ok_and(|n| n <= 6), "{level}");
        }
    }
    assert_eq!(components, text.matches("\"bom-ref\": ").count());
    assert!(components >= 3);
}

#[test]
fn a_baseline_that_matches_passes_and_an_update_writes_it() {
    let dir = scratch("same");
    let file = program(&dir, ED25519);
    let baseline = dir.join("crypto.json");
    let arg = |flag: &str| vec![format!("{flag}={}", baseline.display())];
    let wrote = crypto(&file, "2026-12-28", &arg("--update-baseline"));
    assert!(wrote.status.success(), "{}", stderr(&wrote));
    assert_eq!(
        std::fs::read_to_string(&baseline).expect("written"),
        stdout(&wrote)
    );
    let same = crypto(&file, "2026-12-28", &arg("--baseline"));
    assert!(same.status.success(), "{}", stderr(&same));
}

#[test]
fn an_added_algorithm_fails_until_the_baseline_is_updated() {
    let dir = scratch("added");
    let baseline = dir.join("crypto.json");
    let old = program(&dir, ML_KEM_768);
    let flag = vec![format!("--update-baseline={}", baseline.display())];
    assert!(crypto(&old, "2026-12-28", &flag).status.success());
    let new = dir.join("new.osk");
    std::fs::write(
        &new,
        ML_KEM_768.replace("use std.mlkem\n", "use std.mlkem\nuse std.ed25519\n").replace(
            "fn main(io: Stdout)",
            "fn extra() -> Bool {\n    match ed25519.PublicKey.from_bytes(Bytes.zeroed(32)) {\n        Some(k) => ed25519.verify(k, Bytes.new(), Bytes.zeroed(64))\n        None => false\n    }\n}\n\nfn main(io: Stdout)",
        ),
    )
    .expect("a program");
    let flag = vec![format!("--baseline={}", baseline.display())];
    let output = crypto(&new, "2026-12-28", &flag);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("added Ed25519"),
        "{}",
        stderr(&output)
    );
    let update = vec![format!("--update-baseline={}", baseline.display())];
    assert!(crypto(&new, "2026-12-28", &update).status.success());
    assert!(crypto(&new, "2026-12-28", &flag).status.success());
}

#[test]
fn a_removed_algorithm_fails_too() {
    let dir = scratch("removed");
    let baseline = dir.join("crypto.json");
    let old = program(&dir, ED25519);
    let flag = vec![format!("--update-baseline={}", baseline.display())];
    assert!(crypto(&old, "2026-12-28", &flag).status.success());
    let new = dir.join("new.osk");
    std::fs::write(
        &new,
        "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"none\")\n}\n",
    )
    .expect("a program");
    let flag = vec![format!("--baseline={}", baseline.display())];
    let output = crypto(&new, "2026-12-28", &flag);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("removed Ed25519"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn a_downgraded_parameter_set_fails() {
    let dir = scratch("downgrade");
    let baseline = dir.join("crypto.json");
    let old = program(&dir, ML_KEM_768);
    let flag = vec![format!("--update-baseline={}", baseline.display())];
    assert!(crypto(&old, "2026-12-28", &flag).status.success());
    let new = dir.join("new.osk");
    std::fs::write(&new, ML_KEM_768.replace("keygen_768", "keygen_512")).expect("a program");
    let flag = vec![format!("--baseline={}", baseline.display())];
    let output = crypto(&new, "2026-12-28", &flag);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(text.contains("added ML-KEM-512"), "{text}");
    assert!(text.contains("removed ML-KEM-768"), "{text}");
    assert!(text.contains("NIST level 1"), "{text}");
}

#[test]
fn a_verdict_that_changes_with_the_date_fails() {
    let dir = scratch("verdict");
    let file = program(&dir, ED25519);
    let baseline = dir.join("crypto.json");
    let flag = vec![format!("--update-baseline={}", baseline.display())];
    assert!(crypto(&file, "2026-12-28", &flag).status.success());
    let flag = vec![format!("--baseline={}", baseline.display())];
    let output = crypto(&file, "2031-06-01", &flag);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("allowed") && stderr(&output).contains("deprecated"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn a_moved_call_site_is_no_difference() {
    let dir = scratch("moved");
    let file = program(&dir, ED25519);
    let baseline = dir.join("crypto.json");
    let flag = vec![format!("--update-baseline={}", baseline.display())];
    assert!(crypto(&file, "2026-12-28", &flag).status.success());
    std::fs::write(
        &file,
        format!("// a comment that moves every line\n\n{ED25519}"),
    )
    .expect("a program");
    let flag = vec![format!("--baseline={}", baseline.display())];
    let output = crypto(&file, "2026-12-28", &flag);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn a_baseline_that_is_not_a_report_or_is_missing_is_refused() {
    let dir = scratch("bad");
    let file = program(&dir, ED25519);
    let bogus = dir.join("bogus.json");
    std::fs::write(&bogus, "{\"x\": 1}").expect("a file");
    let output = crypto(
        &file,
        "2026-12-28",
        &[format!("--baseline={}", bogus.display())],
    );
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let output = crypto(
        &file,
        "2026-12-28",
        &[format!("--baseline={}", dir.join("none.json").display())],
    );
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}
