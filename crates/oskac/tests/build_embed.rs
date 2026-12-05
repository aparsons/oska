// SPDX-License-Identifier: Apache-2.0
//! `oskac build`'s embedded-asset flags (ADR 0060, spec #1162, tickets
//! #1172, #1179, #1181 and #1182): `--embed <path>[=<name>]`
//! (repeatable), `--embed-compress`, `--embed-encrypt=<key-source>` and
//! `--embed-obscure`, and `oska.toml`'s `[[embed]]` table. `--embed` and
//! `[[embed]]` merge into one list and actually embed their assets
//! (ticket #1179; see `native_embedded.rs` and `differential/embed.rs`
//! for what a program embedding one reads back). `--embed-encrypt`
//! seals every embedded asset with AES-128-GCM, the key read once at
//! build time from the `env:<VAR>` or `file:<path>` key source named
//! here, and reads it back the same way at run time, confined to that
//! one name or path (ticket #1181). `--embed-obscure` also seals every
//! asset with AES-128-GCM, but with a key generated at build time and
//! compiled into the binary, never read from outside it; it composes
//! with `--embed-encrypt`, obscure sealing first and encrypt sealing
//! second (ticket #1182). `--embed-compress` reuses `std.block`, the
//! store's LZ4-style block codec, as the innermost layer, applied
//! before either of those at build time and undone last at read time;
//! an asset it cannot shrink is stored raw rather than left broken
//! (ticket #1180).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HELLO: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// A program that reads back one embedded asset named `greeting`
/// (ADR 0060), as `native_embedded.rs`'s `PROGRAM` does.
const READS_GREETING: &str = r#"use std.embedded

fn main(io: Stdout) -> Result<(), IoError> {
    let h = embedded.asset("greeting")
    match embedded.read(h) {
        Ok(bytes) => {
            match bytes.to_text() {
                Some(text) => io.println(text)
                None => io.println("not utf8")
            }
        }
        Err(e) => io.println(e.code)
    }
}
"#;

/// `hello`'s built binary name, with the platform's executable suffix.
fn hello_binary(dir: &Path) -> PathBuf {
    dir.join(format!("hello{}", std::env::consts::EXE_SUFFIX))
}

/// A new, empty directory for `case`, holding `files`.
fn workspace(case: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("build_embed")
        .join(case);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("should create the case directory");
    for (path, text) in files {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
        std::fs::write(&file, text).expect("should write the file");
    }
    dir
}

/// Run `oskac args` in `dir`.
fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// ---- `--embed` ------------------------------------------------------------------

#[test]
fn embed_defaults_the_asset_name_to_the_file_s_own_name_and_still_builds() {
    let dir = workspace("default_name", &[("hello.osk", HELLO), ("a.txt", "hi")]);
    let output = oskac(&dir, &["build", "hello.osk", "--embed", "a.txt"]);
    assert!(output.status.success(), "{:?}", stderr(&output));
    assert!(hello_binary(&dir).exists());
}

#[test]
fn embed_may_name_its_asset_after_an_equals_sign() {
    let dir = workspace("named", &[("hello.osk", HELLO), ("a.txt", "hi")]);
    let output = oskac(&dir, &["build", "hello.osk", "--embed", "a.txt=greeting"]);
    assert!(output.status.success(), "{:?}", stderr(&output));
}

