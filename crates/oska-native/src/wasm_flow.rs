// SPDX-License-Identifier: Apache-2.0
//! The structured-control-flow pass of the `wasm32` backend (ADR 0047,
//! ticket #977): a function of the shared IR (`ir.rs`), which is labels,
//! jumps and temporaries, becomes the body of a WebAssembly function,
//! which has only `block`, `loop`, `br`, `br_if`, `return` and calls.
//!
//! # How
//!
//! Every temporary is an `i64` local, the parameters first. A label that
//! a jump reaches from before it becomes a **block** that ends at the
//! label, so `br` is a forward jump. A label that a jump reaches from
//! after it becomes a **loop** that starts at the label, so `br` is a
//! backward jump, and the loop ends after the last such jump. The block
//! opens before the first jump that uses it. Where two of these cross,
//! the one that can move does: a block opens earlier, or a loop ends
//! later, until they nest. A block that would have to open inside a loop
//! and end outside it opens before the loop; code that jumps from before
//! a loop into its middle is the one shape that no `block` and `loop` can
//! hold (a loop with two entries: an **irreducible** shape), and it is
//! refused with [`FlowError::Irreducible`], which is a bug in the
//! backend's code and never in the program. Oska has no `goto`, and the
//! lowering of `if`, `while`, `loop`, `match`, `break`, `continue`,
//! `return` and `?` makes none.
//!
//! The IR's cold blocks (a panic, which the hot path jumps to and never
//! comes back from) stay where they are, after the function's last
//! `return`, as blocks the hot path leaves forward to.
//!
//! A checked operation ([`Inst::Arith`]) computes into a scratch local and
//! branches to its overflow label before it writes its destination, in the
//! way each native target does. What this pass does not lower, because it
//! needs what a later ticket brings, is refused with
//! [`FlowError::Unsupported`], naming the instruction: linear memory and
//! its addresses (#978), system calls (#979), floats, function values and
//! the entry point's own stack.

use std::fmt::{self, Write as _};

use crate::intrinsics::{
    ARGS_GET, ARGS_SIZES_GET, ENVIRON_GET, ENVIRON_SIZES_GET, FD_CLOSE, FD_FILESTAT_GET,
    FD_FILESTAT_SET_SIZE, FD_PRESTAT_DIR_NAME, FD_PRESTAT_GET, FD_READDIR, FD_SYNC,
    PATH_CREATE_DIRECTORY, PATH_FILESTAT_GET, PATH_OPEN, PATH_REMOVE_DIRECTORY, PATH_RENAME,
    PATH_UNLINK_FILE,
};
use crate::ir::{
    self, Arith, BinOp, Cond, FloatCond, FloatOp, FnId, Inst, IntKind, Label, Symbol, Temp, Width,
};
use crate::wasm::{self, Wasi};

/// What stops the pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowError {
    /// The function has an instruction that the pass cannot lower yet.
    Unsupported {
        function: String,
        inst: String,
        why: &'static str,
    },
    /// The function jumps into the middle of a loop from outside it, so
    /// no nesting of `block` and `loop` holds its control flow. An
    /// internal error: the lowering of Oska code never makes this.
    Irreducible { function: String, label: Label },
    /// The IR is malformed: a jump to a label that is not there, or a
    /// label placed twice.
    Malformed { function: String, what: String },
}

impl fmt::Display for FlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FlowError::Unsupported {
                function,
                inst,
                why,
            } => write!(f, "`{function}` has `{inst}`, which {why}"),
            FlowError::Irreducible { function, label } => write!(
                f,
                "internal error: `{function}` jumps into the middle of a loop at label {label}, \
                 a shape WebAssembly's structured control flow cannot hold"
            ),
            FlowError::Malformed { function, what } => {
                write!(f, "internal error: `{function}` is malformed: {what}")
            }
        }
    }
}

/// One step of a lowered function: structure the pass decided, and the
/// straight-line code between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Block,
    Loop,
    End,
    /// `br depth`.
    Br(u32),
    /// `br_if depth`: the condition is on the stack, from the code
    /// before.
    BrIf(u32),
    Return,
    Unreachable,
    /// The code of one IR instruction that has no structure, named for
    /// the shape tests: its bytes.
    Code(&'static str, Vec<u8>),
}

/// A function lowered: its body, and how many locals it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lowered {
    pub params: u32,
    /// The `i64` locals besides the parameters.
    pub locals: u32,
    pub ops: Vec<Op>,
}

impl Lowered {
    /// The body's bytes, without the closing `end`.
    pub fn body(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for op in &self.ops {
            match op {
                Op::Block => out.extend([0x02, 0x40]),
                Op::Loop => out.extend([0x03, 0x40]),
                Op::End => out.push(0x0b),
                Op::Br(depth) => {
                    out.push(0x0c);
                    wasm::uleb(&mut out, u64::from(*depth));
                }
                Op::BrIf(depth) => {
                    out.push(0x0d);
                    wasm::uleb(&mut out, u64::from(*depth));
                }
                Op::Return => out.push(0x0f),
                Op::Unreachable => out.push(0x00),
                Op::Code(_, bytes) => out.extend(bytes),
            }
        }
        out
    }

