// SPDX-License-Identifier: Apache-2.0
//! The structured-control-flow pass of the `wasm32` backend (ADR 0047,
//! ticket #977): output-shape tests, golden bytes, a reference
//! interpreter of the IR compared with the module on generated
//! control-flow shapes, and the program-level refusals.
//!
//! Regenerate the goldens after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p oska-native --test wasm_control_flow`
//! and review the diff. Node 22 (`node:wasi`) runs the modules and the
//! tests skip that part without it; the pinned Wasmtime column is ticket
//! #982's.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use oska_native::ir::{Arith, BinOp, Cond, Function, Inst, IntKind};
use oska_native::wasm::{self, Wasi};
use oska_native::wasm_flow::{self, FlowError, Start};

// ---- Building IR ---------------------------------------------------------------

const I64: IntKind = IntKind {
    signed: true,
    bits: 64,
};

fn function(name: &str, params: u32, temps: u32, labels: u32, insts: Vec<Inst>) -> Function {
    Function {
        name: name.into(),
        params,
        temps,
        labels,
        insts,
        cold: 0,
    }
}

fn shape(f: &Function) -> String {
    wasm_flow::lower_function(f, &|id| id as u32)
        .expect("lowers")
        .shape()
}

/// `n = param; i = 0; while i < n { i += 1 }; return i`
fn counting_loop() -> Function {
    function(
        "count",
        1,
        3,
        3,
        vec![
            Inst::Const { dst: 1, value: 0 },
            Inst::Label(0),
            Inst::Branch {
                cond: Cond::Ge,
                lhs: 1,
                rhs: 0,
                target: 1,
            },
            Inst::ArithImm {
                op: Arith::Add,
                int: I64,
                dst: 1,
                lhs: 1,
                imm: 1,
                overflow: 2,
            },
            Inst::Jump(0),
            Inst::Label(1),
            Inst::Return(1),
            Inst::Label(2),
            Inst::Const { dst: 2, value: -1 },
            Inst::Return(2),
        ],
    )
}

/// Two nested loops over `a` and `b`, an early return from the inner one
/// when `i * j` reaches 12 and a break of both when `i + j` reaches 100:
/// `s` is returned, the number of pairs counted.
fn nested_loops_with_exits() -> Function {
    // temps: 0 a, 1 b, 2 i, 3 j, 4 s, 5 t
    function(
        "nested",
        2,
        6,
        6,
        vec![
            Inst::Const { dst: 4, value: 0 },
            Inst::Const { dst: 2, value: 0 },
            Inst::Label(0), // outer top
            Inst::Branch {
                cond: Cond::Ge,
                lhs: 2,
                rhs: 0,
                target: 1, // outer exit
            },
            Inst::Const { dst: 3, value: 0 },
            Inst::Label(2), // inner top
            Inst::Branch {
                cond: Cond::Ge,
                lhs: 3,
                rhs: 1,
                target: 3, // inner exit
            },
            Inst::Binary {
                op: BinOp::Mul,
                dst: 5,
                lhs: 2,
                rhs: 3,
            },
            Inst::BranchImm {
                cond: Cond::Ge,
                lhs: 5,
                imm: 12,
                target: 4, // early return
            },
            Inst::Binary {
                op: BinOp::Add,
                dst: 5,
                lhs: 2,
                rhs: 3,
            },
            Inst::BranchImm {
                cond: Cond::Ge,
                lhs: 5,
                imm: 100,
                target: 1, // break both loops
            },
            Inst::BinaryImm {
                op: BinOp::Add,
                dst: 4,
                lhs: 4,
                imm: 1,
            },
            Inst::BinaryImm {
                op: BinOp::Add,
                dst: 3,
                lhs: 3,
                imm: 1,
            },
            Inst::Jump(2),
            Inst::Label(3),
            Inst::BinaryImm {
                op: BinOp::Add,
                dst: 2,
                lhs: 2,
                imm: 1,
            },
            Inst::Jump(0),
            Inst::Label(1),
            Inst::Return(4),
            Inst::Label(4),
            Inst::BinaryImm {
                op: BinOp::Sub,
                dst: 4,
                lhs: 4,
                imm: 1000,
            },
            Inst::Return(4),
        ],
    )
}

// ---- Output shapes -------------------------------------------------------------