/// Acceptance: `oskac build --embed a.txt --embed a.txt` is a build error.
#[test]
fn the_same_name_twice_in_embed_flags_is_a_build_error() {
    let dir = workspace("dup_flags", &[("hello.osk", HELLO)]);
    let output = oskac(
        &dir,
        &["build", "hello.osk", "--embed", "a.txt", "--embed", "a.txt"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(!hello_binary(&dir).exists());
    let message = stderr(&output);
    assert!(message.contains("a.txt"), "{message}");
}

/// Two `--embed` flags naming different assets under the same explicit
/// name collide too, not only the same path written twice.
#[test]
fn two_different_paths_given_the_same_name_collide() {
    let dir = workspace("dup_named", &[("hello.osk", HELLO)]);
    let output = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "a.txt=asset",
            "--embed",
            "b.txt=asset",
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("asset"));
}

/// Acceptance (ticket #1179): the built executable actually embeds
/// `--embed`'s asset, byte for byte, and `std.embedded.read` reads it
/// back: this is no longer only CLI-flag validation (ticket #1172).
#[test]
fn embed_actually_embeds_the_asset_and_the_program_reads_it_back() {
    let dir = workspace(
        "reads_it_back",
        &[("hello.osk", READS_GREETING), ("a.txt", "hello from disk")],
    );
    let build = oskac(&dir, &["build", "hello.osk", "--embed", "a.txt=greeting"]);
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "hello from disk\n");
}

/// Acceptance: `--embed` naming a file that does not exist is a build
/// error (`E0442`), never a panic or a build that silently leaves the
/// asset out.
#[test]
fn embed_naming_a_missing_file_is_a_build_error() {
    let dir = workspace("missing_asset", &[("hello.osk", HELLO)]);
    let output = oskac(&dir, &["build", "hello.osk", "--embed", "nope.txt"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!hello_binary(&dir).exists());
    let message = stderr(&output);
    assert!(
        message.contains("E0442") && message.contains("nope.txt"),
        "{message}"
    );
}

#[test]
fn an_unknown_build_flag_belongs_to_build_alone() {
    let dir = workspace("other_commands", &[("hello.osk", HELLO)]);
    for command in ["run", "test", "check"] {
        let output = oskac(&dir, &[command, "hello.osk", "--embed", "a.txt"]);
        assert_eq!(output.status.code(), Some(2), "{command}");
        assert!(
            stderr(&output).starts_with("oskac - the Oska compiler"),
            "{command}"
        );
    }
}

// ---- `--embed-encrypt` -----------------------------------------------------------

/// Acceptance: `--embed-encrypt` with no key source is a build error.
#[test]
fn embed_encrypt_with_no_key_source_is_a_build_error() {
    let dir = workspace("encrypt_bare", &[("hello.osk", HELLO)]);
    let output = oskac(&dir, &["build", "hello.osk", "--embed-encrypt"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!hello_binary(&dir).exists());
    assert!(
        stderr(&output).contains("key source"),
        "{}",
        stderr(&output)
    );
}

/// Acceptance: `--embed-encrypt=env:MY_KEY` and
/// `--embed-encrypt=file:./key.bin` both parse: each is refused only as
/// a build this backend cannot do yet (`E0390`), never as a malformed
/// key source.
#[test]
fn embed_encrypt_with_an_unreadable_key_source_is_a_build_error() {
    let dir = workspace("encrypt_missing_key", &[("hello.osk", HELLO)]);
    let env = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "hello.osk=greeting",
            "--embed-encrypt=env:OSKA_BUILD_EMBED_TEST_MISSING_VAR",
        ],
    );
    assert_eq!(env.status.code(), Some(1), "{}", stderr(&env));
    assert!(!hello_binary(&dir).exists());
    let file = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "hello.osk=greeting",
            "--embed-encrypt=file:./no-such-key-file.bin",
        ],
    );
    assert_eq!(file.status.code(), Some(1), "{}", stderr(&file));
    assert!(!hello_binary(&dir).exists());
}

/// Acceptance criterion: `oskac build --embed secret.bin
/// --embed-encrypt=env:MY_KEY` builds, and a program reading the key
/// from `MY_KEY` at run time gets back the original bytes via
/// `std.embedded.read`.
#[test]
fn embed_encrypt_with_env_builds_and_round_trips() {
    let dir = workspace(
        "encrypt_env_round_trip",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, encrypted"),
        ],
    );
    let build = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([
            "build",
            "hello.osk",
            "--embed",
            "secret.bin=greeting",
            "--embed-encrypt=env:OSKA_BUILD_EMBED_TEST_KEY",
        ])
        .current_dir(&dir)
        .env("OSKA_BUILD_EMBED_TEST_KEY", "sixteen byte key")
        .output()
        .expect("oskac should run");
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .env("OSKA_BUILD_EMBED_TEST_KEY", "sixteen byte key")
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello from disk, encrypted\n"
    );
}