    /// The structure alone, one token per step, for a test to read:
    /// `block`, `loop`, `end`, `br N`, `br_if N`, `return`,
    /// `unreachable`, and `call` for each call. The straight-line code
    /// in between is not listed.
    pub fn shape(&self) -> String {
        let mut out = String::new();
        for op in &self.ops {
            let token = match op {
                Op::Block => "block".to_string(),
                Op::Loop => "loop".to_string(),
                Op::End => "end".to_string(),
                Op::Br(d) => format!("br {d}"),
                Op::BrIf(d) => format!("br_if {d}"),
                Op::Return => "return".to_string(),
                Op::Unreachable => "unreachable".to_string(),
                Op::Code("call", _) => "call".to_string(),
                Op::Code(..) => continue,
            };
            if !out.is_empty() {
                out.push(' ');
            }
            let _ = write!(out, "{token}");
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Block,
    Loop,
}

/// A `block` or `loop` the function needs: it opens before instruction
/// `open` and ends before instruction `close` (so it holds `open..close`).
#[derive(Debug, Clone, Copy)]
struct Construct {
    kind: Kind,
    label: Label,
    open: usize,
    close: usize,
}

/// What a function needs from the module around it, when it is part of a
/// program with linear memory ([`program_module`]).
pub struct Memory<'a> {
    /// The address of the start of `Symbol::Rodata`'s bytes.
    pub rodata: u32,
    /// The address of the start of `Symbol::Data`'s bytes.
    pub data: u32,
    /// The function indices of the helpers that make a system call.
    pub helpers: Helpers,
    /// The type index of a call through a function value that passes
    /// this many arguments.
    pub indirect_type: &'a dyn Fn(u32) -> u32,
}

/// The module's global that counts how many more calls may nest
/// ([`Inst::Enter`]).
pub const DEPTH_GLOBAL: u32 = 0;
/// The module's global that holds a second result ([`Inst::ReturnPair`]).
pub const SECOND_GLOBAL: u32 = 1;

/// The function indices of the helpers [`Inst::Syscall`] calls, each
/// present when the module defines it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Helpers {
    /// `write(fd, buf, count)`: Linux's call, by `fd_write`.
    pub write: Option<u32>,
    /// `mmap(length)`: fresh zeroed pages, by `memory.grow`.
    pub mmap: Option<u32>,
    /// The import `proc_exit`.
    pub exit: Option<u32>,
    /// `read(fd, buf, count)`: Linux's call, by `fd_read`.
    pub read: Option<u32>,
    /// `clock_gettime(clock, tp)`: a `struct timespec` from
    /// `clock_time_get`'s nanoseconds.
    pub clock: Option<u32>,
    /// The imports `random_get`, `args_sizes_get`, `args_get`,
    /// `environ_sizes_get` and `environ_get`, which a call reaches
    /// directly: its two addresses as 32-bit values, and the result `0`
    /// or the negative `errno`.
    pub random: Option<u32>,
    pub args_sizes: Option<u32>,
    pub args: Option<u32>,
    pub environ_sizes: Option<u32>,
    pub environ: Option<u32>,
    /// The file and directory imports (ticket #980), reached the same way.
    pub files: Files,
}

/// The function indices of the WASI file and directory imports.
#[derive(Debug, Clone, Copy, Default)]
pub struct Files {
    pub path_open: Option<u32>,
    pub fd_close: Option<u32>,
    pub fd_readdir: Option<u32>,
    pub path_create_directory: Option<u32>,
    pub path_remove_directory: Option<u32>,
    pub path_unlink_file: Option<u32>,
    pub fd_filestat_get: Option<u32>,
    pub fd_filestat_set_size: Option<u32>,
    pub path_rename: Option<u32>,
    pub fd_prestat_get: Option<u32>,
    pub fd_prestat_dir_name: Option<u32>,
    pub fd_sync: Option<u32>,
    pub path_filestat_get: Option<u32>,
}

/// WASI's `errno` `NOTTY`.
const ENOTTY: u32 = 59;

/// A call of the WASI import `function` with `args`, which are 32-bit
/// addresses or sizes: its result is `0` or the negative `errno`, as a
/// word.
fn wasi_call(code: &mut Vec<u8>, function: Option<u32>, args: &[Temp]) {
    wasi_call_typed(code, function, args, &[])
}

/// `wasi_call` where the arguments at the positions `wide` are 64-bit
/// (WASI's `filesize`, `rights` and `dircookie`) and stay words.
fn wasi_call_typed(code: &mut Vec<u8>, function: Option<u32>, args: &[Temp], wide: &[usize]) {
    constant(code, 0);
    for (at, arg) in args.iter().enumerate() {
        get(code, *arg);
        if !wide.contains(&at) {
            code.push(I32_WRAP_I64);
        }
    }
    #[expect(
        clippy::expect_used,
        reason = "every caller passes `Some`: a match guard checked that the helper exists, or the import is named in place"
    )]
    wasm::call(code, function.expect("checked"));
    code.push(I64_EXTEND_I32_U);
    code.push(I64_SUB);
}

/// The import behind the file or directory call `number` given `count`
/// arguments, and which of its arguments are 64-bit, when the module
/// has it.
fn file_call(number: u16, count: usize, files: Files) -> Option<(u32, &'static [usize])> {
    let (function, arity, wide): (Option<u32>, usize, &'static [usize]) = match number {
        PATH_OPEN => (files.path_open, 9, &[5, 6]),
        FD_CLOSE => (files.fd_close, 1, &[]),
        FD_READDIR => (files.fd_readdir, 5, &[3]),
        PATH_CREATE_DIRECTORY => (files.path_create_directory, 3, &[]),
        PATH_REMOVE_DIRECTORY => (files.path_remove_directory, 3, &[]),
        PATH_UNLINK_FILE => (files.path_unlink_file, 3, &[]),
        FD_FILESTAT_GET => (files.fd_filestat_get, 2, &[]),
        FD_FILESTAT_SET_SIZE => (files.fd_filestat_set_size, 2, &[1]),
        PATH_RENAME => (files.path_rename, 6, &[]),
        FD_PRESTAT_GET => (files.fd_prestat_get, 2, &[]),
        FD_PRESTAT_DIR_NAME => (files.fd_prestat_dir_name, 3, &[]),
        FD_SYNC => (files.fd_sync, 1, &[]),
        PATH_FILESTAT_GET => (files.path_filestat_get, 5, &[]),
        _ => return None,
    };
    (arity == count)
        .then_some(())
        .and(function)
        .map(|f| (f, wide))
}