#[test]
fn a_while_loop_is_a_loop_with_a_block_to_leave_it() {
    // The cold overflow block is the outermost; the exit block opens
    // inside the loop and ends where the loop does: `br_if 0` leaves it,
    // `br 1` goes to the top, and `br_if 2` is the overflow.
    assert_eq!(
        shape(&counting_loop()),
        "block loop block br_if 0 br_if 2 br 1 end end return end return unreachable"
    );
}

#[test]
fn an_if_else_is_two_nested_blocks_that_branch_forward() {
    // if p0 == 0 { return 1 } else { return 2 }, with a join.
    let f = function(
        "branches",
        1,
        3,
        2,
        vec![
            Inst::JumpIfZero { cond: 0, target: 0 },
            Inst::Const { dst: 1, value: 2 },
            Inst::Jump(1),
            Inst::Label(0),
            Inst::Const { dst: 1, value: 1 },
            Inst::Label(1),
            Inst::Return(1),
        ],
    );
    assert_eq!(
        shape(&f),
        "block block br_if 0 br 1 end end return unreachable"
    );
}

#[test]
fn a_loop_with_two_exits_and_an_early_return_nests_its_blocks_outside_it() {
    let shape = shape(&nested_loops_with_exits());
    // Every `br` and `br_if` is balanced against the structure, and the
    // blocks for the exits that leave a loop open before it.
    let mut depth = 0i32;
    for token in shape.split(' ') {
        match token {
            "block" | "loop" => depth += 1,
            "end" => depth -= 1,
            _ => {}
        }
        assert!(depth >= 0, "{shape}");
    }
    assert_eq!(depth, 0, "{shape}");
    assert_eq!(shape.matches("loop").count(), 2, "{shape}");
    assert!(shape.ends_with("return unreachable"), "{shape}");
    // The outer exit is one block that holds both loops.
    let first_loop = shape.find("loop").expect("a loop");
    assert!(shape[..first_loop].contains("block"), "{shape}");
}

#[test]
fn a_checked_operation_branches_to_a_cold_block_after_the_return() {
    let shape = shape(&counting_loop());
    let cold = shape.rfind("return").expect("a return");
    // The overflow block ends after the hot path's last `return` and the
    // cold code returns once more.
    assert!(shape[cold..].starts_with("return"), "{shape}");
    assert_eq!(shape.matches("return").count(), 2, "{shape}");
}

#[test]
fn a_call_is_one_step_with_no_structure() {
    let f = function(
        "caller",
        1,
        2,
        0,
        vec![
            Inst::Call {
                dst: 1,
                callee: 7,
                args: vec![0],
            },
            Inst::Return(1),
        ],
    );
    assert_eq!(shape(&f), "call return unreachable");
}

#[test]
fn a_jump_into_the_middle_of_a_loop_is_refused_as_an_internal_error() {
    let f = function(
        "two_entries",
        1,
        2,
        2,
        vec![
            Inst::JumpIfZero { cond: 0, target: 1 },
            Inst::Label(0),
            Inst::Const { dst: 1, value: 1 },
            Inst::Label(1),
            Inst::JumpIfZero { cond: 1, target: 0 },
            Inst::Return(1),
        ],
    );
    let err = wasm_flow::lower_function(&f, &|id| id as u32).expect_err("irreducible");
    assert!(matches!(err, FlowError::Irreducible { .. }), "{err:?}");
    let text = err.to_string();
    assert!(
        text.contains("internal error") && text.contains("two_entries"),
        "{text}"
    );
}

#[test]
fn memory_and_system_calls_are_refused_and_named() {
    let load = function(
        "reads",
        1,
        2,
        0,
        vec![
            Inst::Load {
                width: oska_native::ir::Width::W64,
                dst: 1,
                base: 0,
                offset: 0,
            },
            Inst::Return(1),
        ],
    );
    let err = wasm_flow::lower_function(&load, &|id| id as u32).expect_err("no memory yet");
    let text = err.to_string();
    assert!(
        text.contains("`reads`") && text.contains("Load") && text.contains("linear memory"),
        "{text}"
    );
    let syscall = function(
        "calls_the_os",
        0,
        1,
        0,
        vec![
            Inst::Syscall {
                dst: 0,
                number: 1,
                args: vec![],
            },
            Inst::Return(0),
        ],
    );
    let text = wasm_flow::lower_function(&syscall, &|id| id as u32)
        .expect_err("no system calls yet")
        .to_string();
    assert!(text.contains("Syscall"), "{text}");
}

