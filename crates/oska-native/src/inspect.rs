// SPDX-License-Identifier: Apache-2.0
//! The constant-time tests' view of the generated code (ADR 0012): what
//! the machine code does with each value that holds a secret.
//!
//! Only tests build this module: it is behind the `inspect` feature.
//!
//! A program is lowered and optimized as a build does it, so the guard of
//! `constant_time.rs` has already refused a secret that decides a branch or
//! an address in the backend's code. This module then selects the machine
//! code of one target and looks at every instruction that reads a secret:
//! it must have no conditional branch, and, unless it is a load, a store or
//! a call (whose address the guard has shown is public), it must read and
//! write memory only in the stack frame.
//!
//! What this cannot see: a value the source has made public with
//! `expose()` is public from there on, so a test that relies on this module
//! must also name each place its subject does that.

use std::collections::BTreeMap;

use oska_check::limits::Limits;
use oska_syntax::Diagnostic;

use crate::constant_time::secrets;
use crate::ir::{Inst, Module};
use crate::{codes, lower, Program, Target, NOWHERE};

/// What [`inspect`] found in a program's code for one target.
#[derive(Debug, Default)]
pub struct Report {
    /// For each function in which some instruction reads a secret, how
    /// many do.
    pub functions: BTreeMap<String, usize>,
    /// Each instruction that reads a secret and branches or reaches memory
    /// outside the stack frame where it must not.
    pub violations: Vec<String>,
    /// Conditional branches in all of the code: more than none shows that
    /// the trace would see one.
    pub conditional_branches: usize,
    /// Loads and stores outside the stack frame in all of the code.
    pub other_accesses: usize,
}

/// Lower `program` for `target` and inspect its machine code.
/// `broken_select` breaks the lowering on purpose, making `ct_select` a
/// branch, for a test that shows the inspection refuses it.
///
/// # Errors
///
/// The diagnostic of a program that does not lower, such as `E0398` when a
/// secret decides a branch or an address in the backend's code.
pub fn inspect(
    program: &Program,
    target: Target,
    broken_select: bool,
) -> Result<Report, Diagnostic> {
    let internal = |why: String| Diagnostic::new(codes::UNSUPPORTED, why, NOWHERE);
    let module = lower_for(program, target, broken_select)?;
    let marked = secrets(&module.functions).map_err(|leak| {
        internal(format!(
            "{} depends on a secret in `{}`",
            leak.what, leak.function
        ))
    })?;
    let selected = target.trace(&module);
    let mut report = Report::default();
    for ((function, marked), selected) in module.functions.iter().zip(&marked).zip(&selected) {
        for (inst, code) in function.insts.iter().zip(selected) {
            report.conditional_branches += code.conditional_branches;
            report.other_accesses += code.other_accesses;
            if !inst
                .uses()
                .iter()
                .any(|&t| marked.get(t as usize) == Some(&true))
            {
                continue;
            }
            *report.functions.entry(function.name.clone()).or_default() += 1;
            let addressed = matches!(
                inst,
                Inst::Load { .. }
                    | Inst::Store { .. }
                    | Inst::Call { .. }
                    | Inst::CallIndirect { .. }
            );
            if code.conditional_branches != 0 || (!addressed && code.other_accesses != 0) {
                report.violations.push(format!(
                    "{target:?}, `{}`: {inst:?}: {code:?}",
                    function.name
                ));
            }
        }
    }
    Ok(report)
}

/// `program` lowered and optimized for `target`, as a build does it.
fn lower_for(program: &Program, target: Target, broken_select: bool) -> Result<Module, Diagnostic> {
    let internal = |why: String| Diagnostic::new(codes::UNSUPPORTED, why, NOWHERE);
    let rt = oska_check::check_toolchain_rt()
        .program
        .ok_or_else(|| internal("the runtime, `std.rt`, does not check".to_string()))?;
    lower::BRANCHY.with(|b| b.set(broken_select));
    let lowered = lower::program_workers(
        program,
        &rt,
        &crate::Unplaced,
        lower::Entry::Main,
        target,
        Limits::NONE,
        false,
        0,
    );
    lower::BRANCHY.with(|b| b.set(false));
    lowered
}

/// What [`key_code`] found in the code that handles a key's bytes: `std.rt`'s
/// `key_copy_of`, which makes every key, and `key_drop`, which lets every
/// key go.
#[derive(Debug, Default)]
pub struct KeyCode {
    /// For each function that calls `key_drop`, how many calls it has.
    pub releases: BTreeMap<String, usize>,
    /// Stores of zero that reach memory, in a loop of `key_drop`.
    pub wipes: usize,
    /// Loads and stores of the key's bytes in the loops of `key_copy_of`.
    pub copies: usize,
    /// Each of those whose machine code also uses the stack: a piece of the
    /// key, or an address, is kept in a stack slot.
    pub spilled: Vec<String>,
}

/// Lower `program` for `target` and look at the machine code that handles a
/// key's bytes (ADR 0082).
///
/// # Errors
///
/// The diagnostic of a program that does not lower.
pub fn key_code(program: &Program, target: Target) -> Result<KeyCode, Diagnostic> {
    let module = lower_for(program, target, false)?;
    let selected = target.trace(&module);
    let mut found = KeyCode::default();
    for (function, selected) in module.functions.iter().zip(&selected) {
        for inst in &function.insts {
            if let Inst::Call { callee, .. } = inst {
                let called = module.functions.get(*callee);
                if called.is_some_and(|f| f.name == "std.rt.key_drop") {
                    *found.releases.entry(function.name.clone()).or_default() += 1;
                }
            }
        }
        let drops = function.name == "std.rt.key_drop";
        if !drops && function.name != "std.rt.key_copy_of" {
            continue;
        }
        let looped = looped(&function.insts);
        for (at, (inst, code)) in function.insts.iter().zip(selected).enumerate() {
            if looped.get(at) != Some(&true) {
                continue;
            }
            match inst {
                Inst::Store { src, .. } if drops => {
                    let zero = function.insts[..at].iter().rev().find_map(|i| match i {
                        Inst::Const { dst, value } if dst == src => Some(*value == 0),
                        _ => None,
                    });
                    if zero == Some(true) {
                        found.wipes += code.other_accesses;
                    }
                }
                Inst::Load { .. } | Inst::Store { .. } if !drops => {
                    found.copies += code.other_accesses;
                    if code.stack_accesses != 0 {
                        found
                            .spilled
                            .push(format!("{target:?}: {inst:?}: {code:?}"));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(found)
}

/// Which of `insts` lie in a loop: between a label and a later jump to it.
fn looped(insts: &[Inst]) -> Vec<bool> {
    let mut inside = vec![false; insts.len()];
    for (end, inst) in insts.iter().enumerate() {
        let (Inst::Jump(to)
        | Inst::JumpIfZero { target: to, .. }
        | Inst::Branch { target: to, .. }
        | Inst::BranchImm { target: to, .. }) = inst
        else {
            continue;
        };
        let back = insts[..end]
            .iter()
            .position(|i| matches!(i, Inst::Label(label) if label == to));
        if let Some(start) = back {
            inside[start..=end].fill(true);
        }
    }
    inside
}
