// SPDX-License-Identifier: Apache-2.0
//! `std.embedded.read` decodes an asset `--embed-obscure` sealed
//! (ADR 0060, spec #1162, ticket #1182): on [`FakeHost`], the test seam
//! this ticket's proof names (`cargo test -p oska-run --test
//! embedded_obscure`). `--embed-obscure` is AES-128-GCM with a key
//! compiled into the binary, never read from outside it; it composes
//! with `--embed-encrypt`, applied in that order (obscure first, so its
//! baked-in key is the inner layer; encrypt second, so its externally
//! supplied key is the outer one `read` undoes first).
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::fs;
use std::path::Path;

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

const OBSCURE_KEY: [u8; 16] = *b"compiled-in-key!";
const OBSCURE_NONCE: [u8; 12] = *b"obscure-non1";
const ENCRYPT_KEY: [u8; 16] = *b"0123456789abcdef";
const ENCRYPT_NONCE: [u8; 12] = *b"encrypt-non1";

// ---- Acceptance: --embed-obscure alone round-trips, with no externally supplied key ----

#[test]
fn read_decodes_an_asset_obscured_with_a_key_compiled_into_the_binary() {
    let plaintext = b"the original bytes, obscured only";
    let sealed = seal(&OBSCURE_KEY, &OBSCURE_NONCE, plaintext);
    let mut host = FakeHost::new().with_obscured_embedded_asset(
        "greeting",
        sealed,
        OBSCURE_NONCE,
        OBSCURE_KEY,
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

// ---- Acceptance: --embed-obscure and --embed-encrypt compose (obscure, then encrypt) ----

#[test]
fn read_undoes_both_layers_when_obscure_and_encrypt_both_apply() {
    let plaintext = b"the original bytes, obscured and encrypted";
    // Build order: obscure first (the inner layer, the baked-in key),
    // then encrypt (the outer layer, the externally supplied key).
    let obscured = seal(&OBSCURE_KEY, &OBSCURE_NONCE, plaintext);
    let doubly_sealed = seal(&ENCRYPT_KEY, &ENCRYPT_NONCE, &obscured);
    let mut host = FakeHost::new()
        .with_env("MY_KEY", std::str::from_utf8(&ENCRYPT_KEY).expect("ascii"))
        .with_embedded_asset_bytes("greeting", doubly_sealed)
        .with_embedded_encryption(
            "greeting",
            ENCRYPT_NONCE,
            KeySource::Env("MY_KEY".to_string()),
        )
        .with_embedded_obscuring("greeting", OBSCURE_NONCE, OBSCURE_KEY);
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

// ---- Attack: a corrupted ciphertext or tag never decodes to incorrect plaintext ----

#[test]
fn a_corrupted_obscured_ciphertext_gives_embedded_error_never_wrong_plaintext() {
    let plaintext = b"attack at dawn, obscured";
    let mut sealed = seal(&OBSCURE_KEY, &OBSCURE_NONCE, plaintext);
    // Flip one bit of the ciphertext, well before the trailing 16-byte
    // tag.
    sealed[0] ^= 0x01;
    let mut host = FakeHost::new().with_obscured_embedded_asset(
        "greeting",
        sealed,
        OBSCURE_NONCE,
        OBSCURE_KEY,
    );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

#[test]
fn a_corrupted_obscured_tag_gives_embedded_error_never_wrong_plaintext() {
    let plaintext = b"attack at dusk, obscured";
    let mut sealed = seal(&OBSCURE_KEY, &OBSCURE_NONCE, plaintext);
    let last = sealed.len() - 1;
    sealed[last] ^= 0x01;
    let mut host = FakeHost::new().with_obscured_embedded_asset(
        "greeting",
        sealed,
        OBSCURE_NONCE,
        OBSCURE_KEY,
    );
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

/// A corrupted outer (encrypt) layer, on a build that also obscures,
/// must fail before ever reaching the inner (obscure) layer, never
/// giving incorrect plaintext.
#[test]
fn a_corrupted_outer_layer_gives_embedded_error_when_both_apply() {
    let plaintext = b"attack through the outer layer";
    let obscured = seal(&OBSCURE_KEY, &OBSCURE_NONCE, plaintext);
    let mut doubly_sealed = seal(&ENCRYPT_KEY, &ENCRYPT_NONCE, &obscured);
    doubly_sealed[0] ^= 0x01;
    let mut host = FakeHost::new()
        .with_env("MY_KEY", std::str::from_utf8(&ENCRYPT_KEY).expect("ascii"))
        .with_embedded_asset_bytes("greeting", doubly_sealed)
        .with_embedded_encryption(
            "greeting",
            ENCRYPT_NONCE,
            KeySource::Env("MY_KEY".to_string()),
        )
        .with_embedded_obscuring("greeting", OBSCURE_NONCE, OBSCURE_KEY);
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

// ---- Documentation wording: --embed-obscure's description never promises confidentiality ----

/// Words that would promise real confidentiality, which `--embed-obscure`
/// must never claim (ADR 0060). A mention of the sibling flag's own name,
/// `--embed-encrypt` (which contains the substring "encrypt"), is not a
/// claim about `--embed-obscure` itself, so [`without_sibling_flag_names`]
/// removes it before this list is checked.
const FORBIDDEN: [&str; 3] = ["encrypt", "protect", "secure"];

/// `text` with every mention of the sibling flags' own names removed, so
/// a forbidden-word scan never mistakes `--embed-encrypt`'s name (which
/// contains "encrypt") for a claim about `--embed-obscure`.
fn without_sibling_flag_names(text: &str) -> String {
    text.replace("--embed-encrypt", "")
        .replace("--embed-compress", "")
}

/// ADR 0060: "Its documentation uses only 'obscures' and 'raises the
/// cost of a casual scan,' never 'encrypts,' 'protects,' or 'secures.'"
/// This scans `--embed-obscure`'s own description wherever it is
/// documented: `oskac build`'s `--help` usage text (`cli.rs`'s usage
/// string) and its row in `docs/guide/cli-reference.md`'s flag table.
#[test]
fn embed_obscure_is_never_described_as_encrypting_protecting_or_securing() {
    let cli_rs = read(&repo_path("crates/oskac/src/cli.rs"));
    let usage = build_command_usage(&cli_rs);
    assert!(
        usage.contains("--embed-obscure"),
        "the `build` command's usage text should mention --embed-obscure: {usage}"
    );
    let usage_checked = without_sibling_flag_names(&usage);
    for word in FORBIDDEN {
        assert!(
            !usage_checked.to_lowercase().contains(word),
            "cli.rs's `build` usage text says `{word}` near --embed-obscure: {usage}"
        );
    }

    let reference = read(&repo_path("docs/guide/cli-reference.md"));
    let row = reference
        .lines()
        .find(|l| l.starts_with("| `--embed-obscure`"))
        .unwrap_or_else(|| {
            panic!("docs/guide/cli-reference.md should have an --embed-obscure row")
        });
    let row_checked = without_sibling_flag_names(row);
    for word in FORBIDDEN {
        assert!(
            !row_checked.to_lowercase().contains(word),
            "cli-reference.md's --embed-obscure row says `{word}`: {row}"
        );
    }
    for word in ["obscure", "raises the cost of a casual scan"] {
        assert!(
            row.to_lowercase().contains(word),
            "cli-reference.md's --embed-obscure row should say `{word}`: {row}"
        );
    }
}

fn repo_path(relative: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// `cli.rs`'s usage text for the `build` command: the literal string
/// from its own `oskac build [path]` line up to the next
/// `    oskac <command>` line, which is `oskac release`'s.
fn build_command_usage(cli_rs: &str) -> String {
    let start = cli_rs
        .find("    oskac build [path]")
        .unwrap_or_else(|| panic!("cli.rs should have a `build` usage line"));
    let after = &cli_rs[start..];
    let end = after
        .find("\n    oskac release")
        .unwrap_or_else(|| panic!("cli.rs's `build` usage should be followed by `oskac release`"));
    after[..end].to_string()
}