// ---- Golden bytes --------------------------------------------------------------

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn check_golden(name: &str, bytes: &[u8]) {
    let golden = golden_dir().join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden_dir()).expect("a golden directory");
        std::fs::write(&golden, bytes).expect("write the golden");
    }
    let expected = std::fs::read(&golden).unwrap_or_else(|_| panic!("{name} should exist"));
    assert!(bytes == expected, "the module differs from {name}");
}

#[test]
fn a_counting_loop_matches_its_golden_bytes() {
    let module = wasm_flow::module(
        &[counting_loop()],
        &[("count", 0)],
        &Start::Exit {
            function: 0,
            args: vec![7],
        },
    )
    .expect("lowers");
    check_golden("flow_count.wasm", &wasm::encode(&module));
}

#[test]
fn nested_loops_with_exits_match_their_golden_bytes() {
    let module = wasm_flow::module(
        &[nested_loops_with_exits()],
        &[("nested", 0)],
        &Start::Run {
            function: 0,
            args: vec![5, 5],
        },
    )
    .expect("lowers");
    check_golden("flow_nested.wasm", &wasm::encode(&module));
}

// ---- A WASI engine -------------------------------------------------------------

const RUNNER: &str = r#"const fs = require('node:fs');
const { WASI } = require('node:wasi');
const [mode, file, calls] = process.argv.slice(2);
const bytes = fs.readFileSync(file);
if (!WebAssembly.validate(bytes)) { console.error('invalid'); process.exit(3); }
const wasi = new WASI({ version: 'preview1', args: [], env: {} });
const inst = new WebAssembly.Instance(new WebAssembly.Module(bytes), wasi.getImportObject());
if (mode === 'start') {
  console.log(String(wasi.start(inst)));
} else {
  for (const line of fs.readFileSync(calls, 'utf8').split('\n').filter(Boolean)) {
    const [name, ...args] = line.split(' ');
    console.log(String(BigInt.asIntN(64, inst.exports[name](...args.map(BigInt)))));
  }
}
"#;

fn node(case: &str, mode: &str, wasm: &[u8], calls: &str) -> Option<Vec<String>> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("wasm_control_flow")
        .join(case);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    std::fs::write(dir.join("m.wasm"), wasm).expect("write the module");
    std::fs::write(dir.join("run.cjs"), RUNNER).expect("write the script");
    std::fs::write(dir.join("calls.txt"), calls).expect("write the calls");
    let out = match Command::new("node")
        .arg("--no-warnings")
        .arg(dir.join("run.cjs"))
        .arg(mode)
        .arg(dir.join("m.wasm"))
        .arg(dir.join("calls.txt"))
        .output()
    {
        Ok(out) => out,
        Err(_) => {
            eprintln!("node is not installed: skipping");
            return None;
        }
    };
    assert!(
        out.status.success(),
        "node: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect(),
    )
}

#[test]
fn the_exit_code_is_the_functions_result() {
    let module = wasm_flow::module(
        &[counting_loop()],
        &[],
        &Start::Exit {
            function: 0,
            args: vec![7],
        },
    )
    .expect("lowers");
    assert_eq!(module.sorted_imports(), [Wasi::ProcExit]);
    if let Some(out) = node("exit", "start", &wasm::encode(&module), "") {
        assert_eq!(out, ["7"]);
    }
}

#[test]
fn nested_loops_early_returns_and_overflow_run_on_a_wasi_engine() {
    let functions = [counting_loop(), nested_loops_with_exits()];
    let module = wasm_flow::module(
        &functions,
        &[("count", 0), ("nested", 1)],
        &Start::Run {
            function: 0,
            args: vec![0],
        },
    )
    .expect("lowers");
    let calls = "count 0\ncount 9\nnested 3 3\nnested 5 5\nnested 2 1\nnested 0 4\n";
    let Some(out) = node("nested", "calls", &wasm::encode(&module), calls) else {
        return;
    };
    // 3x3 stays under 12: nine pairs. 5x5 returns early at i*j = 12
    // (i = 3, j = 4) after 3*5 + 4 = 19 pairs, less 1000.
    assert_eq!(out, ["0", "9", "9", "-981", "2", "0"]);
}

