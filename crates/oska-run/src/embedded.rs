// SPDX-License-Identifier: Apache-2.0
//! The `std.embedded` runtime (ADR 0060, ticket #1178): `asset` makes a
//! handle holding the name the checker already validated against the
//! build's `--embed` flags and `[[embed]]` table; `read` turns a handle
//! into the asset's bytes, read from the [`Host`] rather than decoded
//! from a manifest, since the interpreter never compiles a binary for a
//! manifest to live in (`crates/oska-native`'s `elf.rs`, `macho.rs` and
//! `pe.rs` decode the manifest their own writers emit instead).

use oska_syntax::Span;

use crate::host::{EmbeddedCompress, EmbeddedEncryption, EmbeddedObscure, Host, KeySource};
use crate::intrinsics::Intrinsic::Plain;
use crate::intrinsics::{Args, Table};
use crate::memory;
use crate::panics::Panic;
use crate::value::Value;

/// The module these intrinsics implement.
pub const MODULE: &str = "std.embedded";

/// Every `std.embedded` intrinsic, by the name the checked program calls
/// it by when the program declares none of the module's names itself.
pub const INTRINSICS: Table = &[
    ("asset", Plain(embedded_asset)),
    ("read", Plain(embedded_read)),
];

const EMBEDDED_ASSET_HANDLE: &str = "EmbeddedAssetHandle";
const EMBEDDED_ERROR: &str = "EmbeddedError";

/// A decode error's code, for `read`'s failure at this stage: the host
/// has no bytes for a name the checker proved was embedded, which only
/// happens when the build's actual assets and the names given to the
/// checker disagree, or (on a built binary) the manifest or payload was
/// corrupted after the build.
const CORRUPT: &str = "embedded.corrupt";

/// `embedded.asset(name)`: a handle naming `name`, the literal the
/// checker already checked against the build's embedded assets.
fn embedded_asset(_: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    memory::structure(EMBEDDED_ASSET_HANDLE, vec![args.swap_remove(0)], span)
}

/// `embedded.read(handle)`: the host's bytes for `handle`'s name,
/// decrypted when the build encrypted it (ADR 0060, ticket #1181),
/// obscured when the build obscured it (ADR 0060, ticket #1182),
/// decompressed when the build compressed it (ADR 0060, ticket #1180),
/// or any combination, undone in the reverse of the order a build
/// applies them (encrypt's outer layer first, then obscure's, then
/// compress's innermost layer last); or `Err(EmbeddedError)` when the
/// host has none, a key cannot be read, a ciphertext or its tag was
/// corrupted at any layer, or a compressed block is itself corrupted
/// (never a panic, and never incorrect plaintext).
fn embedded_read(host: &mut dyn Host, args: &mut Args, span: Span) -> Result<Value, Panic> {
    let handle = args.swap_remove(0);
    let name = handle.fields()[0].as_str().to_string();
    let Some(bytes) = host.embedded_asset(&name) else {
        return Ok(Value::err(corrupt(span)?));
    };
    let bytes = match host.embedded_asset_encryption(&name) {
        None => Some(bytes),
        Some(encryption) => decrypt(host, &encryption, &bytes),
    };
    let bytes = match bytes {
        None => None,
        Some(bytes) => match host.embedded_asset_obscure(&name) {
            None => Some(bytes),
            Some(obscure) => decrypt_obscure(&obscure, &bytes),
        },
    };
    let bytes = match bytes {
        None => None,
        Some(bytes) => match host.embedded_asset_compress(&name) {
            None => Some(bytes),
            Some(compress) => decompress(&compress, &bytes),
        },
    };
    match bytes {
        Some(bytes) => {
            let len = bytes.len();
            Ok(Value::ok(memory::bytes_of_len(len, span, || bytes)?))
        }
        None => Ok(Value::err(corrupt(span)?)),
    }
}

/// `sealed` (the ciphertext and its 16-byte AES-128-GCM tag), opened
/// with the key `encryption.key_source` names and the nonce
/// `encryption.nonce` (ADR 0060, ticket #1181). `None` when the key
/// cannot be read through its confined capability, is not exactly 16
/// bytes, or the tag does not match: a corrupted ciphertext, tag, or
/// manifest, never incorrect plaintext.
fn decrypt(host: &mut dyn Host, encryption: &EmbeddedEncryption, sealed: &[u8]) -> Option<Vec<u8>> {
    let key = read_key(host, &encryption.key_source)?;
    aes128gcm_open(&key, &encryption.nonce, sealed)
}

/// `sealed`, opened with `obscure.key` and `obscure.nonce` directly
/// (ADR 0060, `--embed-obscure`, ticket #1182): the key is compiled
/// into the binary, never read from anywhere outside it, unlike
/// [`decrypt`]'s. `None` when the tag does not match: a corrupted
/// ciphertext, tag, or manifest, never incorrect plaintext.
fn decrypt_obscure(obscure: &EmbeddedObscure, sealed: &[u8]) -> Option<Vec<u8>> {
    aes128gcm_open(&obscure.key, &obscure.nonce, sealed)
}

/// `block` (a `std.block` block), decompressed to at most
/// `compress.original_len` bytes (ADR 0060, `--embed-compress`, ticket
/// #1180): `None` when the block is malformed or claims more than that
/// bound, which `std.block.decompress` itself refuses before any memory
/// is spent on it, never out-of-bounds UB or a panic.
fn decompress(compress: &EmbeddedCompress, block: &[u8]) -> Option<Vec<u8>> {
    block_decompress(block, compress.original_len)
}

