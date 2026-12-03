// SPDX-License-Identifier: Apache-2.0
//! `std.pbkdf2` (#1019, spec #1015): PBKDF2-HMAC-SHA-256 (RFC 8018) as
//! programs run, on the interpreter and, where native executables run,
//! natively, which must agree (ADR 0014). The known-answer vectors are the
//! test-bearing fixture `crates/oskac/tests/fixtures/pbkdf2_vectors.osk`
//! (RFC 7914 section 11 and the published set of the shape of RFC 6070's,
//! with outputs recorded from OpenSSL, and the refused arguments); this
//! file runs it, then whole programs: a hostile or malformed argument is an
//! `Err`, never a run or a panic, and the key is a secret that the
//! checker will not let a program print.

mod common;

use common::{assert_refused, assert_runs, test_fake};
use oska_run::TestStatus;

const VECTORS: &str = include_str!("../../oskac/tests/fixtures/pbkdf2_vectors.osk");

#[test]
fn the_published_vectors_pass() {
    let report = test_fake(VECTORS);
    assert!(report.diagnostics.is_empty(), "{report:#?}");
    assert!(report.tests.len() >= 12, "{report:#?}");
    for test in &report.tests {
        assert_eq!(test.status, TestStatus::Passed, "{report:#?}");
    }
}

/// A program that derives a key from a password in the environment and a
/// salt from the command line, with the iteration count and the length
/// written into it, and prints the key's hex or the error.
fn derive(iterations: &str, length: &str) -> String {
    format!(
        r#"use std.pbkdf2

fn main(io: Stdout, env: Env, args: Args) {{
    let password = env.secret("PASSWORD").to_bytes()
    let salt: Untrusted<Bytes> = match args.get(1) {{
        Some(text) => text.to_bytes()
        None => Bytes.new()
    }}
    let line = match pbkdf2.sha256(password, salt, {iterations}, {length}) {{
        Ok(key) => key.expose().to_hex()
        Err(e) => e.to_string()
    }}
    let _ = io.println(line)
}}
"#
    )
}

/// What `derive(iterations, length)` prints for the password `password`
/// and the salt `salt`.
fn printed(password: &str, salt: &str, iterations: &str, length: &str) -> String {
    let mut host = oska_run::FakeHost::new().with_env("PASSWORD", password);
    let outcome = common::run_differential(&mut host, &derive(iterations, length), &[salt]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert!(outcome.panic.is_none(), "{outcome:#?}");
    outcome.stdout
}

const BAD_COUNT: &str = "pbkdf2 iteration count is outside 1 to 10000000\n";
const BAD_LENGTH: &str = "pbkdf2 output length is outside 1 to 1024 bytes\n";

#[test]
fn a_program_derives_a_key_from_the_environment() {
    assert_eq!(
        printed("password", "salt", "2", "32"),
        "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43\n"
    );
}

#[test]
fn hostile_counts_and_lengths_are_errors_not_runs() {
    for count in [
        "0",
        "-3",
        "10000001",
        "9223372036854775807",
        "-9223372036854775807",
    ] {
        assert_eq!(
            printed("password", "salt", count, "32"),
            BAD_COUNT,
            "{count}"
        );
    }
    for length in ["0", "-1", "1025", "4294967296", "9223372036854775807"] {
        assert_eq!(
            printed("password", "salt", "1", length),
            BAD_LENGTH,
            "{length}"
        );
    }
}

#[test]
fn an_oversized_salt_is_refused() {
    assert_eq!(
        printed("password", &"s".repeat(4097), "1", "32"),
        "pbkdf2 salt is longer than 4096 bytes\n"
    );
}

#[test]
fn an_oversized_password_is_refused() {
    assert_eq!(
        printed(&"p".repeat(4097), "salt", "1", "32"),
        "pbkdf2 password is longer than 4096 bytes\n"
    );
}

#[test]
fn an_empty_salt_and_an_empty_password_are_valid_input() {
    assert_runs(
        r#"use std.pbkdf2

fn main(io: Stdout) {
    let key = pbkdf2.sha256(Secret.new(Bytes.new()), Bytes.new(), 1, 8)
    let _ = io.println(if key.is_ok() { "ok" } else { "err" })
}
"#,
        &[],
        "ok\n",
    );
}

#[test]
fn the_key_is_a_secret_a_program_cannot_print() {
    assert_refused(
        r#"use std.pbkdf2

fn main(io: Stdout, env: Env) {
    match pbkdf2.sha256(env.secret("PASSWORD").to_bytes(), Bytes.new(), 1, 32) {
        Ok(key) => { let _ = io.println(key.to_string()) }
        Err(_) => {}
    }
}
"#,
        "E0352",
    );
}