// ---- A reference interpreter, and generated shapes -------------------------------

/// What the IR means, for the subset the pass lowers: the result of
/// calling `functions[id]` with `args`. A checked operation that does not
/// fit jumps to its overflow label.
fn interpret(functions: &[Function], id: usize, args: &[i64]) -> i64 {
    let f = &functions[id];
    let mut temps = vec![0i64; f.temps as usize];
    temps[..args.len()].copy_from_slice(args);
    let at = |label: u32| {
        f.insts
            .iter()
            .position(|i| *i == Inst::Label(label))
            .expect("a placed label")
    };
    let holds = |cond: Cond, a: i64, b: i64| match cond {
        Cond::Eq => a == b,
        Cond::Ne => a != b,
        Cond::Lt => a < b,
        Cond::Le => a <= b,
        Cond::Gt => a > b,
        Cond::Ge => a >= b,
        Cond::Below => (a as u64) < (b as u64),
        Cond::BelowEq => (a as u64) <= (b as u64),
        Cond::Above => (a as u64) > (b as u64),
        Cond::AboveEq => (a as u64) >= (b as u64),
    };
    let checked = |op: Arith, int: IntKind, a: i64, b: i64| -> Option<i64> {
        let (a, b) = if int.signed {
            (i128::from(a), i128::from(b))
        } else {
            (i128::from(a as u64), i128::from(b as u64))
        };
        let r = match op {
            Arith::Add => a + b,
            Arith::Sub => a - b,
            Arith::Mul => a.checked_mul(b)?,
            Arith::Div => a / b,
            Arith::Rem => a % b,
        };
        let (lo, hi) = if int.signed {
            (-(1i128 << (int.bits - 1)), (1i128 << (int.bits - 1)) - 1)
        } else {
            (0, (1i128 << int.bits) - 1)
        };
        (lo <= r && r <= hi).then_some(r as i64)
    };
    let mut pc = 0;
    for _ in 0..1_000_000 {
        let inst = &f.insts[pc];
        pc += 1;
        match inst {
            Inst::Label(_) => {}
            Inst::Const { dst, value } => temps[*dst as usize] = *value,
            Inst::Copy { dst, src } => temps[*dst as usize] = temps[*src as usize],
            Inst::Binary { op, dst, lhs, rhs } => {
                temps[*dst as usize] = binary(*op, temps[*lhs as usize], temps[*rhs as usize]);
            }
            Inst::BinaryImm { op, dst, lhs, imm } => {
                temps[*dst as usize] = binary(*op, temps[*lhs as usize], *imm);
            }
            Inst::Compare {
                cond,
                dst,
                lhs,
                rhs,
            } => {
                temps[*dst as usize] =
                    i64::from(holds(*cond, temps[*lhs as usize], temps[*rhs as usize]));
            }
            Inst::CompareImm {
                cond,
                dst,
                lhs,
                imm,
            } => {
                temps[*dst as usize] = i64::from(holds(*cond, temps[*lhs as usize], *imm));
            }
            Inst::Jump(l) => pc = at(*l),
            Inst::JumpIfZero { cond, target } => {
                if temps[*cond as usize] == 0 {
                    pc = at(*target);
                }
            }
            Inst::Branch {
                cond,
                lhs,
                rhs,
                target,
            } => {
                if holds(*cond, temps[*lhs as usize], temps[*rhs as usize]) {
                    pc = at(*target);
                }
            }
            Inst::BranchImm {
                cond,
                lhs,
                imm,
                target,
            } => {
                if holds(*cond, temps[*lhs as usize], *imm) {
                    pc = at(*target);
                }
            }
            Inst::Arith {
                op,
                int,
                dst,
                lhs,
                rhs,
                overflow,
            } => match checked(*op, *int, temps[*lhs as usize], temps[*rhs as usize]) {
                Some(r) => temps[*dst as usize] = r,
                None => pc = at(*overflow),
            },
            Inst::ArithImm {
                op,
                int,
                dst,
                lhs,
                imm,
                overflow,
            } => match checked(*op, *int, temps[*lhs as usize], *imm) {
                Some(r) => temps[*dst as usize] = r,
                None => pc = at(*overflow),
            },
            Inst::Call { dst, callee, args } => {
                let values: Vec<i64> = args.iter().map(|a| temps[*a as usize]).collect();
                temps[*dst as usize] = interpret(functions, *callee, &values);
            }
            Inst::Return(v) => return temps[*v as usize],
            other => panic!("the reference interpreter does not run {other:?}"),
        }
    }
    panic!("`{}` did not stop", f.name);
}

