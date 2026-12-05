// SPDX-License-Identifier: Apache-2.0
//! `std.embedded.read` decompresses an embedded asset `--embed-compress`
//! compressed (ADR 0060, spec #1162, ticket #1180): on [`FakeHost`], the
//! test seam this ticket's proof names (`cargo test -p oska-run --test
//! embedded_compress`). `--embed-compress` reuses `std.block`, the
//! LZ4-style block codec (ticket #1106); it is the innermost layer,
//! applied before `--embed-obscure` or `--embed-encrypt` at build time,
//! and so undone last, after either of those, at read time.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_check::{check_module_with, CheckOptions};
use oska_run::{run_program, FakeHost, RunOutcome};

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

/// `plaintext` compressed into one `std.block` block, through the same
/// interpreter-run primitive `std.embedded.read` uses to decompress
/// one, so a test never hand-rolls its own second implementation of the
/// codec. Panics if `std.block.compress` cannot shrink `plaintext`: a
/// test that wants that case uses hand-written blocks instead (see the
/// corruption tests below).
fn compress(plaintext: &[u8]) -> Vec<u8> {
    let args = ["prog".to_string(), hex(plaintext)];
    const COMPRESS_SOURCE: &str = r#"use std.block

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    let data_hex: Untrusted<String> = match args.get(1) {
        Some(text) => text
        None => ""
    }
    let data: Untrusted<Bytes> = match Bytes.from_hex(data_hex) {
        Some(bytes) => bytes
        None => Bytes.new()
    }
    match block.compress(data) {
        Some(out) => io.println(out.to_hex())
        None => io.println("NONE")
    }
}
"#;
    let mut host = FakeHost::new();
    let outcome = oska_run::run(COMPRESS_SOURCE, &mut host, &args);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    let line = outcome.stdout.lines().next().expect("a line of stdout");
    assert_ne!(line, "NONE", "this plaintext should compress");
    unhex(line)
}

/// `plaintext` sealed with `key` and `nonce` under AES-128-GCM, through
/// the same interpreter-run primitive `std.embedded.read` uses to open
/// one.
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

// ---- Acceptance: --embed-compress alone round-trips to the original bytes ----

#[test]
fn read_decodes_a_compressed_asset_back_to_its_original_bytes() {
    let plaintext = b"repeat repeat repeat repeat repeat repeat repeat repeat repeat";
    let block = compress(plaintext);
    assert!(
        block.len() < plaintext.len(),
        "the test fixture should actually shrink: {} vs {}",
        block.len(),
        plaintext.len()
    );
    let mut host =
        FakeHost::new().with_compressed_embedded_asset("greeting", block, plaintext.len() as u64);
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

#[test]
fn a_build_without_embed_compress_reads_the_asset_unaffected() {
    // No compression metadata at all: `embedded_asset_compress` answers
    // `None`, so `read` never decompresses anything, exactly as before
    // this ticket.
    let plaintext = b"an ordinary, uncompressed asset";
    let mut host = FakeHost::new().with_embedded_asset("greeting", plaintext.to_vec());
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(
        outcome.stdout,
        format!("{}\n", std::str::from_utf8(plaintext).expect("utf8"))
    );
}

// ---- Acceptance: incompressible input still gives a valid, readable asset ----

/// `--embed-compress` on an asset `std.block.compress` cannot shrink
/// still produces a valid asset: `oskac`'s own fallback (ticket #1180)
/// stores it raw, which from `std.embedded.read`'s side is simply an
/// asset with no compression metadata at all (`embedded_asset_compress`
/// answers `None`), the same host state as
/// [`a_build_without_embed_compress_reads_the_asset_unaffected`].
/// `crates/oskac/src/embed.rs`'s own unit tests
/// (`an_asset_compression_would_not_shrink_is_stored_raw`) cover
/// `oskac`'s side of making that choice.
#[test]
fn an_incompressible_asset_still_reads_back_correctly_when_stored_raw() {
    // Four bytes is below `std.block`'s shortest possible match, so
    // `oskac` would never find it worth compressing.
    let plaintext = b"abcd";
    let mut host = FakeHost::new().with_embedded_asset("greeting", plaintext.to_vec());
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(
        outcome.stdout,
        format!("{}\n", std::str::from_utf8(plaintext).expect("utf8"))
    );
}

// ---- Acceptance (smoke): --embed-compress composes with --embed-obscure ----

/// A basic single-combination smoke test (ticket #1180's own scope: full
/// coverage of every `--embed-*` combination is ticket #1183's). Build
/// order: compress first (the innermost layer), then obscure; `read`
/// undoes that in reverse, obscure first, then decompress.
#[test]
fn read_undoes_obscure_then_decompress_when_both_apply() {
    let plaintext = b"compressed, then obscured, repeat repeat repeat repeat";
    let block = compress(plaintext);
    let obscured = seal(&OBSCURE_KEY, &OBSCURE_NONCE, &block);
    let mut host = FakeHost::new()
        .with_embedded_asset_bytes("greeting", obscured)
        .with_embedded_obscuring("greeting", OBSCURE_NONCE, OBSCURE_KEY)
        .with_embedded_compression("greeting", plaintext.len() as u64);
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

// ---- Attack: a corrupted compressed block is rejected, never read out of bounds ----

/// A block whose match offset points before the start of the output
/// (`std.block::Error::BadOffset`): `std.block.decompress`'s own bound
/// checking refuses it before any memory is touched, and
/// `std.embedded.read` surfaces that as a clean `EmbeddedError`, never a
/// panic or UB.
#[test]
fn a_block_with_a_bad_offset_gives_embedded_error_never_a_panic() {
    // Token `0x00`: zero literals, so the output is still empty when
    // the match that follows is read; its 2-byte little-endian offset
    // is 1, which points before the start of that (empty) output:
    // `BadOffset`, caught before any copy is attempted.
    let block: Vec<u8> = vec![0x00, 0x01, 0x00];
    let mut host = FakeHost::new().with_compressed_embedded_asset("greeting", block, 64);
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

/// A block that ends in the middle of a sequence
/// (`std.block::Error::Truncated`): also a clean `EmbeddedError`, never
/// a panic or an out-of-bounds read.
#[test]
fn a_truncated_block_gives_embedded_error_never_a_panic() {
    // Token `0xf0`: 15 (the "more literals follow" marker) literals in
    // the high nibble, but no extension byte and no literal bytes
    // follow: the block ends inside the literal-length extension.
    let block: Vec<u8> = vec![0xf0];
    let mut host = FakeHost::new().with_compressed_embedded_asset("greeting", block, 64);
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

/// A block that decompresses to more than the bound `std.embedded.read`
/// gives it from the asset's own recorded original length
/// (`std.block::Error::TooLarge`, the decompression-bomb guard): a
/// corrupted `original_len` or payload is refused before the output
/// grows past it, not read or allocated past that bound.
#[test]
fn a_block_claiming_more_than_its_recorded_original_length_is_refused() {
    let plaintext = b"ten bytes!";
    let block = compress(plaintext);
    // The manifest says this asset is only 1 byte once decompressed,
    // far less than what the block actually holds.
    let mut host = FakeHost::new().with_compressed_embedded_asset("greeting", block, 1);
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}