/// Lower `function`, which uses no linear memory and no system call.
/// `index_of` gives the WebAssembly function index of each IR function a
/// call reaches.
pub fn lower_function(
    function: &ir::Function,
    index_of: &dyn Fn(FnId) -> u32,
) -> Result<Lowered, FlowError> {
    lower_in(function, index_of, None)
}

/// Lower `function` as part of a program with linear memory.
pub fn lower_in(
    function: &ir::Function,
    index_of: &dyn Fn(FnId) -> u32,
    memory: Option<&Memory<'_>>,
) -> Result<Lowered, FlowError> {
    let malformed = |what: String| FlowError::Malformed {
        function: function.name.clone(),
        what,
    };
    if function.params > 1000 {
        return Err(FlowError::Unsupported {
            function: function.name.clone(),
            inst: format!("{} parameters", function.params),
            why: "is more than a WebAssembly function can take",
        });
    }
    let constructs = structure(function)?;
    // The scratch local that a checked operation computes into.
    let scratch = function.temps.max(function.params);
    let mut positions = vec![None; function.labels as usize];
    for (i, inst) in function.insts.iter().enumerate() {
        if let Inst::Label(label) = inst {
            positions[*label as usize] = Some(i);
        }
    }

    let mut ops = Vec::new();
    let mut open: Vec<Construct> = Vec::new();
    let at = |open: &[Construct], kind: Kind, label: Label| -> Option<u32> {
        open.iter()
            .rev()
            .position(|c| c.kind == kind && c.label == label)
            .map(|p| p as u32)
    };
    for i in 0..=function.insts.len() {
        while open.last().is_some_and(|c| c.close == i) {
            open.pop();
            ops.push(Op::End);
        }
        if open.last().is_some_and(|c| c.close < i) {
            return Err(malformed("blocks and loops do not nest".into()));
        }
        let mut starting: Vec<&Construct> = constructs.iter().filter(|c| c.open == i).collect();
        starting.sort_by_key(|c| (std::cmp::Reverse(c.close), c.kind == Kind::Loop, c.label));
        for c in starting {
            ops.push(match c.kind {
                Kind::Block => Op::Block,
                Kind::Loop => Op::Loop,
            });
            open.push(*c);
        }
        let Some(inst) = function.insts.get(i) else {
            break;
        };
        let depth_of = |open: &[Construct], label: Label| -> Result<u32, FlowError> {
            let target = positions
                .get(label as usize)
                .copied()
                .flatten()
                .ok_or_else(|| {
                    malformed(format!("a jump to label {label}, which is not placed"))
                })?;
            let kind = if target > i { Kind::Block } else { Kind::Loop };
            at(open, kind, label)
                .ok_or_else(|| malformed(format!("no open construct for label {label}")))
        };
        let mut place = |label| depth_of(&open, label);
        emit(
            function, inst, scratch, index_of, memory, &mut ops, &mut place,
        )?;
    }
    // Nothing falls off the end: a function ends in `return` or a jump,
    // but WebAssembly's validator wants the end to be unreachable.
    ops.push(Op::Unreachable);
    let locals = scratch + 1 - function.params;
    Ok(Lowered {
        params: function.params,
        locals,
        ops,
    })
}

/// The blocks and loops of `function`, nested.
fn structure(function: &ir::Function) -> Result<Vec<Construct>, FlowError> {
    let malformed = |what: String| FlowError::Malformed {
        function: function.name.clone(),
        what,
    };
    let labels = function.labels as usize;
    let mut position: Vec<Option<usize>> = vec![None; labels];
    for (i, inst) in function.insts.iter().enumerate() {
        if let Inst::Label(label) = inst {
            let slot = position
                .get_mut(*label as usize)
                .ok_or_else(|| malformed(format!("label {label} is past the function's labels")))?;
            if slot.replace(i).is_some() {
                return Err(malformed(format!("label {label} is placed twice")));
            }
        }
    }
    let mut first_forward: Vec<Option<usize>> = vec![None; labels];
    let mut last_backward: Vec<Option<usize>> = vec![None; labels];
    for (i, inst) in function.insts.iter().enumerate() {
        let Some(target) = inst.target() else {
            continue;
        };
        let Some(at) = position.get(target as usize).copied().flatten() else {
            return Err(malformed(format!(
                "a jump to label {target}, which is not placed"
            )));
        };
        let slot = if at > i {
            &mut first_forward[target as usize]
        } else {
            &mut last_backward[target as usize]
        };
        if at > i {
            *slot = Some(slot.map_or(i, |first| first.min(i)));
        } else {
            *slot = Some(slot.map_or(i, |last| last.max(i)));
        }
    }
    let mut constructs = Vec::new();
    for label in 0..labels {
        let Some(at) = position[label] else {
            continue;
        };
        if let Some(first) = first_forward[label] {
            constructs.push(Construct {
                kind: Kind::Block,
                label: label as Label,
                open: first,
                close: at,
            });
        }
        if let Some(last) = last_backward[label] {
            constructs.push(Construct {
                kind: Kind::Loop,
                label: label as Label,
                open: at,
                close: last + 1,
            });
        }
    }
    // Make them nest: where two cross, move the one that can. A block's
    // start and a loop's end are free; a block's end and a loop's start
    // are the label's place.
    loop {
        let mut changed = false;
        for a in 0..constructs.len() {
            for b in 0..constructs.len() {
                let (outer, inner) = (constructs[a], constructs[b]);
                let crossing = outer.open < inner.open
                    && inner.open < outer.close
                    && outer.close < inner.close;
                if !crossing {
                    continue;
                }
                match (outer.kind, inner.kind) {
                    (Kind::Block, Kind::Block) | (Kind::Loop, Kind::Block) => {
                        constructs[b].open = outer.open;
                    }
                    (Kind::Loop, Kind::Loop) => constructs[a].close = inner.close,
                    (Kind::Block, Kind::Loop) => {
                        return Err(FlowError::Irreducible {
                            function: function.name.clone(),
                            label: inner.label,
                        });
                    }
                }
                changed = true;
            }
        }
        if !changed {
            return Ok(constructs);
        }
    }
}