fn binary(op: BinOp, a: i64, b: i64) -> i64 {
    match op {
        BinOp::Add => a.wrapping_add(b),
        BinOp::Sub => a.wrapping_sub(b),
        BinOp::Mul => a.wrapping_mul(b),
        BinOp::And => a & b,
        BinOp::Or => a | b,
        BinOp::Xor => a ^ b,
        BinOp::Shl => a.wrapping_shl((b & 63) as u32),
        BinOp::Shr => ((a as u64) >> (b & 63)) as i64,
        BinOp::Sar => a >> (b & 63),
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Random structured code lowered the way the backend lowers `if`,
/// `while`, `loop`, `break`, `continue`, `return` and checked arithmetic:
/// labels and jumps, forward and backward, with exits out of several
/// loops, early returns and cold blocks after the last `return`. Every
/// loop spends fuel, so the code stops, and a function calls only the
/// ones before it.
struct Gen<'a> {
    rng: Rng,
    insts: Vec<Inst>,
    labels: u32,
    temps: u32,
    /// The loops around the code: where `continue` and `break` go.
    loops: Vec<(u32, u32)>,
    callees: usize,
    fuel_exit: u32,
    overflow: u32,
    _functions: std::marker::PhantomData<&'a ()>,
}

const VARS: u32 = 4;
const FUEL: u32 = 2 + VARS;

impl Gen<'_> {
    fn label(&mut self) -> u32 {
        self.labels += 1;
        self.labels - 1
    }

    fn temp(&mut self) -> u32 {
        self.temps += 1;
        self.temps - 1
    }

    fn var(&mut self) -> u32 {
        self.rng.below(u64::from(2 + VARS)) as u32
    }

    /// A temporary holding `var` as a word of `int`: its low bits,
    /// sign- or zero-extended.
    fn extended(&mut self, var: u32, int: IntKind) -> u32 {
        if int.bits == 64 {
            return var;
        }
        let out = self.temp();
        if int.signed {
            let shift = i64::from(64 - int.bits);
            self.insts.push(Inst::BinaryImm {
                op: BinOp::Shl,
                dst: out,
                lhs: var,
                imm: shift,
            });
            self.insts.push(Inst::BinaryImm {
                op: BinOp::Sar,
                dst: out,
                lhs: out,
                imm: shift,
            });
        } else {
            let mask = self.temp();
            self.insts.push(Inst::Const {
                dst: mask,
                value: (1 << int.bits) - 1,
            });
            self.insts.push(Inst::Binary {
                op: BinOp::And,
                dst: out,
                lhs: var,
                rhs: mask,
            });
        }
        out
    }

    fn small(&mut self) -> i64 {
        self.rng.below(9) as i64 - 3
    }

    fn cond(&mut self) -> Cond {
        [
            Cond::Eq,
            Cond::Ne,
            Cond::Lt,
            Cond::Le,
            Cond::Gt,
            Cond::Ge,
            Cond::Below,
            Cond::AboveEq,
        ][self.rng.below(8) as usize]
    }

    /// Jump to `target` when a random condition holds.
    fn jump_when(&mut self, target: u32, negate: bool) {
        let mut cond = self.cond();
        if negate {
            cond = cond.negated();
        }
        let lhs = self.var();
        match self.rng.below(4) {
            0 => {
                let rhs = self.var();
                self.insts.push(Inst::Branch {
                    cond,
                    lhs,
                    rhs,
                    target,
                });
            }
            1 => {
                let imm = self.small();
                self.insts.push(Inst::BranchImm {
                    cond,
                    lhs,
                    imm,
                    target,
                });
            }
            2 => {
                // `lhs cond imm` as a flag, then a jump on it.
                let flag = self.temp();
                let imm = self.small();
                self.insts.push(Inst::CompareImm {
                    cond,
                    dst: flag,
                    lhs,
                    imm,
                });
                self.insts.push(Inst::BranchImm {
                    cond: Cond::Ne,
                    lhs: flag,
                    imm: 0,
                    target,
                });
            }
            _ => {
                let flag = self.temp();
                let rhs = self.var();
                self.insts.push(Inst::Compare {
                    cond: cond.negated(),
                    dst: flag,
                    lhs,
                    rhs,
                });
                self.insts.push(Inst::JumpIfZero { cond: flag, target });
            }
        }
    }

    fn statement(&mut self, depth: u32) {
        match self.rng.below(if depth == 0 { 6 } else { 11 }) {
            0 | 1 => {
                let dst = 2 + self.rng.below(u64::from(VARS)) as u32;
                let lhs = self.var();
                let op = [
                    BinOp::Add,
                    BinOp::Sub,
                    BinOp::Mul,
                    BinOp::And,
                    BinOp::Or,
                    BinOp::Xor,
                    BinOp::Shl,
                    BinOp::Shr,
                    BinOp::Sar,
                ][self.rng.below(9) as usize];
                if self.rng.below(2) == 0 {
                    let rhs = self.var();
                    self.insts.push(Inst::Binary { op, dst, lhs, rhs });
                } else {
                    let imm = self.small();
                    self.insts.push(Inst::BinaryImm { op, dst, lhs, imm });
                }
            }
            2 => {
                // Checked arithmetic of a random type, to the overflow
                // block when it does not fit.
                let dst = 2 + self.rng.below(u64::from(VARS)) as u32;
                let (lhs, rhs) = (self.var(), self.var());
                let int = IntKind {
                    signed: self.rng.below(2) == 0,
                    bits: [8, 16, 32, 64][self.rng.below(4) as usize],
                };
                // The words of a narrow type are held extended.
                let (lhs, rhs) = (self.extended(lhs, int), self.extended(rhs, int));
                let op = [Arith::Add, Arith::Sub, Arith::Mul, Arith::Div, Arith::Rem]
                    [self.rng.below(5) as usize];
                let overflow = self.overflow;
                if matches!(op, Arith::Div | Arith::Rem) {
                    // The lowering branches away from a zero divisor.
                    let zero = self.label();
                    self.insts.push(Inst::BranchImm {
                        cond: Cond::Eq,
                        lhs: rhs,
                        imm: 0,
                        target: zero,
                    });
                    self.insts.push(Inst::Arith {
                        op,
                        int,
                        dst,
                        lhs,
                        rhs,
                        overflow,
                    });
                    self.insts.push(Inst::Label(zero));
                } else if self.rng.below(2) == 0 {
                    self.insts.push(Inst::Arith {
                        op,
                        int,
                        dst,
                        lhs,
                        rhs,
                        overflow,
                    });
                } else {
                    let imm = self.rng.below(40) as i64;
                    let op = if op == Arith::Add {
                        Arith::Add
                    } else {
                        Arith::Sub
                    };
                    self.insts.push(Inst::ArithImm {
                        op,
                        int,
                        dst,
                        lhs,
                        imm,
                        overflow,
                    });
                }
            }
            3 if self.callees > 0 => {
                let callee = self.rng.below(self.callees as u64) as usize;
                let dst = 2 + self.rng.below(u64::from(VARS)) as u32;
                let args = vec![self.var(), self.var()];
                self.insts.push(Inst::Call { dst, callee, args });
            }
            4 => {
                let value = self.small();
                let dst = 2 + self.rng.below(u64::from(VARS)) as u32;
                self.insts.push(Inst::Const { dst, value });
            }
            5 => {
                if self.rng.below(3) == 0 {
                    let v = self.var();
                    self.insts.push(Inst::Return(v));
                }
            }
            6 | 7 => {
                // if / else.
                let (then, join) = (self.label(), self.label());
                self.jump_when(then, false);
                self.block(depth - 1);
                self.insts.push(Inst::Jump(join));
                self.insts.push(Inst::Label(then));
                self.block(depth - 1);
                self.insts.push(Inst::Label(join));
            }
            8 | 9 => {
                // while, or loop.
                let (top, exit) = (self.label(), self.label());
                self.insts.push(Inst::Label(top));
                self.fuel();
                if self.rng.below(2) == 0 {
                    self.jump_when(exit, true);
                }
                self.loops.push((top, exit));
                self.block(depth - 1);
                self.loops.pop();
                self.insts.push(Inst::Jump(top));
                self.insts.push(Inst::Label(exit));
            }
            _ => {
                // break or continue of a loop some levels out, when
                // there is one, under a condition so code follows.
                if self.loops.is_empty() {
                    return;
                }
                let (top, exit) = self.loops[self.rng.below(self.loops.len() as u64) as usize];
                let skip = self.label();
                self.jump_when(skip, true);
                self.insts
                    .push(Inst::Jump(if self.rng.below(2) == 0 { top } else { exit }));
                self.insts.push(Inst::Label(skip));
            }
        }
    }

    fn block(&mut self, depth: u32) {
        for _ in 0..1 + self.rng.below(4) {
            self.statement(depth);
        }
    }

    /// One unit of fuel per trip round a loop.
    fn fuel(&mut self) {
        let exit = self.fuel_exit;
        self.insts.push(Inst::BranchImm {
            cond: Cond::Le,
            lhs: FUEL,
            imm: 0,
            target: exit,
        });
        self.insts.push(Inst::BinaryImm {
            op: BinOp::Sub,
            dst: FUEL,
            lhs: FUEL,
            imm: 1,
        });
    }
}

