// SPDX-License-Identifier: Apache-2.0
//! The tracer slice of the `wasm32` backend (ADR 0047, ticket #976): a
//! program whose `main` only writes text literals to standard output or
//! standard error, built to a core module through `fd_write`.
//!
//! The shared IR (`ir.rs`) is registers, labels and jumps, and the
//! module needs structured control flow, so the general lowering is its
//! own ticket (#977). This slice reads the checked `main` directly. It
//! refuses, with `E0390`, any program outside it.
//!
//! Not done yet, for #977: a failed `fd_write` (an `IoError`) is ignored,
//! where the program would return `Err` and exit with 1, because the
//! `Result` and its exit code need the general lowering.

use oska_check::program::{Callee, Expr, ExprKind, Program, Stmt};
use oska_syntax::Diagnostic;

use crate::wasm::{self, Wasi};
use crate::{codes, NOWHERE};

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
    /// they take, not the module. Empty for a program that has none.
    pub variable_time: Vec<String>,
}

/// Where `fd_write` finds the number of bytes written: scratch that
/// nothing reads.
const NWRITTEN: i32 = 0;
/// Where the first iovec starts.
const IOVECS: u32 = 8;

/// One write: a file descriptor and the bytes, with their line break.
struct Write {
    fd: i32,
    bytes: Vec<u8>,
}

/// Build `program`, which checked with no diagnostic, for `wasm32`.
pub fn build(program: &Program) -> Result<Wasm32, Diagnostic> {
    let refuse = |why: &str| {
        Diagnostic::new(
            codes::UNSUPPORTED,
            format!("`oskac build --target wasm32` cannot compile this program yet: {why}"),
            NOWHERE,
        )
    };
    let Some(main) = program.functions.get("main") else {
        return Err(refuse("it has no `main`"));
    };
    let mut writes = Vec::new();
    collect(&main.body, &mut writes).map_err(|why| refuse(&why))?;

    let mut module = wasm::Module {
        pages: 1,
        ..wasm::Module::default()
    };
    if !writes.is_empty() {
        module.imports.push(Wasi::FdWrite);
    }
    let fd_write = if writes.is_empty() {
        0
    } else {
        module.index_of(Wasi::FdWrite)
    };
    // Memory: the iovecs, 8 bytes each, then the text.
    let mut text_at = IOVECS + 8 * writes.len() as u32;
    let mut iovecs = Vec::new();
    let mut texts: Vec<u8> = Vec::new();
    for (i, write) in writes.iter().enumerate() {
        iovecs.extend(text_at.to_le_bytes());
        iovecs.extend((write.bytes.len() as u32).to_le_bytes());
        texts.extend(&write.bytes);
        text_at += write.bytes.len() as u32;
        wasm::i32_const(&mut module.start, write.fd);
        wasm::i32_const(&mut module.start, (IOVECS + 8 * i as u32) as i32);
        wasm::i32_const(&mut module.start, 1);
        wasm::i32_const(&mut module.start, NWRITTEN);
        wasm::call(&mut module.start, fd_write);
        wasm::drop_value(&mut module.start);
    }
    if text_at > 0xffff {
        return Err(refuse("its text does not fit one page of memory yet"));
    }
    if !writes.is_empty() {
        iovecs.extend(texts);
        module.data.push((IOVECS, iovecs));
    }
    Ok(Wasm32 {
        bytes: wasm::encode(&module),
        imports: module
            .sorted_imports()
            .iter()
            .map(|i| format!("{}.{}", wasm::WASI_MODULE, i.name()))
            .collect(),
        variable_time: Vec::new(),
    })
}

/// The writes `expr` makes, in order, or what it does that the slice
/// cannot compile.
fn collect(expr: &Expr, out: &mut Vec<Write>) -> Result<(), String> {
    match &expr.kind {
        ExprKind::Unit => Ok(()),
        ExprKind::Block { stmts, value } => {
            for stmt in stmts {
                match stmt {
                    Stmt::Expr(e) => collect(e, out)?,
                    _ => return Err("`main` has a statement other than a call".into()),
                }
            }
            value.as_ref().map_or(Ok(()), |v| collect(v, out))
        }
        ExprKind::Try {
            operand,
            convert: None,
            ..
        } => collect(operand, out),
        ExprKind::Call {
            callee: Callee::Intrinsic(name),
            args,
            ..
        } => {
            let fd = match name.as_str() {
                "Stdout.println" => 1,
                "Stderr.println" => 2,
                other => return Err(format!("it calls `{other}`")),
            };
            let [_, line] = args.as_slice() else {
                return Err("it calls `println` with other arguments".into());
            };
            let ExprKind::Str(text) = &line.kind else {
                return Err("it prints text that is not a literal".into());
            };
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(b'\n');
            out.push(Write { fd, bytes });
            Ok(())
        }
        _ => Err("`main` does more than write text literals".into()),
    }
}