/// The `file:<path>` form: the key comes from a file, read through a
/// capability confined to exactly that one path.
#[test]
fn embed_encrypt_with_file_builds_and_round_trips() {
    let dir = workspace(
        "encrypt_file_round_trip",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, encrypted"),
            ("key.bin", "sixteen byte key"),
        ],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "secret.bin=greeting",
            "--embed-encrypt=file:key.bin",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello from disk, encrypted\n"
    );
}

/// Attack test: a build with `--embed-encrypt` whose stored ciphertext
/// is corrupted after the build makes `std.embedded.read` return an
/// `EmbeddedError`, never incorrect plaintext.
#[test]
fn a_corrupted_ciphertext_gives_embedded_error_never_wrong_plaintext() {
    let dir = workspace(
        "encrypt_corrupted",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, encrypted"),
            ("key.bin", "sixteen byte key"),
        ],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "secret.bin=greeting",
            "--embed-encrypt=file:key.bin",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let exe = hello_binary(&dir);
    let mut bytes = std::fs::read(&exe).expect("should read the built executable");
    // Locate the manifest by its (unencrypted) asset name "greeting",
    // then walk the fixed-size fields that follow it (ADR 0060, ticket
    // #1181's manifest layout: offset 8, length 8, nonce 12, then the
    // key-source record: a kind byte, a 4-byte length and `key.bin`'s 7
    // bytes) to the ciphertext itself, and flip one of its bits: never
    // the name-length field, and never the manifest's own structure.
    // "greeting" may occur more than once (the checker-specialized
    // `embedded.asset("greeting")` call keeps the literal too): the
    // manifest's own occurrence is the one immediately followed by an
    // 8-byte offset of 0, this build's only asset.
    let header_at = find_all(&bytes, b"greeting")
        .map(|name_at| name_at + "greeting".len())
        .find(|&header_at| {
            bytes.len() >= header_at + 8 && bytes[header_at..header_at + 8] == [0u8; 8]
        })
        .expect("the manifest's own `greeting` record should be in the file");
    let key_source_record = 1 + 4 + "key.bin".len();
    let ciphertext_at = header_at + 8 + 8 + 12 + key_source_record;
    bytes[ciphertext_at] ^= 0x01;
    std::fs::write(&exe, &bytes).expect("should rewrite the executable");
    let run = Command::new(&exe)
        .current_dir(&dir)
        .output()
        .expect("the corrupted executable should still run, not crash");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_ne!(
        stdout, "hello from disk, encrypted\n",
        "a corrupted ciphertext must never decode to the original plaintext"
    );
    assert!(
        stdout.contains("embedded.corrupt"),
        "a corrupted ciphertext should give `EmbeddedError`, not: {stdout:?}"
    );
}

/// Every position at which `needle` occurs in `haystack`.
fn find_all<'a>(haystack: &'a [u8], needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    haystack
        .windows(needle.len())
        .enumerate()
        .filter_map(move |(at, window)| (window == needle).then_some(at))
}

/// Acceptance / security: a malformed key source is rejected, not
/// silently accepted (`CODING_STANDARDS.md`'s "security fixes come with
/// an attack test").
#[test]
fn a_malformed_key_source_is_rejected() {
    let dir = workspace("encrypt_bad", &[("hello.osk", HELLO)]);
    for bad in [
        "MY_KEY",
        "ENV:MY_KEY",
        "env:",
        "file:",
        "env:MY KEY",
        "s3:bucket/key",
    ] {
        let output = oskac(
            &dir,
            &["build", "hello.osk", &format!("--embed-encrypt={bad}")],
        );
        assert_eq!(output.status.code(), Some(2), "{bad}");
        assert!(!hello_binary(&dir).exists(), "{bad}");
        let message = stderr(&output);
        assert!(
            message.contains("env:<VAR>") || message.contains("key source"),
            "{bad}: {message}"
        );
    }
}

