// SPDX-License-Identifier: Apache-2.0
//! The `wasm32` hello world (ADR 0047, ticket #976, which first built it
//! with a tracer that #979 removed: it now goes through `println` and
//! `std.rt` like every program, so the golden bytes changed then). It
//! builds to a core module with the bytes the golden file holds, on every host, and a
//! WASI 0.1 engine validates and runs it.
//!
//! Regenerate the golden after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p oska-native --test wasm_tracer` and
//! review the diff. Node 22 (`node:wasi`) is the engine here and the test
//! skips without it; the pinned Wasmtime column is ticket #982's.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use oska_native::Wasm32;

const HELLO: &str =
    "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"Hello from Oska!\")\n}\n";

fn build(src: &str) -> Result<Wasm32, String> {
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("a checked program");
    oska_native::build_wasm32(&program).map_err(|d| d.message)
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// What Node prints running `wasm` as a WASI program, or `None` without
/// Node. Validation and instantiation are asserted inside.
fn run_on_node(case: &str, wasm: &[u8]) -> Option<(String, String)> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("wasm_tracer")
        .join(case);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let module = dir.join("m.wasm");
    std::fs::write(&module, wasm).expect("write the module");
    let script = dir.join("run.cjs");
    std::fs::write(
        &script,
        r#"const fs = require('node:fs');
const { WASI } = require('node:wasi');
const bytes = fs.readFileSync(process.argv[2]);
if (!WebAssembly.validate(bytes)) { console.error('invalid'); process.exit(3); }
const wasi = new WASI({ version: 'preview1', args: [], env: {} });
const m = new WebAssembly.Module(bytes);
const inst = new WebAssembly.Instance(m, wasi.getImportObject());
process.exitCode = wasi.start(inst);
"#,
    )
    .expect("write the script");
    let out = Command::new("node")
        .arg("--no-warnings")
        .arg(&script)
        .arg(&module)
        .output()
        .ok()?;
    assert!(
        out.status.success(),
        "node: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some((
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

#[test]
fn hello_world_matches_the_golden_bytes() {
    let built = build(HELLO).expect("hello builds");
    let golden = golden_dir().join("hello.wasm");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_dir()).expect("a golden directory");
        std::fs::write(&golden, &built.bytes).expect("write the golden");
    }
    let expected = std::fs::read(&golden).expect("hello.wasm should exist");
    assert!(
        built.bytes == expected,
        "the module differs from hello.wasm"
    );
}

#[test]
fn hello_world_imports_only_fd_write_and_exports_memory_and_start() {
    let built = build(HELLO).expect("hello builds");
    // `std.rt`'s start reads the arguments and the environment, and its
    // exit flushes and ends the process.
    assert_eq!(
        built.imports,
        [
            "wasi_snapshot_preview1.args_get",
            "wasi_snapshot_preview1.args_sizes_get",
            "wasi_snapshot_preview1.environ_get",
            "wasi_snapshot_preview1.environ_sizes_get",
            "wasi_snapshot_preview1.fd_write",
            "wasi_snapshot_preview1.proc_exit"
        ]
    );
    assert_eq!(&built.bytes[..8], b"\0asm\x01\0\0\0");
}

#[test]
fn a_main_returning_ok_imports_what_the_runtime_needs() {
    let built = build("fn main(io: Stdout) -> Result<(), IoError> {\n    Ok(())\n}\n");
    // `Ok(())` is outside the tracer's slice: the runtime builds it (#978),
    // and its exit and its panic report import `proc_exit` and `fd_write`.
    let built = built.expect("builds");
    assert_eq!(
        built.imports,
        [
            "wasi_snapshot_preview1.args_get",
            "wasi_snapshot_preview1.args_sizes_get",
            "wasi_snapshot_preview1.environ_get",
            "wasi_snapshot_preview1.environ_sizes_get",
            "wasi_snapshot_preview1.fd_write",
            "wasi_snapshot_preview1.proc_exit"
        ]
    );
}

#[test]
fn a_program_that_needs_files_builds_and_lists_the_path_calls() {
    let built = build(
        "fn main(fs: FsRead) -> Result<(), IoError> {\n    let dir = fs.restrict_to(\"root\")\n    let text = dir.read_to_string(Path.new(\"a.txt\"))?\n    Ok(())\n}\n",
    )
    .expect("files build for wasm32 (#980)");
    assert!(
        built
            .imports
            .contains(&"wasi_snapshot_preview1.path_open".to_string()),
        "{:?}",
        built.imports
    );
}

#[test]
fn hello_world_runs_on_a_wasi_engine() {
    let built = build(HELLO).expect("hello builds");
    let Some((stdout, stderr)) = run_on_node("hello", &built.bytes) else {
        eprintln!("node is not installed: skipping");
        return;
    };
    assert_eq!(stdout, "Hello from Oska!\n");
    assert_eq!(stderr, "");
}

#[test]
fn stdout_and_stderr_writes_keep_their_order_and_descriptors() {
    let built = build(
        "fn main(out: Stdout, err: Stderr) -> Result<(), IoError> {\n    out.println(\"a\")?\n    err.println(\"b\")?\n    out.println(\"c\")\n}\n",
    );
    let Ok(built) = built else {
        panic!("a block of printlns builds: {built:?}");
    };
    assert_eq!(
        built.imports,
        [
            "wasi_snapshot_preview1.args_get",
            "wasi_snapshot_preview1.args_sizes_get",
            "wasi_snapshot_preview1.environ_get",
            "wasi_snapshot_preview1.environ_sizes_get",
            "wasi_snapshot_preview1.fd_write",
            "wasi_snapshot_preview1.proc_exit"
        ]
    );
    if let Some((stdout, stderr)) = run_on_node("order", &built.bytes) {
        assert_eq!(stdout, "a\nc\n");
        assert_eq!(stderr, "b\n");
    }
}
