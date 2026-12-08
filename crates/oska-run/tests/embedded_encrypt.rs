// SPDX-License-Identifier: Apache-2.0
//! `std.embedded.read` decrypts an embedded asset `--embed-encrypt`
//! sealed (ADR 0060, spec #1162, ticket #1181): on [`FakeHost`], the
//! test seam this ticket's proof names (`cargo test -p oska-run --test
//! embedded_encrypt`).
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::{check_module_with, CheckOptions};
use oska_run::{run_program, FakeHost, KeySource, RunOutcome};

const PROGRAM_PATH: &str = "prog.osk";

/// A program that reads the embedded asset `name` and prints its bytes
/// decoded as UTF-8, or the error's code when `read` fails.
fn reading(name: &str) -> String {
    format!(
        "use std.embedded\n\n\
         fn main(stdout: Stdout) -> Result<(), IoError> {{\n    \
         let handle = embedded.asset(\"{name}\")\n    \
         match embedded.read(handle) {{\n        \
         Ok(bytes) => {{\n            \
         match bytes.to_text() {{\n                \
         Some(text) => stdout.println(text)?\n                \
         None => stdout.println(\"not utf-8\")?\n            \
         }}\n        \
         }}\n        \
         Err(e) => stdout.println(\"error: {{e.code}}\")?\n    \
         }}\n    \
         Ok(())\n}}\n"
    )
}

/// Check `src` against the embedded-asset names `assets`, and run it on
/// `host`.
fn run(src: &str, assets: &[&str], host: &mut FakeHost) -> RunOutcome {
    let report = check_module_with(
        src,
        CheckOptions {
            embedded_assets: assets.iter().map(|a| a.to_string()).collect(),
            ..CheckOptions::default()
        },
    );
    let program = report
        .program
        .unwrap_or_else(|| panic!("should check: {:#?}", report.diagnostics));
    run_program(&program, host, &[PROGRAM_PATH.to_string()])
}

/// `plaintext` sealed with `key` and `nonce` under AES-128-GCM, through
/// the same interpreter-run primitive `std.embedded.read` uses to open
/// one, so a test never hand-rolls its own second implementation of the
/// cipher.
fn seal(key: &[u8; 16], nonce: &[u8; 12], plaintext: &[u8]) -> Vec<u8> {
    let args = ["prog".to_string(), hex(key), hex(nonce), hex(plaintext)];
    const SEAL_SOURCE: &str = r#"use std.aes128gcm

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    let key_hex: Untrusted<String> = match args.get(1) {
        Some(text) => text
        None => ""
    }
    let nonce_hex: Untrusted<String> = match args.get(2) {
        Some(text) => text
        None => ""
    }
    let plaintext_hex: Untrusted<String> = match args.get(3) {
        Some(text) => text
        None => ""
    }
    let key = Secret.new(match Bytes.from_hex(key_hex) {
        Some(bytes) => bytes.assume_trusted()
        None => Bytes.new()
    })
    let nonce: Untrusted<Bytes> = match Bytes.from_hex(nonce_hex) {
        Some(bytes) => bytes
        None => Bytes.new()
    }
    let plaintext = Secret.new(match Bytes.from_hex(plaintext_hex) {
        Some(bytes) => bytes.assume_trusted()
        None => Bytes.new()
    })
    match aes128gcm.seal(key, nonce, Bytes.new(), plaintext) {
        Some(sealed) => io.println(sealed.expose().to_hex())
        None => io.println("ERR")
    }
}
"#;
    let mut host = FakeHost::new();
    let outcome = oska_run::run(SEAL_SOURCE, &mut host, &args);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    unhex(outcome.stdout.lines().next().expect("a line of stdout"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("valid hex"))
        .collect()
}

const KEY: [u8; 16] = *b"0123456789abcdef";
const NONCE: [u8; 12] = *b"nonce-twelve";

// ---- Acceptance: a program reads the key from `env:` and gets back the original bytes ----

#[test]
fn read_decrypts_an_asset_encrypted_with_an_env_key_source() {
    let plaintext = b"the original secret bytes";
    let sealed = seal(&KEY, &NONCE, plaintext);
    let mut host = FakeHost::new()
        .with_env("MY_KEY", std::str::from_utf8(&KEY).expect("ascii"))
        .with_encrypted_embedded_asset(
            "greeting",
            sealed,
            NONCE,
            KeySource::Env("MY_KEY".to_string()),
        );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(
        outcome.diagnostics,
        Vec::new(),
        "{:#?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(
        outcome.stdout,
        format!("{}\n", std::str::from_utf8(plaintext).expect("utf8"))
    );
}

