// SPDX-License-Identifier: Apache-2.0
//! The atomic instructions (`Inst::AtomicAdd`, `Inst::AtomicCas`) on real
//! hardware: a module that uses each, built into an executable for the
//! machine the tests run on and run. The instruction forms' encodings are
//! tested in `x86_64/encode/tests.rs` and `aarch64/tests.rs`; this shows the
//! code they make does what the IR says, including how the old value
//! comes back, and on an aarch64 machine with ARMv8.1 atomics, both forms.
//! Only Linux, where an executable runs without signing or a loader.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use crate::ir::{Cond, Function, Inst, Module, Symbol, Width};
use crate::target::{Code, Target};
use std::os::unix::fs::PermissionsExt;

/// The Linux system call `exit` for this machine.
#[cfg(target_arch = "x86_64")]
const EXIT: u16 = 60;
#[cfg(target_arch = "aarch64")]
const EXIT: u16 = 93;

/// A `main` that runs the operations on the data word at offset 0 and exits
/// with a bit set for each result that was as expected, `CHECKS` in all.
fn module() -> Module {
    let mut insts = vec![
        // t0 = &word; word = 5.
        Inst::Addr {
            dst: 0,
            symbol: Symbol::Data(0),
        },
        Inst::Const { dst: 1, value: 5 },
        Inst::Store {
            width: Width::W64,
            base: 0,
            offset: 0,
            src: 1,
        },
        // t3 = the old 5; the word is 8.
        Inst::Const { dst: 2, value: 3 },
        Inst::AtomicAdd {
            dst: 3,
            base: 0,
            src: 2,
        },
        Inst::Load {
            width: Width::W64,
            dst: 4,
            base: 0,
            offset: 0,
        },
        // A swap that happens: t7 = the old 8; the word is 100.
        Inst::Const { dst: 5, value: 8 },
        Inst::Const { dst: 6, value: 100 },
        Inst::AtomicCas {
            dst: 7,
            base: 0,
            expected: 5,
            new: 6,
        },
        Inst::Load {
            width: Width::W64,
            dst: 8,
            base: 0,
            offset: 0,
        },
        // A swap that does not: t11 = the old 100; the word stays 100.
        Inst::Const { dst: 9, value: 7 },
        Inst::Const {
            dst: 10,
            value: 200,
        },
        Inst::AtomicCas {
            dst: 11,
            base: 0,
            expected: 9,
            new: 10,
        },
        Inst::Load {
            width: Width::W64,
            dst: 12,
            base: 0,
            offset: 0,
        },
        // A negative addend wraps: t14 = the old 100; the word is 99.
        Inst::Const { dst: 13, value: -1 },
        Inst::AtomicAdd {
            dst: 14,
            base: 0,
            src: 13,
        },
        Inst::Load {
            width: Width::W64,
            dst: 15,
            base: 0,
            offset: 0,
        },
        // The sum of the checks, in t60.
        Inst::Const { dst: 60, value: 0 },
    ];
    let expected = [
        (3, 5),
        (4, 8),
        (7, 8),
        (8, 100),
        (11, 100),
        (12, 100),
        (14, 100),
        (15, 99),
    ];
    for (i, (temp, value)) in expected.into_iter().enumerate() {
        let want = 16 + i as u32;
        let ok = 40 + i as u32;
        insts.push(Inst::Const {
            dst: want,
            value: value as i64,
        });
        insts.push(Inst::Compare {
            cond: Cond::Eq,
            dst: ok,
            lhs: temp,
            rhs: want,
        });
        insts.push(Inst::BinaryImm {
            op: crate::ir::BinOp::Shl,
            dst: ok,
            lhs: ok,
            imm: i as i64,
        });
        insts.push(Inst::Binary {
            op: crate::ir::BinOp::Or,
            dst: 60,
            lhs: 60,
            rhs: ok,
        });
    }
    insts.push(Inst::Syscall {
        dst: 61,
        number: EXIT,
        args: vec![60],
    });
    insts.push(Inst::Return(61));
    let cold = insts.len();
    Module {
        functions: vec![Function {
            name: "main".to_string(),
            params: 0,
            temps: 64,
            labels: 0,
            insts,
            cold,
        }],
        entry: 0,
        rodata: Vec::new(),
        data_size: 16,
        extra_args: 0,
        callback: None,
        stack: 0,
        secret_users: Vec::new(),
    }
}

