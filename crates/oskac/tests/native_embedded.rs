// SPDX-License-Identifier: Apache-2.0
//! `std.embedded.read` on the native backend (ADR 0060, ticket #1178):
//! the manifest `elf.rs`, `macho.rs` and `pe.rs` carry, scanned by
//! `std.rt`'s `embedded_read`, decodes a plain embedded asset's bytes,
//! byte for byte, on the host's own native target, and gives back
//! `EmbeddedError`, never a panic, when the manifest is corrupted after
//! the build.
//!
//! `oskac`'s `--embed` flags and `[[embed]]` manifest are not wired to
//! the native backend yet (that CLI plumbing is left for a follow-up);
//! this test calls `oska_native::build_embedded` directly, as `oskac
//! build` will once it is.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod executable;

use std::path::{Path, PathBuf};
use std::process::Command;

use oska_check::CheckOptions;
use oska_native::{Asset, Target, Unplaced};

const PROGRAM: &str = r#"use std.embedded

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

fn host_target() -> Target {
    Target::host().expect("this host runs native executables")
}

/// A scratch directory under the system temp directory, removed when it
/// drops: `scripts/temp-leak/run.sh` fails the check if a test leaves
/// anything behind.
struct ScratchDir(PathBuf);

impl std::ops::Deref for ScratchDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ScratchDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> ScratchDir {
    let dir = std::env::temp_dir().join(format!("oska-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    ScratchDir(dir)
}

/// Build `PROGRAM`, embedding one asset named `greeting` of `bytes`, run
/// it, and return its stdout.
fn run_with_asset(dir: &Path, bytes: &[u8]) -> String {
    let report = oska_check::check_file(
        "main.osk",
        PROGRAM,
        CheckOptions {
            embedded_assets: vec!["greeting".to_string()],
            ..CheckOptions::default()
        },
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("the program checks");
    let built = oska_native::build_embedded(
        &program,
        host_target(),
        &Unplaced,
        oska_check::limits::Limits::NONE,
        false,
        &[Asset {
            name: "greeting",
            bytes,
            ..Asset::default()
        }],
        None,
        None,
    )
    .unwrap_or_else(|d| panic!("the program builds: {}: {}", d.code, d.message));
    let exe = dir.join(format!("program{}", host_target().suffix()));
    executable::write_executable(&exe, &built);
    // Borrowed, not moved: `dir` is a `ScratchDir`, and passing it by
    // value would drop it (removing the directory) before `output()`
    // runs the child in it.
    #[expect(
        clippy::needless_borrows_for_generic_args,
        reason = "moving `dir` here would drop its ScratchDir guard too early"
    )]
    let output = Command::new(&exe)
        .current_dir(&dir)
        .output()
        .expect("the executable runs");
    String::from_utf8(output.stdout).expect("stdout is UTF-8")
}

#[test]
fn a_plain_embedded_asset_decodes_to_its_original_bytes() {
    let dir = scratch("embedded-read-plain");
    let stdout = run_with_asset(&dir, b"hello from the build");
    assert_eq!(stdout, "hello from the build\n");
}

#[test]
fn a_longer_asset_still_decodes_byte_for_byte() {
    let dir = scratch("embedded-read-longer");
    let long = "x".repeat(5000);
    let stdout = run_with_asset(&dir, long.as_bytes());
    assert_eq!(stdout, format!("{long}\n"));
}

#[test]
fn a_corrupted_manifest_gives_embedded_error_never_a_crash() {
    let dir = scratch("embedded-read-corrupt");
    let report = oska_check::check_file(
        "main.osk",
        PROGRAM,
        CheckOptions {
            embedded_assets: vec!["greeting".to_string()],
            ..CheckOptions::default()
        },
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("the program checks");
    let mut built = oska_native::build_embedded(
        &program,
        host_target(),
        &Unplaced,
        oska_check::limits::Limits::NONE,
        false,
        &[Asset {
            name: "greeting",
            bytes: b"hello from the build",
            ..Asset::default()
        }],
        None,
        None,
    )
    .unwrap_or_else(|d| panic!("the program builds: {}: {}", d.code, d.message));
    // Find the asset's bytes in the file and corrupt the manifest entry
    // naming it, by name length: a name length corrupted to something
    // absurd makes `embedded_read`'s bounds check fail, giving
    // `EmbeddedError`, never reading past the manifest.
    let needle = b"greeting";
    let at = built
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("the asset's name is in the file");
    // The 4-byte little-endian name length is right before the name.
    built[at - 4..at].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
    let exe = dir.join(format!("program{}", host_target().suffix()));
    executable::write_executable(&exe, &built);
    // Borrowed, not moved: see the same note above `run_with_asset`'s
    // `Command::new(&exe).current_dir(&dir)`.
    let output = Command::new(&exe)
        .current_dir(&dir)
        .output()
        .expect("the executable runs");
    let status = output.status;
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert_eq!(stdout, "embedded.corrupt\n");
    assert!(
        status.success(),
        "the program should exit cleanly, printing the error, never crash: {status:?}"
    );
}