#[test]
fn embed_encrypt_belongs_to_build_alone() {
    let dir = workspace("encrypt_other_commands", &[("hello.osk", HELLO)]);
    let output = oskac(&dir, &["run", "hello.osk", "--embed-encrypt=env:MY_KEY"]);
    assert_eq!(output.status.code(), Some(2));
}

// ---- `--embed-compress` ------------------------------------------------------------

/// Acceptance criterion: `oskac build --embed big.json --embed-compress`
/// writes a compressed payload, and `std.embedded.read` returns the
/// original, uncompressed bytes.
#[test]
fn embed_compress_alone_builds_and_round_trips() {
    let repeated = "hello from disk, compressed ".repeat(20);
    let dir = workspace(
        "compress_round_trip",
        &[("hello.osk", READS_GREETING), ("big.txt", &repeated)],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "big.txt=greeting",
            "--embed-compress",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        format!("{repeated}\n")
    );
}

/// Acceptance criterion: a build with no `--embed-compress` is
/// unaffected, byte for byte, by this ticket's own existence.
#[test]
fn a_build_without_embed_compress_is_unaffected() {
    let dir = workspace(
        "no_compress_unaffected",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, uncompressed"),
        ],
    );
    let build = oskac(
        &dir,
        &["build", "hello.osk", "--embed", "secret.bin=greeting"],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello from disk, uncompressed\n"
    );
}

/// Acceptance criterion: `--embed-compress` on an asset
/// `std.block.compress` cannot shrink still produces a valid, readable
/// asset, stored raw rather than left broken.
#[test]
fn embed_compress_falls_back_to_raw_for_incompressible_input() {
    let dir = workspace(
        "compress_fallback",
        &[("hello.osk", READS_GREETING), ("tiny.bin", "ab")],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "tiny.bin=greeting",
            "--embed-compress",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "ab\n");
}

/// Acceptance criterion (a basic composition smoke test; full coverage
/// of every `--embed-*` combination is ticket #1183's): `--embed-compress`
/// composes with `--embed-obscure`.
#[test]
fn embed_compress_and_embed_obscure_compose_and_round_trip() {
    let repeated = "obscured and compressed, obscured and compressed ".repeat(10);
    let dir = workspace(
        "compress_and_obscure_round_trip",
        &[("hello.osk", READS_GREETING), ("big.txt", &repeated)],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "big.txt=greeting",
            "--embed-compress",
            "--embed-obscure",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        format!("{repeated}\n")
    );
}

// ---- `--embed-obscure` -------------------------------------------------------------

/// Acceptance criterion: `oskac build --embed asset.bin --embed-obscure`
/// builds, and `std.embedded.read` returns the original bytes, with no
/// externally supplied key.
#[test]
fn embed_obscure_alone_builds_and_round_trips() {
    let dir = workspace(
        "obscure_round_trip",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, obscured"),
        ],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "secret.bin=greeting",
            "--embed-obscure",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello from disk, obscured\n"
    );
}