// ---- Instructions --------------------------------------------------------------

const I64_CONST: u8 = 0x42;
const LOCAL_GET: u8 = 0x20;
const LOCAL_SET: u8 = 0x21;
const I64_EQZ: u8 = 0x50;
const I64_EQ: u8 = 0x51;
const I64_NE: u8 = 0x52;
const I64_LT_S: u8 = 0x53;
const I64_LT_U: u8 = 0x54;
const I64_GT_U: u8 = 0x56;
const I32_AND: u8 = 0x71;
const I64_ADD: u8 = 0x7c;
const I64_SUB: u8 = 0x7d;
const I64_MUL: u8 = 0x7e;
const I64_DIV_S: u8 = 0x7f;
const I64_DIV_U: u8 = 0x80;
const I64_REM_S: u8 = 0x81;
const I64_REM_U: u8 = 0x82;
const I64_AND: u8 = 0x83;
const I64_XOR: u8 = 0x85;
const I64_EXTEND_I32_U: u8 = 0xad;
const I32_WRAP_I64: u8 = 0xa7;
const F64_REINTERPRET_I64: u8 = 0xbf;
const I64_REINTERPRET_F64: u8 = 0xbd;
const F64_NE: u8 = 0x62;
const SELECT: u8 = 0x1b;
const IF: u8 = 0x04;
const ELSE: u8 = 0x05;
const END: u8 = 0x0b;
const I32_RESULT: u8 = 0x7f;

/// An operand: a temporary's local, or a constant.
#[derive(Clone, Copy)]
enum Operand {
    Temp(Temp),
    Imm(i64),
}

fn push(out: &mut Vec<u8>, operand: Operand) {
    match operand {
        Operand::Temp(t) => get(out, t),
        Operand::Imm(value) => constant(out, value),
    }
}

fn get(out: &mut Vec<u8>, temp: Temp) {
    out.push(LOCAL_GET);
    wasm::uleb(out, u64::from(temp));
}

fn set(out: &mut Vec<u8>, temp: Temp) {
    out.push(LOCAL_SET);
    wasm::uleb(out, u64::from(temp));
}

fn constant(out: &mut Vec<u8>, value: i64) {
    out.push(I64_CONST);
    wasm::sleb(out, value);
}

/// The `i64` comparison of `cond`, which leaves an `i32` flag.
fn compare_opcode(cond: Cond) -> u8 {
    match cond {
        Cond::Eq => 0x51,
        Cond::Ne => 0x52,
        Cond::Lt => 0x53,
        Cond::Below => 0x54,
        Cond::Gt => 0x55,
        Cond::Above => 0x56,
        Cond::Le => 0x57,
        Cond::BelowEq => 0x58,
        Cond::Ge => 0x59,
        Cond::AboveEq => 0x5a,
    }
}

fn binary_opcode(op: BinOp) -> u8 {
    match op {
        BinOp::Add => I64_ADD,
        BinOp::Sub => I64_SUB,
        BinOp::Mul => I64_MUL,
        BinOp::And => I64_AND,
        BinOp::Or => 0x84,
        BinOp::Xor => I64_XOR,
        BinOp::Shl => 0x86,
        BinOp::Sar => 0x87,
        BinOp::Shr => 0x88,
    }
}