/// One bit for each of the eight results that was as expected.
const CHECKS: i32 = 0xff;

/// Write `text` as an executable and run it: its exit status.
fn run(name: &str, text: &dyn Code, module: &Module) -> i32 {
    let target = Target::host().expect("a Linux host with a target");
    let bytes = target.file(text, &module.rodata, module.data_size, module.stack);
    let dir = std::env::temp_dir().join(format!("oska-atomics-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let path = dir.join("main");
    // Test threads run in parallel and start processes. A fork between this
    // thread's open for writing and the exec leaves a copy of the descriptor
    // in the child, and the kernel refuses to run the file meanwhile
    // (`ETXTBSY`, "Text file busy"). So the bytes go to a scratch file, never
    // run, and `cp`, a process of its own, writes the executable (as in
    // crates/oska-run/tests/common/native.rs).
    let scratch = dir.join("bytes");
    std::fs::write(&scratch, bytes).expect("the executable's bytes are written");
    let copied = std::process::Command::new("cp")
        .arg(&scratch)
        .arg(&path)
        .status()
        .expect("cp runs");
    assert!(copied.success(), "cp copies the executable");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("the executable is marked executable");
    let status = std::process::Command::new(&path)
        .status()
        .expect("the executable runs");
    let _ = std::fs::remove_dir_all(&dir);
    status.code().expect("the executable exits")
}

#[test]
fn the_default_form_does_what_the_ir_says() {
    let module = module();
    let target = Target::host().expect("a Linux host with a target");
    let text = target.emit(&module).expect("the module is emitted");
    assert_eq!(run("default", &*text, &module), CHECKS);
}

/// The ARMv8.1 form, where this machine has it (`HWCAP_ATOMICS`).
#[cfg(target_arch = "aarch64")]
#[test]
fn the_armv8_1_form_does_what_the_ir_says_where_the_machine_has_it() {
    let has = std::fs::read_to_string("/proc/cpuinfo")
        .expect("cpuinfo is readable")
        .lines()
        .any(|line| {
            line.starts_with("Features") && line.split_whitespace().any(|f| f == "atomics")
        });
    if !has {
        return;
    }
    let module = module();
    let text = crate::aarch64::emit_with(&module, true).expect("the module is emitted");
    assert_eq!(run("lse", &text, &module), CHECKS);
}

/// `SetThreadPointer` makes the block this thread's, with its own address in
/// its first word, and `ThreadPointer` reads it back: the exit status has
/// a bit for each of those two facts.
#[test]
fn the_thread_pointer_reads_back_what_was_set() {
    let insts = vec![
        Inst::Addr {
            dst: 0,
            symbol: Symbol::Data(0),
        },
        Inst::SetThreadPointer { src: 0 },
        Inst::ThreadPointer { dst: 1 },
        Inst::Compare {
            cond: Cond::Eq,
            dst: 2,
            lhs: 1,
            rhs: 0,
        },
        Inst::Load {
            width: Width::W64,
            dst: 3,
            base: 0,
            offset: 0,
        },
        Inst::Compare {
            cond: Cond::Eq,
            dst: 4,
            lhs: 3,
            rhs: 0,
        },
        Inst::BinaryImm {
            op: crate::ir::BinOp::Shl,
            dst: 4,
            lhs: 4,
            imm: 1,
        },
        Inst::Binary {
            op: crate::ir::BinOp::Or,
            dst: 5,
            lhs: 2,
            rhs: 4,
        },
        Inst::Syscall {
            dst: 6,
            number: EXIT,
            args: vec![5],
        },
        Inst::Return(6),
    ];
    let cold = insts.len();
    let module = Module {
        functions: vec![Function {
            name: "main".to_string(),
            params: 0,
            temps: 8,
            labels: 0,
            insts,
            cold,
        }],
        entry: 0,
        rodata: Vec::new(),
        data_size: 16,
        extra_args: 0,
        callback: None,
        stack: 0,
        secret_users: Vec::new(),
    };
    let target = Target::host().expect("a Linux host with a target");
    let text = target.emit(&module).expect("the module is emitted");
    assert_eq!(run("thread-pointer", &*text, &module), 3);
}