fn generate(rng: Rng, index: usize) -> Function {
    let mut gen = Gen {
        rng,
        insts: Vec::new(),
        labels: 2,
        temps: FUEL + 1,
        loops: Vec::new(),
        callees: index.min(3),
        fuel_exit: 0,
        overflow: 1,
        _functions: std::marker::PhantomData,
    };
    for var in 2..2 + VARS {
        let value = gen.small();
        gen.insts.push(Inst::Const { dst: var, value });
    }
    gen.insts.push(Inst::Const {
        dst: FUEL,
        value: 40,
    });
    gen.block(3);
    gen.insts.push(Inst::Return(2));
    let hot = gen.insts.len();
    // The cold blocks, after the last `return`.
    let sentinel = gen.temp();
    gen.insts.push(Inst::Label(0));
    gen.insts.push(Inst::Const {
        dst: sentinel,
        value: -7,
    });
    gen.insts.push(Inst::Return(sentinel));
    gen.insts.push(Inst::Label(1));
    gen.insts.push(Inst::Const {
        dst: sentinel,
        value: -999,
    });
    gen.insts.push(Inst::Return(sentinel));
    Function {
        name: format!("generated{index}"),
        params: 2,
        temps: gen.temps,
        labels: gen.labels,
        insts: gen.insts,
        cold: hot,
    }
}