/// Lower one instruction. `depth` gives the `br` depth of a label's
/// block or loop at this place.
fn emit(
    function: &ir::Function,
    inst: &Inst,
    scratch: Temp,
    index_of: &dyn Fn(FnId) -> u32,
    memory: Option<&Memory<'_>>,
    ops: &mut Vec<Op>,
    depth: &mut dyn FnMut(Label) -> Result<u32, FlowError>,
) -> Result<(), FlowError> {
    let mut code = Vec::new();
    let name: &'static str = match inst {
        Inst::Label(_) => return Ok(()),
        Inst::Const { dst, value } => {
            constant(&mut code, *value);
            set(&mut code, *dst);
            "const"
        }
        // The constant-time marks are for the native targets' own check;
        // the engine decides timing here (ADR 0047).
        Inst::Copy { dst, src } | Inst::Secret { dst, src } | Inst::Expose { dst, src } => {
            get(&mut code, *src);
            set(&mut code, *dst);
            "copy"
        }
        Inst::Binary { op, dst, lhs, rhs } => {
            get(&mut code, *lhs);
            get(&mut code, *rhs);
            code.push(binary_opcode(*op));
            set(&mut code, *dst);
            "binary"
        }
        Inst::BinaryImm { op, dst, lhs, imm } => {
            get(&mut code, *lhs);
            constant(&mut code, *imm);
            code.push(binary_opcode(*op));
            set(&mut code, *dst);
            "binary"
        }
        Inst::Compare {
            cond,
            dst,
            lhs,
            rhs,
        } => {
            get(&mut code, *lhs);
            get(&mut code, *rhs);
            code.push(compare_opcode(*cond));
            code.push(I64_EXTEND_I32_U);
            set(&mut code, *dst);
            "compare"
        }
        Inst::CompareImm {
            cond,
            dst,
            lhs,
            imm,
        } => {
            get(&mut code, *lhs);
            constant(&mut code, *imm);
            code.push(compare_opcode(*cond));
            code.push(I64_EXTEND_I32_U);
            set(&mut code, *dst);
            "compare"
        }
        Inst::Jump(label) => {
            ops.push(Op::Br(depth(*label)?));
            return Ok(());
        }
        Inst::JumpIfZero { cond, target } => {
            get(&mut code, *cond);
            code.push(I64_EQZ);
            ops.push(Op::Code("condition", code));
            ops.push(Op::BrIf(depth(*target)?));
            return Ok(());
        }
        Inst::Branch {
            cond,
            lhs,
            rhs,
            target,
        } => {
            get(&mut code, *lhs);
            get(&mut code, *rhs);
            code.push(compare_opcode(*cond));
            ops.push(Op::Code("condition", code));
            ops.push(Op::BrIf(depth(*target)?));
            return Ok(());
        }
        Inst::BranchImm {
            cond,
            lhs,
            imm,
            target,
        } => {
            get(&mut code, *lhs);
            constant(&mut code, *imm);
            code.push(compare_opcode(*cond));
            ops.push(Op::Code("condition", code));
            ops.push(Op::BrIf(depth(*target)?));
            return Ok(());
        }
        Inst::Arith {
            op,
            int,
            dst,
            lhs,
            rhs,
            overflow,
        } => {
            let before =
                checked_before(*op, *int, Operand::Temp(*lhs), Operand::Temp(*rhs), scratch);
            ops.push(Op::Code("arith", before));
            ops.push(Op::BrIf(depth(*overflow)?));
            let mut after = Vec::new();
            checked_after(
                *op,
                *int,
                Operand::Temp(*lhs),
                Operand::Temp(*rhs),
                *dst,
                scratch,
                &mut after,
            );
            ops.push(Op::Code("arith", after));
            return Ok(());
        }
        Inst::ArithImm {
            op,
            int,
            dst,
            lhs,
            imm,
            overflow,
        } => {
            let before =
                checked_before(*op, *int, Operand::Temp(*lhs), Operand::Imm(*imm), scratch);
            ops.push(Op::Code("arith", before));
            ops.push(Op::BrIf(depth(*overflow)?));
            let mut after = Vec::new();
            checked_after(
                *op,
                *int,
                Operand::Temp(*lhs),
                Operand::Imm(*imm),
                *dst,
                scratch,
                &mut after,
            );
            ops.push(Op::Code("arith", after));
            return Ok(());
        }
        Inst::Call { dst, callee, args } => {
            if args.len() > 1000 {
                return Err(FlowError::Unsupported {
                    function: function.name.clone(),
                    inst: format!("a call with {} arguments", args.len()),
                    why: "passes more than a WebAssembly function can take",
                });
            }
            for arg in args {
                get(&mut code, *arg);
            }
            code.push(0x10);
            wasm::uleb(&mut code, u64::from(index_of(*callee)));
            set(&mut code, *dst);
            "call"
        }
        Inst::Return(value) => {
            ops.push(Op::Code("value", {
                get(&mut code, *value);
                code
            }));
            ops.push(Op::Return);
            return Ok(());
        }
        Inst::Addr { dst, symbol }
            if memory.is_some()
                && !matches!(
                    symbol,
                    Symbol::Import(_) | Symbol::Embedded | Symbol::EmbeddedEnd
                ) =>
        {
            #[expect(
                clippy::expect_used,
                reason = "the match guard `memory.is_some()` holds"
            )]
            let memory = memory.expect("checked above");
            let at = match symbol {
                Symbol::Rodata(at) => i64::from(memory.rodata) + i64::from(*at),
                Symbol::Data(at) => i64::from(memory.data) + i64::from(*at),
                // A function value's code pointer is its slot in the
                // module's table: its id, past the empty slot 0.
                Symbol::Function(id) => *id as i64 + 1,
                #[expect(
                    clippy::unreachable,
                    reason = "the match guard of this arm excludes `Symbol::Import`, `Symbol::Embedded` and `Symbol::EmbeddedEnd`"
                )]
                Symbol::Import(_) | Symbol::Embedded | Symbol::EmbeddedEnd => {
                    unreachable!("guarded above")
                }
            };
            constant(&mut code, at);
            set(&mut code, *dst);
            "addr"
        }
        Inst::Load {
            width,
            dst,
            base,
            offset,
        } if memory.is_some() => {
            get(&mut code, *base);
            code.push(I32_WRAP_I64);
            let opcode = match width {
                Width::W8 => 0x31,
                Width::W16 => 0x33,
                Width::W32 => 0x35,
                Width::W64 => 0x29,
            };
            wasm::memory_access(&mut code, opcode, *offset);
            set(&mut code, *dst);
            "load"
        }
        Inst::Store {
            width,
            base,
            offset,
            src,
        } if memory.is_some() => {
            get(&mut code, *base);
            code.push(I32_WRAP_I64);
            get(&mut code, *src);
            let opcode = match width {
                Width::W8 => 0x3c,
                Width::W16 => 0x3d,
                Width::W32 => 0x3e,
                Width::W64 => 0x37,
            };
            wasm::memory_access(&mut code, opcode, *offset);
            "store"
        }
        Inst::CallIndirect { dst, target, args } if memory.is_some() => {
            #[expect(
                clippy::expect_used,
                reason = "the match guard `memory.is_some()` holds"
            )]
            let memory = memory.expect("checked above");
            if args.len() > 1000 {
                return Err(FlowError::Unsupported {
                    function: function.name.clone(),
                    inst: format!("a call with {} arguments", args.len()),
                    why: "passes more than a WebAssembly function can take",
                });
            }
            for arg in args {
                get(&mut code, *arg);
            }
            get(&mut code, *target);
            code.push(I32_WRAP_I64);
            wasm::call_indirect(&mut code, (memory.indirect_type)(args.len() as u32));
            set(&mut code, *dst);
            "call"
        }
        Inst::Syscall { dst, number, args } if memory.is_some() => {
            #[expect(
                clippy::expect_used,
                reason = "the match guard `memory.is_some()` holds"
            )]
            let helpers = memory.expect("checked above").helpers;
            // Linux x86_64's numbers: the IR is lowered for that target.
            match (*number, args.as_slice()) {
                // write(fd, buf, count)
                (1, [fd, buf, count]) if helpers.write.is_some() => {
                    for arg in [fd, buf, count] {
                        get(&mut code, *arg);
                    }
                    #[expect(
                        clippy::expect_used,
                        reason = "the arm's guard checked that the `write` helper exists"
                    )]
                    wasm::call(&mut code, helpers.write.expect("checked"));
                    set(&mut code, *dst);
                }
                // mmap(addr, length, ...): fresh pages, wherever they are.
                (9, [_, length, ..]) if helpers.mmap.is_some() => {
                    get(&mut code, *length);
                    #[expect(
                        clippy::expect_used,
                        reason = "the arm's guard checked that the `mmap` helper exists"
                    )]
                    wasm::call(&mut code, helpers.mmap.expect("checked"));
                    set(&mut code, *dst);
                }
                // munmap: the pages stay with the module (a WebAssembly
                // memory only grows), which `std.rt` reuses.
                (11, _) => {
                    constant(&mut code, 0);
                    set(&mut code, *dst);
                }
                // read(fd, buf, count)
                (0, [fd, buf, count]) if helpers.read.is_some() => {
                    for arg in [fd, buf, count] {
                        get(&mut code, *arg);
                    }
                    #[expect(
                        clippy::expect_used,
                        reason = "the arm's guard checked that the `read` helper exists"
                    )]
                    wasm::call(&mut code, helpers.read.expect("checked"));
                    set(&mut code, *dst);
                }
                // clock_gettime(clock, tp)
                (228, [clock, tp]) if helpers.clock.is_some() => {
                    get(&mut code, *clock);
                    get(&mut code, *tp);
                    #[expect(
                        clippy::expect_used,
                        reason = "the arm's guard checked that the `clock` helper exists"
                    )]
                    wasm::call(&mut code, helpers.clock.expect("checked"));
                    set(&mut code, *dst);
                }
                // getrandom(buf, length, flags): `random_get(buf, length)`.
                (318, [buf, length, ..]) if helpers.random.is_some() => {
                    wasi_call(&mut code, helpers.random, &[*buf, *length]);
                    set(&mut code, *dst);
                }
                (ARGS_SIZES_GET, [count, size]) if helpers.args_sizes.is_some() => {
                    wasi_call(&mut code, helpers.args_sizes, &[*count, *size]);
                    set(&mut code, *dst);
                }
                (ARGS_GET, [argv, buf]) if helpers.args.is_some() => {
                    wasi_call(&mut code, helpers.args, &[*argv, *buf]);
                    set(&mut code, *dst);
                }
                (ENVIRON_SIZES_GET, [count, size]) if helpers.environ_sizes.is_some() => {
                    wasi_call(&mut code, helpers.environ_sizes, &[*count, *size]);
                    set(&mut code, *dst);
                }
                (ENVIRON_GET, [environ, buf]) if helpers.environ.is_some() => {
                    wasi_call(&mut code, helpers.environ, &[*environ, *buf]);
                    set(&mut code, *dst);
                }
                // ioctl(fd, request, arg): the only request `std.rt` makes
                // asks whether a descriptor is a terminal, and none is
                // here: `ENOTTY`.
                (16, _) => {
                    constant(&mut code, -i64::from(ENOTTY));
                    set(&mut code, *dst);
                }
                // exit_group(status)
                (231, [status]) if helpers.exit.is_some() => {
                    get(&mut code, *status);
                    code.push(I32_WRAP_I64);
                    #[expect(
                        clippy::expect_used,
                        reason = "the arm's guard checked that the `exit` helper exists"
                    )]
                    wasm::call(&mut code, helpers.exit.expect("checked"));
                    constant(&mut code, 0);
                    set(&mut code, *dst);
                }
                // The file and directory calls: one import each, with the
                // intrinsic's arguments as the import's.
                _ => match file_call(*number, args.len(), helpers.files) {
                    Some((import, wide)) => {
                        wasi_call_typed(&mut code, Some(import), args, wide);
                        set(&mut code, *dst);
                    }
                    None => return Err(unsupported(function, inst)),
                },
            }
            "syscall"
        }
        Inst::Enter { exhausted } if memory.is_some() => {
            wasm::global_get(&mut code, DEPTH_GLOBAL);
            code.push(I64_EQZ);
            ops.push(Op::Code("condition", code));
            ops.push(Op::BrIf(depth(*exhausted)?));
            let mut count = Vec::new();
            wasm::global_get(&mut count, DEPTH_GLOBAL);
            constant(&mut count, 1);
            count.push(I64_SUB);
            wasm::global_set(&mut count, DEPTH_GLOBAL);
            ops.push(Op::Code("enter", count));
            return Ok(());
        }
        Inst::Leave if memory.is_some() => {
            wasm::global_get(&mut code, DEPTH_GLOBAL);
            constant(&mut code, 1);
            code.push(I64_ADD);
            wasm::global_set(&mut code, DEPTH_GLOBAL);
            "leave"
        }
        Inst::Depth { dst } if memory.is_some() => {
            wasm::global_get(&mut code, DEPTH_GLOBAL);
            set(&mut code, *dst);
            "depth"
        }
        Inst::ReturnPair { value, second } if memory.is_some() => {
            get(&mut code, *second);
            wasm::global_set(&mut code, SECOND_GLOBAL);
            get(&mut code, *value);
            ops.push(Op::Code("value", code));
            ops.push(Op::Return);
            return Ok(());
        }
        Inst::Second { dst } if memory.is_some() => {
            wasm::global_get(&mut code, SECOND_GLOBAL);
            set(&mut code, *dst);
            "second"
        }
        Inst::Float { op, dst, lhs, rhs } => {
            get(&mut code, *lhs);
            code.push(F64_REINTERPRET_I64);
            match op {
                FloatOp::Canonical => {}
                FloatOp::Sqrt => code.push(0x9f),
                other => {
                    get(&mut code, *rhs);
                    code.push(F64_REINTERPRET_I64);
                    code.push(match other {
                        FloatOp::Add => 0xa0,
                        FloatOp::Sub => 0xa1,
                        FloatOp::Mul => 0xa2,
                        _ => 0xa3,
                    });
                }
            }
            // A NaN result is the canonical NaN, whatever the engine made.
            code.push(I64_REINTERPRET_F64);
            set(&mut code, scratch);
            constant(&mut code, ir::CANONICAL_NAN as i64);
            get(&mut code, scratch);
            get(&mut code, scratch);
            code.push(F64_REINTERPRET_I64);
            get(&mut code, scratch);
            code.push(F64_REINTERPRET_I64);
            code.push(F64_NE);
            code.push(SELECT);
            set(&mut code, *dst);
            "float"
        }
        Inst::FloatCompare {
            cond,
            dst,
            lhs,
            rhs,
        } => {
            get(&mut code, *lhs);
            code.push(F64_REINTERPRET_I64);
            get(&mut code, *rhs);
            code.push(F64_REINTERPRET_I64);
            code.push(match cond {
                FloatCond::Eq => 0x61,
                FloatCond::Ne => F64_NE,
                FloatCond::Lt => 0x63,
                FloatCond::Le => 0x65,
            });
            code.push(I64_EXTEND_I32_U);
            set(&mut code, *dst);
            "compare"
        }
        other => return Err(unsupported(function, other)),
    };
    ops.push(Op::Code(name, code));
    Ok(())
}

