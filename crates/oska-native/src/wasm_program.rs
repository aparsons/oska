// SPDX-License-Identifier: Apache-2.0
//! `oskac build --target wasm32` for a program through the shared IR
//! (ADR 0047, ticket #977): lower it as the native backends do, keep the
//! functions `main` reaches, and give each to the structured-control-flow
//! pass (`wasm_flow.rs`). The functions the entry point `_start` and the
//! runtime add are never reached from `main`, so they are not compiled;
//! the system-call numbers in the IR belong to them, so the target the
//! IR is lowered for does not matter here.

use std::collections::HashMap;

use oska_check::limits::Limits;
use oska_check::program::{Program, Type};
use oska_syntax::Diagnostic;

use crate::ir::{FnId, Inst};
use crate::wasm_flow::{self, Start};
use crate::wasm_tracer::Wasm32;
use crate::{codes, lower, Target, Unplaced, NOWHERE};

pub fn build(program: &Program) -> Result<Wasm32, Diagnostic> {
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
    let Some(main) = program.functions.get("main") else {
        return Err(refuse("it has no `main`"));
    };
    if main.ret != Type::Unit {
        return Err(refuse(&format!(
            "`main` returns `{}`, a value in memory, which wasm32 does not have yet",
            main.ret
        )));
    }
    let runtime = oska_check::check_toolchain_rt();
    let Some(rt) = runtime.program else {
        return Err(refuse("the runtime, `std.rt`, does not check"));
    };
    let module = lower::program(
        program,
        &rt,
        &Unplaced,
        lower::Entry::Main,
        Target::LinuxX86_64,
        Limits::NONE,
        false,
    )
    .map_err(|d| refuse(&d.message))?;

    let Some(entry) = module.functions.iter().position(|f| f.name == "main") else {
        return Err(refuse("its `main` was not compiled"));
    };
    // The functions `main` reaches, renumbered from 0 in the order found.
    let mut ids: HashMap<FnId, FnId> = HashMap::from([(entry, 0)]);
    let mut order = vec![entry];
    let mut next = 0;
    while next < order.len() {
        for inst in &module.functions[order[next]].insts {
            if let Inst::Call { callee, .. } = inst {
                if !ids.contains_key(callee) {
                    ids.insert(*callee, order.len());
                    order.push(*callee);
                }
            }
        }
        next += 1;
    }
    let functions: Vec<_> = order
        .iter()
        .map(|&id| {
            let mut function = module.functions[id].clone();
            for inst in &mut function.insts {
                if let Inst::Call { callee, .. } = inst {
                    *callee = ids[callee];
                }
            }
            function
        })
        .collect();
    let args = vec![0; functions[0].params as usize];
    let wasm = wasm_flow::module(&functions, &[], &Start::Run { function: 0, args })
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