#[test]
fn generated_control_flow_gives_the_same_results_as_the_reference_interpreter() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut functions = Vec::new();
    for index in 0..60 {
        let seed = rng.next() | 1;
        functions.push(generate(Rng(seed), index));
    }
    // Every function lowers and the module validates, node or not.
    let names: Vec<String> = (0..functions.len()).map(|i| format!("f{i}")).collect();
    let exports: Vec<(&str, usize)> = names.iter().map(String::as_str).zip(0..).collect();
    let module = wasm_flow::module(
        &functions,
        &exports,
        &Start::Run {
            function: 0,
            args: vec![0, 0],
        },
    )
    .expect("generated shapes lower");
    let bytes = wasm::encode(&module);

    let inputs = [
        (0, 0),
        (1, 2),
        (-3, 5),
        (100, -7),
        (i64::MAX, 2),
        (i64::MIN, -1),
    ];
    let mut calls = String::new();
    let mut expected = Vec::new();
    for (id, name) in names.iter().enumerate() {
        for (a, b) in inputs {
            calls.push_str(&format!("{name} {a} {b}\n"));
            expected.push(interpret(&functions, id, &[a, b]).to_string());
        }
    }
    // The generator reaches loops, exits and early returns.
    let loops: usize = functions
        .iter()
        .map(|f| {
            wasm_flow::lower_function(f, &|i| i as u32)
                .expect("lowers")
                .shape()
                .matches("loop")
                .count()
        })
        .sum();
    assert!(loops > 40, "{loops} loops");
    if let Some(out) = node("generated", "calls", &bytes, &calls) {
        assert_eq!(out.len(), expected.len());
        for (i, (got, want)) in out.iter().zip(&expected).enumerate() {
            assert_eq!(
                got,
                want,
                "{} on {:?}",
                names[i / inputs.len()],
                inputs[i % inputs.len()]
            );
        }
    }
}