/// Why an instruction is not lowered yet.
fn unsupported(function: &ir::Function, inst: &Inst) -> FlowError {
    let why = match inst {
        Inst::Addr { .. } | Inst::Load { .. } | Inst::Store { .. } => {
            "needs linear memory, which the wasm32 backend does not have yet"
        }
        Inst::Syscall { .. } | Inst::LibCall { .. } => {
            "needs a system call that the wasm32 backend does not make yet (the standard streams, the clock, random bytes, arguments and the environment, mmap, munmap and exit are the only ones)"
        }
        Inst::CallIndirect { .. } => "calls a function value, outside a program's module",
        Inst::Enter { .. } | Inst::Leave | Inst::Depth { .. } => {
            "counts the depth of calls in a global, which only a program's module has"
        }
        Inst::ReturnPair { .. } | Inst::Second { .. } => {
            "gives a second result in a global, which only a program's module has"
        }
        Inst::CallOnStack { .. } | Inst::EntrySp { .. } => {
            "belongs to a native entry point, which the wasm32 backend does not have"
        }
        _ => "is not lowered by the wasm32 backend",
    };
    let text = format!("{inst:?}");
    let mut name = text
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or("")
        .to_string();
    if let Inst::Syscall { number, .. } = inst {
        name = format!("Syscall {number}");
    }
    FlowError::Unsupported {
        function: function.name.clone(),
        inst: name,
        why,
    }
}

