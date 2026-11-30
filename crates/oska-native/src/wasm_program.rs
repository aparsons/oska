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
use crate::{codes, lower, Unplaced, NOWHERE};

/// A module built for `wasm32`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wasm32 {
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// The functions it imports, as `wasi_snapshot_preview1.name`, sorted
    /// by name: the module's authority.
    pub imports: Vec<String>,
}

pub fn build(program: &Program, limits: Limits) -> Result<Wasm32, Diagnostic> {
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
    let module =
        lower::wasm_program(program, &rt, &Unplaced, limits).map_err(|d| refuse(&d.message))?;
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
    })
}
