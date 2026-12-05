// SPDX-License-Identifier: Apache-2.0
//! Plain `--embed` through the differential harness (ADR 0060, spec
//! #1162, ticket #1179): a package with `oska.toml`'s `[[embed]]`
//! table, read back with `std.embedded.asset` and `std.embedded.read`,
//! matches on both backends, on every platform that runs native
//! executables (ADR 0014) — the same program, once with no embedded
//! asset and once with one, so the two differ only in what
//! `std.embedded.read` gives back.
//!
//! `oskac run` (not `--interpret`) is not wired to embed assets yet
//! (ticket #1179; `crates/oskac/src/dispatch.rs`), so [`differential`]
//! runs this case's native pass through `oskac build` and the built
//! executable directly, never through `oskac run`: the same path every
//! other differential case's native pass already takes with no
//! `--run-flags` ([`differential::Case::with_run_flags`]), so nothing
//! here is special-cased for it.
//!
//! `--embed` is a build-only flag (`dispatch.rs`): a case embeds an
//! asset through its own package's `[[embed]]` manifest, which
//! [`differential::Case`] has no builder method for (it is not a run
//! flag or a file every case needs), rather than widening the shared
//! harness for one ticket's cases.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod differential;

use differential::{assert_same, Case};

const MANIFEST: &str = "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n\
                         [[embed]]\npath = \"greeting.txt\"\nname = \"greeting\"\n";

/// Reads the embedded asset `greeting` back and prints it, or the
/// `EmbeddedError`'s code if the bytes are not UTF-8.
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

#[test]
fn a_package_s_embedded_asset_matches_on_both_backends() {
    let case = Case::package(
        "embed_plain",
        &[
            ("oska.toml", MANIFEST),
            ("src/main.osk", READS_GREETING),
            ("greeting.txt", "hello from oska.toml"),
        ],
    );
    let outcome = assert_same(&case);
    assert_eq!(outcome.stdout, "hello from oska.toml\n");
    assert_eq!(outcome.exit_code, Some(0));
}

/// A longer asset (past a typical page) still decodes byte for byte on
/// both backends, as `native_embedded.rs`'s native-only test already
/// shows for the backend alone.
#[test]
fn a_longer_embedded_asset_still_matches_on_both_backends() {
    let long = "x".repeat(5000);
    let case = Case::package(
        "embed_longer",
        &[
            ("oska.toml", MANIFEST),
            ("src/main.osk", READS_GREETING),
            ("greeting.txt", &long),
        ],
    );
    let outcome = assert_same(&case);
    assert_eq!(outcome.stdout, format!("{long}\n"));
}

/// An asset whose bytes are not UTF-8 reads back the same `EmbeddedError`
/// on both backends: `std.embedded.read` decodes raw bytes, so this is
/// not a refusal, only text decoding failing inside the program.
#[test]
fn a_binary_embedded_asset_matches_on_both_backends() {
    let case = Case::package(
        "embed_binary",
        &[("oska.toml", MANIFEST), ("src/main.osk", READS_GREETING)],
    )
    .with_setup(|dir| {
        std::fs::write(dir.join("app/greeting.txt"), [0x80, 0x00, 0xff, 0x41])
            .expect("should write the binary asset");
    });
    let outcome = assert_same(&case);
    assert_eq!(outcome.stdout, "not utf8\n");
}

/// Two assets in one build, one named explicitly and one defaulted from
/// its file name, both read back correctly and independently.
#[test]
fn two_embedded_assets_in_one_build_match_on_both_backends() {
    const MANIFEST_TWO: &str = "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\n\n\
                                 [[embed]]\npath = \"greeting.txt\"\nname = \"greeting\"\n\n\
                                 [[embed]]\npath = \"farewell.txt\"\n";
    const READS_BOTH: &str = r#"use std.embedded

fn show(result: Result<Bytes, embedded.EmbeddedError>, io: Stdout) -> Result<(), IoError> {
    match result {
        Ok(bytes) => {
            match bytes.to_text() {
                Some(text) => io.println(text)
                None => io.println("not utf8")
            }
        }
        Err(e) => io.println(e.code)
    }
}

fn main(io: Stdout) -> Result<(), IoError> {
    show(embedded.read(embedded.asset("greeting")), io)?
    show(embedded.read(embedded.asset("farewell.txt")), io)
}
"#;
    let case = Case::package(
        "embed_two",
        &[
            ("oska.toml", MANIFEST_TWO),
            ("src/main.osk", READS_BOTH),
            ("greeting.txt", "hello"),
            ("farewell.txt", "goodbye"),
        ],
    );
    let outcome = assert_same(&case);
    assert_eq!(outcome.stdout, "hello\ngoodbye\n");
}