/// Acceptance criterion: `--embed-obscure --embed-encrypt=env:MY_KEY`
/// together apply both, obscure then the real encryption, and
/// `std.embedded.read` still returns the original bytes.
#[test]
fn embed_obscure_and_embed_encrypt_compose_and_round_trip() {
    let dir = workspace(
        "obscure_and_encrypt_round_trip",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, obscured and encrypted"),
        ],
    );
    let build = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([
            "build",
            "hello.osk",
            "--embed",
            "secret.bin=greeting",
            "--embed-obscure",
            "--embed-encrypt=env:OSKA_BUILD_EMBED_TEST_KEY",
        ])
        .current_dir(&dir)
        .env("OSKA_BUILD_EMBED_TEST_KEY", "sixteen byte key")
        .output()
        .expect("oskac should run");
    assert!(build.status.success(), "{}", stderr(&build));
    let run = Command::new(hello_binary(&dir))
        .current_dir(&dir)
        .env("OSKA_BUILD_EMBED_TEST_KEY", "sixteen byte key")
        .output()
        .expect("the built executable should run");
    assert!(run.status.success(), "{:?}", stderr(&run));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "hello from disk, obscured and encrypted\n"
    );
}

/// Attack test: a build with `--embed-obscure` whose stored ciphertext
/// is corrupted after the build makes `std.embedded.read` return an
/// `EmbeddedError`, never incorrect plaintext.
#[test]
fn a_corrupted_obscured_ciphertext_gives_embedded_error_never_wrong_plaintext() {
    let dir = workspace(
        "obscure_corrupted",
        &[
            ("hello.osk", READS_GREETING),
            ("secret.bin", "hello from disk, obscured"),
        ],
    );
    let build = oskac(
        &dir,
        &[
            "build",
            "hello.osk",
            "--embed",
            "secret.bin=greeting",
            "--embed-obscure",
        ],
    );
    assert!(build.status.success(), "{}", stderr(&build));
    let exe = hello_binary(&dir);
    let mut bytes = std::fs::read(&exe).expect("should read the built executable");
    // Locate the manifest by its (unencrypted) asset name "greeting",
    // then walk the fixed-size fields that follow it (ADR 0060, ticket
    // #1182's manifest layout: offset 8, length 8, encrypt nonce 12,
    // obscure nonce 12, then the key-source record: a kind byte and a
    // 4-byte length, both zero, no key source for this build) to the
    // ciphertext itself, and flip one of its bits: never the
    // name-length field, and never the manifest's own structure.
    let header_at = find_all(&bytes, b"greeting")
        .map(|name_at| name_at + "greeting".len())
        .find(|&header_at| {
            bytes.len() >= header_at + 8 && bytes[header_at..header_at + 8] == [0u8; 8]
        })
        .expect("the manifest's own `greeting` record should be in the file");
    // 8 (offset) + 8 (length) + 12 (encrypt nonce) + 12 (obscure nonce)
    // + 1 (key kind) + 4 (key name length, 0) + 1 (obscure-key presence
    // byte) + 16 (the obscure key itself).
    let ciphertext_at = header_at + 8 + 8 + 12 + 12 + 1 + 4 + 1 + 16;
    bytes[ciphertext_at] ^= 0x01;
    std::fs::write(&exe, &bytes).expect("should rewrite the executable");
    let run = Command::new(&exe)
        .current_dir(&dir)
        .output()
        .expect("the corrupted executable should still run, not crash");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert_ne!(
        stdout, "hello from disk, obscured\n",
        "a corrupted ciphertext must never decode to the original plaintext"
    );
    assert!(
        stdout.contains("embedded.corrupt"),
        "a corrupted ciphertext should give `EmbeddedError`, not: {stdout:?}"
    );
}

#[test]
fn embed_obscure_belongs_to_build_alone() {
    let dir = workspace("obscure_other_commands", &[("hello.osk", HELLO)]);
    let output = oskac(&dir, &["run", "hello.osk", "--embed-obscure"]);
    assert_eq!(output.status.code(), Some(2));
}

// ---- `[[embed]]` in `oska.toml` --------------------------------------------------

