// SPDX-License-Identifier: Apache-2.0
//! `std.embedded.read` (ADR 0060, spec #1162, ticket #1178): decodes a
//! plain embedded asset, on [`FakeHost`] and [`RealHost`], without
//! panicking even when the host has no bytes for a name the checker
//! proved was embedded.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::BTreeMap;
use std::io::Write;

use oska_check::{check_module_with, CheckOptions};
use oska_run::{run_program, FakeHost, Host, RealHost, RunOutcome};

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
fn run(src: &str, assets: &[&str], host: &mut dyn Host) -> RunOutcome {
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

#[test]
fn read_returns_the_original_bytes_of_the_embedded_file() {
    let mut host = FakeHost::new().with_embedded_asset("greeting", *b"Hello, embedded!");
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(
        outcome.diagnostics,
        Vec::new(),
        "{:#?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "Hello, embedded!\n");
}

#[test]
fn read_roundtrips_bytes_that_are_not_valid_utf8() {
    let mut host = FakeHost::new().with_embedded_asset("blob", vec![0, 159, 146, 150]);
    // Valid UTF-8 only exercises `to_text`'s `Some` arm; this exercises
    // its `None` arm, so the test proves `read` gave back the exact
    // bytes `--embed` was given, not merely any valid-UTF-8 bytes.
    let outcome = run(&reading("blob"), &["blob"], &mut host);
    assert_eq!(
        outcome.diagnostics,
        Vec::new(),
        "{:#?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "not utf-8\n");
}

#[test]
fn read_never_panics_on_a_corrupted_asset() {
    // The checker was told "greeting" is embedded, but the host (as if
    // the manifest or payload a build wrote had been corrupted after
    // the fact) has no bytes for it: `read` gives `Err(EmbeddedError)`,
    // not a panic and not garbage bytes.
    let mut host = FakeHost::new();
    let outcome = run(&reading("greeting"), &["greeting"], &mut host);
    assert_eq!(
        outcome.diagnostics,
        Vec::new(),
        "{:#?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(outcome.stdout, "error: embedded.corrupt\n");
}

/// A scratch file under the system temp directory, removed when it
/// drops: [`RealHost::embedded_asset`] reads a real file, so its tests
/// need one.
struct ScratchFile {
    dir: std::path::PathBuf,
    path: std::path::PathBuf,
}

impl ScratchFile {
    fn with_contents(bytes: &[u8]) -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "oska-embedded-read-test-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("should make a scratch directory");
        let path = dir.join("asset.bin");
        std::fs::File::create(&path)
            .expect("should create the file")
            .write_all(bytes)
            .expect("should write the file");
        ScratchFile { dir, path }
    }
}

impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn real_host_reads_the_bytes_of_the_file_embed_named() {
    let file = ScratchFile::with_contents(b"from a real file");
    let mut assets = BTreeMap::new();
    assets.insert("greeting".to_string(), file.path.clone());
    let mut host = RealHost::new().with_embedded_assets(assets);
    assert_eq!(
        host.embedded_asset("greeting"),
        Some(b"from a real file".to_vec())
    );
}

#[test]
fn real_host_gives_none_for_a_name_its_build_never_embedded() {
    let mut host = RealHost::new();
    assert_eq!(host.embedded_asset("greeting"), None);
}

#[test]
fn real_host_gives_none_when_its_embedded_file_is_missing() {
    let mut assets = BTreeMap::new();
    assets.insert(
        "greeting".to_string(),
        std::path::PathBuf::from("/does/not/exist/oska-embedded-read-test"),
    );
    let mut host = RealHost::new().with_embedded_assets(assets);
    assert_eq!(host.embedded_asset("greeting"), None);
}

#[test]
fn a_program_on_real_host_reads_the_embedded_asset_end_to_end() {
    // `RealHost` writes straight to the real stdout rather than
    // recording it, so the program writes what it read to a file
    // instead (the same reason `common::TempTree::saw` does, in
    // `crates/oska-run/tests/common/mod.rs`), and the test reads that
    // file back.
    let embed = ScratchFile::with_contents(b"from a real file");
    let report = ScratchFile::with_contents(b"");
    let mut assets = BTreeMap::new();
    assets.insert("greeting".to_string(), embed.path.clone());
    let mut host = RealHost::new().with_embedded_assets(assets);

    let report_dir_literal = report
        .dir
        .to_str()
        .expect("should be utf-8")
        .replace('\\', "\\\\");
    let src = format!(
        "use std.embedded\n\n\
         fn main(fs: Fs) -> Result<(), IoError> {{\n    \
         let write = fs.write_only().restrict_to(\"{report_dir_literal}\")\n    \
         let handle = embedded.asset(\"greeting\")\n    \
         let text = match embedded.read(handle) {{\n        \
         Ok(bytes) => match bytes.to_text() {{\n            \
         Some(t) => t\n            \
         None => \"not utf-8\"\n        \
         }}\n        \
         Err(e) => \"error: {{e.code}}\"\n    \
         }}\n    \
         write.write(Path.new(\"asset.bin\"), text)\n}}\n"
    );
    let outcome = run(&src, &["greeting"], &mut host);

    assert_eq!(
        outcome.diagnostics,
        Vec::new(),
        "{:#?}",
        outcome.diagnostics
    );
    assert_eq!(outcome.panic, None, "{:#?}", outcome.panic);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert_eq!(
        std::fs::read_to_string(&report.path).expect("should read the report file"),
        "from a real file"
    );
}