/// The code of a checked operation up to its overflow test: it leaves
/// the `i32` flag that says the result does not fit `int`, with the
/// result (when it is known to be safe to compute) in `scratch`.
fn checked_before(op: Arith, int: IntKind, lhs: Operand, rhs: Operand, scratch: Temp) -> Vec<u8> {
    let mut out = Vec::new();
    let word_op = |op: Arith| match (op, int.signed) {
        (Arith::Add, _) => I64_ADD,
        (Arith::Sub, _) => I64_SUB,
        (Arith::Mul, _) => I64_MUL,
        (Arith::Div, true) => I64_DIV_S,
        (Arith::Div, false) => I64_DIV_U,
        (Arith::Rem, true) => I64_REM_S,
        (Arith::Rem, false) => I64_REM_U,
    };
    if int.bits == 64 {
        match (op, int.signed) {
            (Arith::Add | Arith::Sub | Arith::Mul, signed) => {
                push(&mut out, lhs);
                push(&mut out, rhs);
                out.push(word_op(op));
                set(&mut out, scratch);
                match (op, signed) {
                    (Arith::Add, true) => {
                        // Both operands have the sign the sum lacks.
                        push(&mut out, lhs);
                        get(&mut out, scratch);
                        out.push(I64_XOR);
                        push(&mut out, rhs);
                        get(&mut out, scratch);
                        out.push(I64_XOR);
                        out.push(I64_AND);
                        constant(&mut out, 0);
                        out.push(I64_LT_S);
                    }
                    (Arith::Add, false) => {
                        // A carry: the sum wrapped below an operand.
                        get(&mut out, scratch);
                        push(&mut out, lhs);
                        out.push(I64_LT_U);
                    }
                    (Arith::Sub, true) => {
                        // The operands differ in sign, and so do the
                        // minuend and the difference.
                        push(&mut out, lhs);
                        push(&mut out, rhs);
                        out.push(I64_XOR);
                        push(&mut out, lhs);
                        get(&mut out, scratch);
                        out.push(I64_XOR);
                        out.push(I64_AND);
                        constant(&mut out, 0);
                        out.push(I64_LT_S);
                    }
                    (Arith::Sub, false) => {
                        // A borrow.
                        push(&mut out, lhs);
                        push(&mut out, rhs);
                        out.push(I64_LT_U);
                    }
                    (_, true) => {
                        // A product overflows when dividing it by one
                        // factor does not give the other, and for -1 when
                        // the other is the minimum (dividing would trap).
                        push(&mut out, lhs);
                        out.push(I64_EQZ);
                        out.extend([IF, I32_RESULT, 0x41, 0x00, ELSE]);
                        push(&mut out, lhs);
                        constant(&mut out, -1);
                        out.push(I64_EQ);
                        out.extend([IF, I32_RESULT]);
                        push(&mut out, rhs);
                        constant(&mut out, i64::MIN);
                        out.push(I64_EQ);
                        out.push(ELSE);
                        get(&mut out, scratch);
                        push(&mut out, lhs);
                        out.push(I64_DIV_S);
                        push(&mut out, rhs);
                        out.push(I64_NE);
                        out.extend([END, END]);
                    }
                    _ => {
                        // Unsigned: the product overflows when dividing it
                        // by a nonzero factor does not give the other.
                        push(&mut out, lhs);
                        out.push(I64_EQZ);
                        out.extend([IF, I32_RESULT, 0x41, 0x00, ELSE]);
                        get(&mut out, scratch);
                        push(&mut out, lhs);
                        out.push(I64_DIV_U);
                        push(&mut out, rhs);
                        out.push(I64_NE);
                        out.push(END);
                    }
                }
            }
            (Arith::Div, true) => {
                // MIN / -1 is the one quotient that overflows, and
                // WebAssembly traps on it.
                push(&mut out, lhs);
                constant(&mut out, i64::MIN);
                out.push(I64_EQ);
                push(&mut out, rhs);
                constant(&mut out, -1);
                out.push(I64_EQ);
                out.push(I32_AND);
            }
            // The rest cannot overflow.
            _ => out.extend([0x41, 0x00]),
        }
    } else {
        // A type narrower than a word: its values are extended words, so
        // the word operation cannot overflow or trap, and the result fits
        // when it is in the type's range.
        push(&mut out, lhs);
        push(&mut out, rhs);
        out.push(word_op(op));
        set(&mut out, scratch);
        get(&mut out, scratch);
        if int.signed {
            // Shift the range to start at 0 and compare as unsigned.
            constant(&mut out, 1 << (int.bits - 1));
            out.push(I64_ADD);
        }
        constant(&mut out, (1i64 << int.bits) - 1);
        out.push(I64_GT_U);
    }
    out
}

