// SPDX-License-Identifier: Apache-2.0
//! `oskac build --target wasm32` for a program through the shared IR
//! (ADR 0047, ticket #977): lower it as the native backends do, keep the
//! functions `main` reaches, and give each to the structured-control-flow
//! pass (`wasm_flow.rs`). The functions the entry point `_start` and the
//! runtime add are never reached from `main`, so they are not compiled;
//! the system-call numbers in the IR belong to them, so the target the
//! IR is lowered for does not matter here.

use oska_check::limits::Limits;
use oska_check::program::Program;
use oska_syntax::Diagnostic;

use crate::wasm_runtime::{self, Image};
use crate::{codes, lower, Locate, NOWHERE};

/// A module built for `wasm32`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wasm32 {
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// The functions it imports, as `wasi_snapshot_preview1.name`, sorted
    /// by name: the module's authority.
    pub imports: Vec<String>,
    /// The user's functions, reachable from `main`, that compute on a
    /// secret integer, by name (ADR 0047): the engine decides how long
    /// they take, not the module.
    pub variable_time: Vec<String>,
}

pub fn build(program: &Program, limits: Limits, locate: &dyn Locate) -> Result<Wasm32, Diagnostic> {
    let refuse = |why: &str| {
        Diagnostic::new(
            codes::UNSUPPORTED,
            format!("`oskac build --target wasm32` cannot compile this program yet: {why}"),
            NOWHERE,
        )
    };
    if let Some(refusal) = crate::unimplemented_module(program) {
        return Err(refusal);
    }
    if !program.functions.contains_key("main") {
        return Err(refuse("it has no `main`"));
    }
    let runtime = oska_check::check_toolchain_rt();
    let Some(rt) = runtime.program else {
        return Err(refuse("the runtime, `std.rt`, does not check"));
    };
    let module = lower::wasm_program(program, &rt, locate, limits)
        .map_err(|d| lowering_error(d, &refuse))?;
    let image = Image {
        rodata: &module.rodata,
        // The runtime's globals; the area for arguments past a register's
        // is for the native targets.
        data: module.extra_args,
        depth: lower::MAX_CALL_DEPTH,
        memory_limit: limits.max_memory,
    };
    let wasm = wasm_runtime::program_module(&module.functions, module.entry, &image)
        .map_err(|e| refuse(&e.to_string()))?;
    Ok(Wasm32 {
        bytes: crate::wasm::encode(&wasm),
        imports: wasm
            .sorted_imports()
            .iter()
            .map(|i| format!("{}.{}", crate::wasm::WASI_MODULE, i.name()))
            .collect(),
        variable_time: module
            .secret_users
            .iter()
            .map(|n| n.strip_prefix("pkg.").unwrap_or(n).to_string())
            .collect(),
    })
}

/// What a lowering error becomes: the backend's own internal error
/// (`E0398`, a secret that would decide a branch or an address) stays
/// what it is, since it is a bug to report and no flag of `oskac` lifts
/// it; any other is a program the backend cannot compile yet (`E0390`).
fn lowering_error(d: Diagnostic, refuse: &dyn Fn(&str) -> Diagnostic) -> Diagnostic {
    if d.code == codes::NOT_CONSTANT_TIME {
        d
    } else {
        refuse(&d.message)
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
mod tests {
    use super::*;

    /// A program that selects between secrets, as the constant-time guard
    /// is tested on the native targets.
    const SELECTS: &str = r#"fn main(io: Stdout) {
    let a: Secret<U32> = Secret.new(1)
    let b: Secret<U32> = Secret.new(2)
    let c = a.ct_eq(b)
    let picked = c.ct_select(a, b).expose().to_int()
    let _ = io.println("{picked}")
}
"#;

    /// The backend's `E0398` is not wrapped as `E0390` on the wasm path:
    /// a broken lowering that makes `ct_select` a branch is reported as
    /// the bug it is, with or without `--allow-variable-time`.
    #[test]
    fn the_constant_time_guard_error_survives_the_wasm_path() {
        let report = oska_check::check_module(SELECTS);
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let program = report.program.expect("a checked program");
        lower::BRANCHY.with(|b| b.set(true));
        let built = crate::build_wasm32_allowing_variable_time(&program, Limits::NONE);
        lower::BRANCHY.with(|b| b.set(false));
        let d = built.expect_err("the build should fail");
        assert_eq!(d.code, "E0398", "{}", d.message);
        assert!(d.message.contains("internal error"), "{}", d.message);
        assert!(crate::build_wasm32_allowing_variable_time(&program, Limits::NONE).is_ok());
    }

    /// Any other lowering error is still `E0390`.
    #[test]
    fn another_lowering_error_is_still_unsupported() {
        let refuse = |why: &str| Diagnostic::new(codes::UNSUPPORTED, why.to_string(), NOWHERE);
        let other = Diagnostic::new("E0371", "x".to_string(), NOWHERE);
        assert_eq!(lowering_error(other, &refuse).code, codes::UNSUPPORTED);
    }
}