#[test]
fn checked_arithmetic_agrees_with_the_reference_on_the_edges() {
    // `r = a op b` of each type, or -999 on overflow.
    let edges: [i64; 10] = [0, 1, -1, 2, 127, -128, 255, i64::MAX, i64::MIN, 1 << 31];
    let mut functions = Vec::new();
    let mut cases = Vec::new();
    for signed in [true, false] {
        for bits in [8, 16, 32, 64] {
            for op in [Arith::Add, Arith::Sub, Arith::Mul, Arith::Div, Arith::Rem] {
                let int = IntKind { signed, bits };
                let (zero, overflow) = (0, 1);
                let divides = matches!(op, Arith::Div | Arith::Rem);
                let mut insts = Vec::new();
                if divides {
                    insts.push(Inst::BranchImm {
                        cond: Cond::Eq,
                        lhs: 1,
                        imm: 0,
                        target: zero,
                    });
                }
                insts.extend([
                    Inst::Arith {
                        op,
                        int,
                        dst: 2,
                        lhs: 0,
                        rhs: 1,
                        overflow,
                    },
                    Inst::Return(2),
                    Inst::Label(zero),
                    Inst::Const {
                        dst: 2,
                        value: -998,
                    },
                    Inst::Return(2),
                    Inst::Label(overflow),
                    Inst::Const {
                        dst: 2,
                        value: -999,
                    },
                    Inst::Return(2),
                ]);
                let id = functions.len();
                functions.push(function(&format!("{op:?}{signed}{bits}"), 2, 3, 2, insts));
                cases.push((id, int));
            }
        }
    }
    let exports: Vec<(String, usize)> =
        (0..functions.len()).map(|i| (format!("f{i}"), i)).collect();
    let exports: Vec<(&str, usize)> = exports.iter().map(|(n, i)| (n.as_str(), *i)).collect();
    let module = wasm_flow::module(
        &functions,
        &exports,
        &Start::Run {
            function: 0,
            args: vec![0, 0],
        },
    )
    .expect("lowers");
    let mut calls = String::new();
    let mut expected = Vec::new();
    for &(id, int) in &cases {
        for a in edges {
            for b in edges {
                // A word of a narrow type is held extended.
                let fit = |v: i64| match (int.signed, int.bits) {
                    (_, 64) => v,
                    (true, bits) => (v << (64 - bits)) >> (64 - bits),
                    (false, bits) => v & ((1i64 << bits) - 1),
                };
                let (a, b) = (fit(a), fit(b));
                calls.push_str(&format!("f{id} {a} {b}\n"));
                expected.push(interpret(&functions, id, &[a, b]).to_string());
            }
        }
    }
    if let Some(out) = node("edges", "calls", &wasm::encode(&module), &calls) {
        let lines: Vec<&str> = calls.lines().collect();
        for (i, (got, want)) in out.iter().zip(&expected).enumerate() {
            assert_eq!(got, want, "{}", lines[i]);
        }
        assert_eq!(out.len(), expected.len());
    }
}

// ---- Programs ------------------------------------------------------------------

fn build(src: &str) -> Result<oska_native::Wasm32, String> {
    let report = oska_check::check_file("t.osk", src, oska_check::CheckOptions::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let program = report.program.expect("a checked program");
    oska_native::build_wasm32(&program).map_err(|d| format!("{}: {}", d.code, d.message))
}

#[test]
fn a_program_that_needs_memory_builds_now_that_memory_exists() {
    // Refused with E0390 by #977; the call stack's records, text and the
    // runtime have linear memory since #978 (`tests/wasm_runtime.rs`).
    build(
        "fn fib(n: Int) -> Int {\n    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n}\n\nfn main() {\n    let x = fib(10)\n}\n",
    )
    .expect("builds");
}

#[test]
fn a_main_that_prints_builds_now_that_the_stream_calls_exist() {
    build("fn main(io: Stdout) -> Result<(), IoError> {\n    let n = 1 + 2\n    io.println(\"{n}\")\n}\n")
        .expect("builds");
}

#[test]
fn a_main_with_nothing_to_do_builds_and_runs() {
    let built = build("fn main() {\n}\n").expect("builds");
    // What `_start`, the exit and the panic path reach: the arguments and
    // the environment, `fd_write` for a report, and `proc_exit`.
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
    if let Some(out) = node("empty", "start", &built.bytes, "") {
        assert_eq!(out, ["0"]);
    }
}
