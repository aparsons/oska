// SPDX-License-Identifier: Apache-2.0
//! What the `*_constant_time` tests share: the inspection of a program's
//! machine code on every shipped native backend, and the list of the places
//! a `std` module makes a secret public.
//!
//! The inspection is `oska_native::inspect` (ADR 0012): no instruction that
//! reads a secret has a conditional branch or reaches memory by it. It
//! follows the secret types. A value the source has made public with
//! `expose()` is public from there on, whatever it was computed from, so
//! each test also pins every such place in its module with the reason it is
//! allowed: a new one fails the test.

#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::BTreeMap;

use oska_native::inspect::{inspect, Report};
use oska_native::Target;

fn report(src: &str, target: Target, broken_select: bool) -> Result<Report, String> {
    let checked = oska_check::check_module(src);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let program = checked.program.expect("the program should check");
    inspect(&program, target, broken_select).map_err(|d| format!("{}: {}", d.code, d.message))
}

/// The machine code of `src` on every native target: nothing that reads a
/// secret branches or addresses memory by it, and each function named in
/// `inspected` has at least one instruction that reads a secret, so the
/// test is looking at the code it names.
pub fn assert_constant_time(src: &str, inspected: &[&str]) {
    for target in Target::ALL {
        let report = report(src, target, false).unwrap_or_else(|why| panic!("{target:?}: {why}"));
        assert!(
            report.violations.is_empty(),
            "{}",
            report.violations.join("\n")
        );
        let missing: Vec<&&str> = inspected
            .iter()
            .filter(|&&name| !report.functions.contains_key(name))
            .collect();
        assert!(
            missing.is_empty(),
            "{target:?}: nothing inspected in {missing:?}: {:?}",
            report.functions
        );
        // The trace sees branches and loads where public values decide
        // them, so it would see them where a secret did.
        assert!(report.conditional_branches > 0 && report.other_accesses > 0);
    }
}

/// With a lowering broken on purpose, which makes `ct_select` a branch,
/// the inspection of `src` fails: it can fail on this code.
#[allow(
    dead_code,
    reason = "std.sha3 has no `ct_select`, so its test does not break one"
)]
pub fn assert_a_branchy_select_is_seen(src: &str) {
    for target in Target::ALL {
        match report(src, target, true) {
            Ok(report) => panic!("{target:?}: not refused: {:?}", report.violations),
            Err(why) => assert!(why.contains("the condition of a branch"), "{why}"),
        }
    }
}

/// For each function of the module source `src` that calls `expose()` or
/// `constant_time_eq*` (each gives a public value from a secret one, or, for
/// a key's `expose()`, its secret bytes), how many times it does. A method
/// is named `Type.method`.
pub fn public_results(src: &str) -> BTreeMap<String, usize> {
    let mut found = BTreeMap::new();
    let (mut owner, mut name) = (String::new(), String::new());
    for line in src.lines() {
        let code = line.split("//").next().unwrap_or_default();
        if let Some(rest) = code.strip_prefix("impl ") {
            let rest = rest.split(" for ").last().unwrap_or_default();
            owner = format!("{}.", rest.trim_end_matches('{').trim());
        } else if code.starts_with('}') {
            owner.clear();
        }
        let item = code.trim_start();
        let item = item.strip_prefix("pub ").unwrap_or(item);
        if let Some(rest) = item.strip_prefix("fn ") {
            let short = rest.split(['(', '<']).next().unwrap_or_default();
            name = format!("{owner}{short}");
        }
        let count = code.matches(".expose()").count() + code.matches(".constant_time_eq").count();
        if count > 0 {
            *found.entry(name.clone()).or_default() += count;
        }
    }
    found
}

/// The places `src` makes a public result are exactly `allowed`: each a
/// function, how many there, and why that is allowed.
pub fn assert_public_results(src: &str, allowed: &[(&str, usize, &str)]) {
    let expected: BTreeMap<String, usize> = allowed
        .iter()
        .map(|&(name, count, _)| (name.to_string(), count))
        .collect();
    assert_eq!(
        public_results(src),
        expected,
        "a place that makes a secret public was added, moved or removed; \
         each needs its reason in this list"
    );
}
