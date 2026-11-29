// SPDX-License-Identifier: Apache-2.0
//! The `wasm32` tracer (ADR 0047, ticket #976): hello world builds to a
//! core module with the bytes the golden file holds, on every host, and a
//! WASI 0.1 engine validates and runs it.
//!
//! Regenerate the golden after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p oska-native --test wasm_tracer` and
//! review the diff. Node 22 (`node:wasi`) is the engine here and the test
//! skips without it; the pinned Wasmtime column is ticket #982's.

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
    assert_eq!(built.imports, ["wasi_snapshot_preview1.fd_write"]);
    assert_eq!(&built.bytes[..8], b"\0asm\x01\0\0\0");
}

#[test]
fn a_program_that_prints_nothing_is_refused() {
    let built = build("fn main(io: Stdout) -> Result<(), IoError> {\n    Ok(())\n}\n");
    // `Ok(())` is outside the tracer slice, so the build is refused.
    let why = built.expect_err("`Ok(())` is not in the slice");
    assert!(why.contains("wasm32"), "{why}");
}

#[test]
fn a_program_outside_the_slice_is_refused() {
    let why = build(
        "fn main(io: Stdout) -> Result<(), IoError> {\n    let n = 1 + 2\n    io.println(\"{n}\")\n}\n",
    )
    .expect_err("not in the slice");
    assert!(why.contains("wasm32"), "{why}");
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
    assert_eq!(built.imports.len(), 1);
    if let Some((stdout, stderr)) = run_on_node("order", &built.bytes) {
        assert_eq!(stdout, "a\nc\n");
        assert_eq!(stderr, "b\n");
    }
}

/// A program that needs a refused capability is refused with `E0437`
/// before the backend looks at it: without the check the tracer would
/// answer `E0390` (it cannot compile this yet), which says nothing of the
/// capability.
#[test]
fn a_refused_capability_never_reaches_the_backend() {
    let src = "fn main(net: NetConnect, io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n";
    let err = build(src).expect_err("refused");
    assert!(err.contains("NetConnect"), "{err}");
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    let program = report.program.expect("a checked program");
    let d = oska_native::build_wasm32(&program).expect_err("refused");
    assert_eq!(d.code, "E0437");
}
