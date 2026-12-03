// SPDX-License-Identifier: Apache-2.0
//! A program that needs a capability `--target wasm32` refuses (ADR 0047,
//! ticket #981) is refused with `E0437` before the backend looks at it.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

/// A program whose `main` takes a refused capability is refused with
/// `E0437`: without the check the tracer would answer `E0390` (it cannot
/// compile this yet), which says nothing of the capability.
#[test]
fn a_refused_capability_never_reaches_the_backend() {
    let src = "fn main(net: NetConnect, io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n";
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("a checked program");
    let d = oska_native::build_wasm32(&program).expect_err("refused");
    assert_eq!(d.code, "E0437");
    assert!(d.message.contains("NetConnect"), "{}", d.message);
    // The limited path, which `--max-steps` and `--max-memory` take, is
    // refused the same way.
    let limits = oska_check::limits::Limits {
        max_steps: Some(1000),
        ..oska_check::limits::Limits::NONE
    };
    let d = oska_native::build_wasm32_limited(&program, limits).expect_err("refused");
    assert_eq!(d.code, "E0437");
}