// ---- Acceptance: the `file:<path>` form reads the key through a confined capability ----

#[test]
fn read_decrypts_an_asset_encrypted_with_a_file_key_source() {
    let plaintext = b"bytes sealed with a file key";
    let sealed = seal(&KEY, &NONCE, plaintext);
    let mut host = FakeHost::new()
        .with_file_bytes("/keys/embed.key", &KEY)
        .with_encrypted_embedded_asset(
            "greeting",
            sealed,
            NONCE,
            KeySource::File("/keys/embed.key".to_string()),
        );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(
        outcome.diagnostics,
        Vec::new(),
        "{:#?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(
        outcome.stdout,
        format!("{}\n", std::str::from_utf8(plaintext).expect("utf8"))
    );
}

/// Attack test (acceptance criterion): the `file:<path>` key source
/// reads through a capability restricted to exactly that one path; it
/// cannot read any other file, even one that holds a key that would
/// open the asset.
#[test]
fn the_file_key_source_cannot_read_any_other_file() {
    let plaintext = b"never revealed by reading the wrong file";
    let sealed = seal(&KEY, &NONCE, plaintext);
    // The real key lives at a different path from the one the build
    // named: a confinement that actually confined to the named path
    // alone would never find it, and `read` must still give a clean
    // `EmbeddedError`, never the real key read from elsewhere, and
    // never a panic.
    let mut host = FakeHost::new()
        .with_file_bytes("/keys/elsewhere.key", &KEY)
        .with_file_bytes("/keys/embed.key", b"not the right key") // wrong length too
        .with_encrypted_embedded_asset(
            "greeting",
            sealed,
            NONCE,
            KeySource::File("/keys/embed.key".to_string()),
        );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

// ---- Attack: a corrupted ciphertext or tag never decodes to incorrect plaintext ----

#[test]
fn a_corrupted_ciphertext_gives_embedded_error_never_wrong_plaintext() {
    let plaintext = b"attack at dawn";
    let mut sealed = seal(&KEY, &NONCE, plaintext);
    // Flip one bit of the ciphertext (well before the trailing 16-byte
    // tag, which `open` checks before decrypting anything).
    sealed[0] ^= 0x01;
    let mut host = FakeHost::new()
        .with_env("MY_KEY", std::str::from_utf8(&KEY).expect("ascii"))
        .with_encrypted_embedded_asset(
            "greeting",
            sealed,
            NONCE,
            KeySource::Env("MY_KEY".to_string()),
        );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

#[test]
fn a_corrupted_tag_gives_embedded_error_never_wrong_plaintext() {
    let plaintext = b"attack at dusk";
    let mut sealed = seal(&KEY, &NONCE, plaintext);
    let last = sealed.len() - 1;
    sealed[last] ^= 0x01;
    let mut host = FakeHost::new()
        .with_env("MY_KEY", std::str::from_utf8(&KEY).expect("ascii"))
        .with_encrypted_embedded_asset(
            "greeting",
            sealed,
            NONCE,
            KeySource::Env("MY_KEY".to_string()),
        );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

// ---- A missing key source is a clean refusal, never a panic ----

#[test]
fn a_missing_env_key_gives_embedded_error_never_a_panic() {
    let plaintext = b"never read back";
    let sealed = seal(&KEY, &NONCE, plaintext);
    // `MY_KEY` is never set on this host.
    let mut host = FakeHost::new().with_encrypted_embedded_asset(
        "greeting",
        sealed,
        NONCE,
        KeySource::Env("MY_KEY".to_string()),
    );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

#[test]
fn a_key_of_the_wrong_length_gives_embedded_error_never_a_panic() {
    let plaintext = b"never read back either";
    let sealed = seal(&KEY, &NONCE, plaintext);
    let mut host = FakeHost::new()
        .with_env("MY_KEY", "too short")
        .with_encrypted_embedded_asset(
            "greeting",
            sealed,
            NONCE,
            KeySource::Env("MY_KEY".to_string()),
        );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}