/// The code of a checked operation after its overflow test: it writes
/// `dst`.
fn checked_after(
    op: Arith,
    int: IntKind,
    lhs: Operand,
    rhs: Operand,
    dst: Temp,
    scratch: Temp,
    out: &mut Vec<u8>,
) {
    if int.bits == 64 && matches!(op, Arith::Div | Arith::Rem) {
        // Not computed before the test, which a trap would follow.
        push(out, lhs);
        push(out, rhs);
        out.push(match (op, int.signed) {
            (Arith::Div, true) => I64_DIV_S,
            (Arith::Div, false) => I64_DIV_U,
            (_, true) => I64_REM_S,
            (_, false) => I64_REM_U,
        });
    } else {
        get(out, scratch);
    }
    set(out, dst);
}

// ---- The module ----------------------------------------------------------------

/// How a module's `_start` runs the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// Call `function` with `args` and ignore what it returns.
    Run { function: FnId, args: Vec<i64> },
    /// Call `function` with `args` and exit with its result as the exit
    /// code (`proc_exit`).
    Exit { function: FnId, args: Vec<i64> },
}

/// A module of `functions`, each lowered, in the order given (a call's
/// callee is its index), with `exports` named, and `_start` as `start`
/// says. The module has one page of memory and no data: nothing here
/// reads or writes memory yet.
pub fn module(
    functions: &[ir::Function],
    exports: &[(&str, FnId)],
    start: &Start,
) -> Result<wasm::Module, FlowError> {
    let mut module = wasm::Module {
        pages: 1,
        ..wasm::Module::default()
    };
    if matches!(start, Start::Exit { .. }) {
        module.imports.push(Wasi::ProcExit);
    }
    let base = module.function_index(0);
    let index_of = move |id: FnId| base + id as u32;
    for (id, function) in functions.iter().enumerate() {
        let lowered = lower_function(function, &index_of)?;
        module.functions.push(wasm::Function {
            export: exports
                .iter()
                .find(|(_, export)| *export == id)
                .map(|(name, _)| (*name).to_string()),
            params: lowered.params,
            locals: lowered.locals,
            result: true,
            body: lowered.body(),
        });
    }
    let (function, args, exits) = match start {
        Start::Run { function, args } => (function, args, false),
        Start::Exit { function, args } => (function, args, true),
    };
    for arg in args {
        constant(&mut module.start, *arg);
    }
    wasm::call(&mut module.start, index_of(*function));
    if exits {
        // The low 32 bits of the result are the exit code.
        module.start.push(0xa7);
        let exit = module.index_of(Wasi::ProcExit);
        wasm::call(&mut module.start, exit);
    } else {
        wasm::drop_value(&mut module.start);
    }
    Ok(module)
}