/// `std.block.decompress(block, bound)`, run through the interpreter on
/// a tiny synthetic Oska program, the same way [`aes128gcm_open`] runs
/// `std.aes128gcm.open`: `block` is given as a hexadecimal command-line
/// argument and `bound` as a decimal one, and the decompressed bytes
/// come back as a hexadecimal line of its stdout, or `None` for
/// `Error`, whichever variant.
fn block_decompress(block: &[u8], bound: u64) -> Option<Vec<u8>> {
    let args = [
        "std-embedded-read".to_string(),
        hex(block),
        bound.to_string(),
    ];
    let mut host = crate::host::FakeHost::new();
    let outcome = crate::run(DECOMPRESS_SOURCE, &mut host, &args);
    if outcome.exit_code != 0 {
        return None;
    }
    let line = outcome.stdout.lines().next()?;
    if line == "ERR" {
        return None;
    }
    unhex(line)
}

/// `key_source`'s key, read once, confined to exactly the one
/// environment variable or file it names (ADR 0060, ticket #1181): no
/// general-purpose `Env` or `FileRead` capability is ever constructed
/// for this, and the program that called `std.embedded.read` never
/// sees `key_source` or the key itself.
fn read_key(host: &mut dyn Host, key_source: &KeySource) -> Option<[u8; 16]> {
    let bytes = match key_source {
        KeySource::Env(name) => host.env_var(name)?.into_bytes(),
        KeySource::File(path) => host.embedded_key_file(path).ok()?,
    };
    <[u8; 16]>::try_from(bytes.as_slice()).ok()
}

/// `std.aes128gcm.open(key, nonce, aad, sealed)`, run through the
/// interpreter on a tiny synthetic Oska program, the same way `oskac`
/// seals an asset at build time (`crates/oskac/src/embed.rs`): `key`,
/// `nonce` and `sealed` are given to it as hexadecimal command-line
/// arguments, and the opened plaintext comes back as a hexadecimal line
/// of its stdout. `oska-run` cannot call an Oska function directly from
/// Rust, so it reuses its own interpreter instead of a second,
/// hand-written AES-128-GCM in Rust.
fn aes128gcm_open(key: &[u8; 16], nonce: &[u8; 12], sealed: &[u8]) -> Option<Vec<u8>> {
    let args = [
        "std-embedded-read".to_string(),
        hex(key),
        hex(nonce),
        hex(sealed),
    ];
    let mut host = crate::host::FakeHost::new();
    let outcome = crate::run(OPEN_SOURCE, &mut host, &args);
    if outcome.exit_code != 0 {
        return None;
    }
    let line = outcome.stdout.lines().next()?;
    if line == "ERR" {
        return None;
    }
    unhex(line)
}

/// `bytes` as lower-case hexadecimal, two digits a byte.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `text`'s bytes, decoded from hexadecimal, or `None` when it is not
/// valid hexadecimal of even length.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// The tiny Oska program [`aes128gcm_open`] runs: `std.aes128gcm.open`
/// on its three hexadecimal command-line arguments (the program's own
/// path is `args.get(0)`, so the key is `args.get(1)`), printing the
/// opened plaintext as a hexadecimal line, or `ERR` when `open` gives
/// `None`.
const OPEN_SOURCE: &str = r#"use std.aes128gcm

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    let key_hex: Untrusted<String> = match args.get(1) {
        Some(text) => text
        None => ""
    }
    let nonce_hex: Untrusted<String> = match args.get(2) {
        Some(text) => text
        None => ""
    }
    let sealed_hex: Untrusted<String> = match args.get(3) {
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
    let sealed: Untrusted<Bytes> = match Bytes.from_hex(sealed_hex) {
        Some(bytes) => bytes
        None => Bytes.new()
    }
    match aes128gcm.open(key, nonce, Bytes.new(), sealed) {
        Some(plain) => io.println(plain.expose().to_hex())
        None => io.println("ERR")
    }
}
"#;

/// The tiny Oska program [`block_decompress`] runs: `std.block.decompress`
/// on its hexadecimal block and decimal bound (the program's own path is
/// `args.get(0)`, so the block is `args.get(1)` and the bound
/// `args.get(2)`), printing the decompressed bytes as a hexadecimal
/// line, or `ERR` when `decompress` gives `Err`.
const DECOMPRESS_SOURCE: &str = r#"use std.block

fn main(io: Stdout, args: Args) -> Result<(), IoError> {
    let block_hex: Untrusted<String> = match args.get(1) {
        Some(text) => text
        None => ""
    }
    let bound_text: Untrusted<String> = match args.get(2) {
        Some(text) => text
        None => "0"
    }
    let data: Untrusted<Bytes> = match Bytes.from_hex(block_hex) {
        Some(bytes) => bytes
        None => Bytes.new()
    }
    let bound = match bound_text.parse_int() {
        Some(n) => n
        None => 0
    }
    match block.decompress(data, bound) {
        Ok(bytes) => io.println(bytes.to_hex())
        Err(_) => io.println("ERR")
    }
}
"#;

/// The `EmbeddedError` `read` returns when the host has no bytes for a
/// name the checker proved was embedded.
fn corrupt(span: Span) -> Result<Value, Panic> {
    memory::structure(
        EMBEDDED_ERROR,
        vec![
            memory::text(CORRUPT, span)?,
            memory::text(
                "the embedded asset's manifest or payload could not be decoded",
                span,
            )?,
        ],
        span,
    )
}