#[test]
fn a_manifest_embed_table_builds_the_package() {
    let dir = workspace(
        "manifest_embed",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\npath = \"data/a.txt\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
            ("greeter/data/a.txt", "hi"),
        ],
    );
    let output = oskac(&dir, &["build", "greeter", "-o", "out"]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn a_manifest_embed_table_entry_may_name_its_asset() {
    let dir = workspace(
        "manifest_embed_named",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\npath = \"data/a.txt\"\nname = \"greeting\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
            ("greeter/data/a.txt", "hi"),
        ],
    );
    let output = oskac(&dir, &["build", "greeter", "-o", "out"]);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// Acceptance: `[[embed]]` and `--embed` combine, and a shared name
/// between the two is a build error.
#[test]
fn manifest_and_flag_assets_combine_and_a_shared_name_is_a_build_error() {
    let ok = workspace(
        "manifest_and_flag_ok",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\npath = \"data/a.txt\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
            ("greeter/data/a.txt", "hi"),
            ("greeter/b.txt", "bye"),
        ],
    );
    let output = oskac(&ok, &["build", "greeter", "--embed", "b.txt", "-o", "out"]);
    assert!(output.status.success(), "{}", stderr(&output));

    let collide = workspace(
        "manifest_and_flag_collide",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\npath = \"data/a.txt\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
            ("greeter/data/a.txt", "hi"),
            ("greeter/other.txt", "hi"),
        ],
    );
    let output = oskac(
        &collide,
        &["build", "greeter", "--embed", "other.txt=a.txt"],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(!collide.join("greeter").join("greeter").exists());
    let message = stderr(&output);
    assert!(message.contains("a.txt"), "{message}");
}

/// Two `[[embed]]` entries with no explicit `name` that default to the
/// same file name collide too.
#[test]
fn two_manifest_entries_defaulting_to_the_same_name_collide() {
    let dir = workspace(
        "manifest_dup_default_name",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\npath = \"data/a.txt\"\n\n[[embed]]\npath = \"other/a.txt\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
            ("greeter/data/a.txt", "hi"),
            ("greeter/other/a.txt", "hi"),
        ],
    );
    let output = oskac(&dir, &["build", "greeter"]);
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(message.contains("a.txt"), "{message}");
}

/// A `[[embed]]` entry with no `path` is a manifest error (`E0404`),
/// reported as the checker reports any other manifest problem.
#[test]
fn a_manifest_embed_entry_with_no_path_is_a_manifest_error() {
    let dir = workspace(
        "manifest_no_path",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\nname = \"a\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
        ],
    );
    let output = oskac(&dir, &["build", "greeter"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("E0404"), "{}", stderr(&output));
}

/// Acceptance (ticket #1179): `oskac run --interpret` on a package reads
/// its `[[embed]]` manifest's asset back, the same as the native build
/// does; `oskac run` with no `--interpret` refuses it instead, since the
/// native build it runs does not embed assets yet.
#[test]
fn oskac_run_reads_a_manifest_embedded_asset_with_interpret_and_refuses_it_without() {
    let dir = workspace(
        "manifest_embed_run",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[embed]]\npath = \"greeting.txt\"\nname = \"greeting\"\n",
            ),
            ("greeter/src/main.osk", READS_GREETING),
            ("greeter/greeting.txt", "hello from the manifest"),
        ],
    );
    let interpreted = oskac(&dir, &["run", "--interpret", "greeter"]);
    assert!(interpreted.status.success(), "{}", stderr(&interpreted));
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "hello from the manifest\n"
    );
    let native = oskac(&dir, &["run", "greeter"]);
    assert_eq!(native.status.code(), Some(2));
    assert!(
        stderr(&native).contains("--interpret"),
        "{}",
        stderr(&native)
    );
}

/// An array of tables other than `[[embed]]` is still refused.
#[test]
fn another_array_of_tables_is_still_refused() {
    let dir = workspace(
        "other_array_of_tables",
        &[
            (
                "greeter/oska.toml",
                "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n[[other]]\npath = \"x\"\n",
            ),
            ("greeter/src/main.osk", HELLO),
        ],
    );
    let output = oskac(&dir, &["build", "greeter"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("E0401"), "{}", stderr(&output));
}
