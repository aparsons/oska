// SPDX-License-Identifier: Apache-2.0
//! `std.regex` limits and cost (#947, #949, spec #945, ADR 0044): a pattern,
//! a compiled program, a group count and a nesting depth have limits that
//! nothing raises; matching costs steps in proportion to the input (the
//! classic ReDoS patterns included), so `--max-steps` bounds it.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

mod common;

use common::{assert_runs, PROGRAM_PATH};
use oska_run::{run_with_limits, FakeHost, Limits};

/// A program that compiles `pattern`, given as the Oska expression
/// `pattern`, and prints the error code and offset or `ok` and the size.
fn compile_program(pattern: &str) -> String {
    compile_program_with("", pattern)
}

/// The same, with the statements `setup` first.
fn compile_program_with(setup: &str, pattern: &str) -> String {
    format!(
        "use std.regex\n\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n{setup}    \
             match regex.compile({pattern}) {{\n        \
                 Ok(re) => {{\n            \
                     let n = re.size()\n            \
                     io.println(\"ok {{n}}\")?\n        \
                 }}\n        \
                 Err(e) => {{ io.println(\"{{e.code}} {{e.offset}}\")? }}\n    \
             }}\n    \
             Ok(())\n\
         }}\n"
    )
}

#[test]
fn a_pattern_of_4096_bytes_compiles_and_one_byte_more_is_r0001() {
    assert_runs(&compile_program("\"a\".repeat(4096)"), &[], "ok 4099\n");
    assert_runs(&compile_program("\"a\".repeat(4097)"), &[], "R0001 4096\n");
}

#[test]
fn a_program_of_more_than_10000_instructions_is_r0002() {
    // 1000 copies of a group of 1000 repeats: far past the limit.
    assert_runs(
        &compile_program("\"(?:a\\{1000\\})\\{1000\\}\""),
        &[],
        "R0002 0\n",
    );
    // 10000 instructions fit, the three for the whole match included, and
    // one more does not.
    assert_runs(
        &compile_program("\"(?:a\\{999\\})\\{10\\}a\\{7\\}\""),
        &[],
        "ok 10000\n",
    );
    assert_runs(
        &compile_program("\"(?:a\\{999\\})\\{10\\}a\\{8\\}\""),
        &[],
        "R0002 0\n",
    );
}

#[test]
fn a_pattern_has_at_most_64_capture_groups() {
    assert_runs(&compile_program("\"(a)\".repeat(64)"), &[], "ok 195\n");
    assert_runs(&compile_program("\"(a)\".repeat(65)"), &[], "R0014 192\n");
}

#[test]
fn groups_nest_at_most_100_deep() {
    let setup = |depth: u32| {
        format!("    let open = \"(?:\".repeat({depth})\n    let close = \")\".repeat({depth})\n")
    };
    assert_runs(
        &compile_program_with(&setup(100), "\"{open}a{close}\""),
        &[],
        "ok 4\n",
    );
    assert_runs(
        &compile_program_with(&setup(101), "\"{open}a{close}\""),
        &[],
        "R0015 300\n",
    );
}

/// The steps one search of `pattern` over `n` copies of `fill` takes,
/// found by running under limits: the least limit under which the program
/// completes, searched between `lo` and `hi`.
fn completes(src: &str, limit: u64) -> bool {
    let limits = Limits {
        max_steps: Some(limit),
        ..Limits::NONE
    };
    let outcome = run_with_limits(
        src,
        &mut FakeHost::new(),
        &[PROGRAM_PATH.to_string()],
        limits,
    );
    outcome.panic.is_none()
}

/// A program that compiles `pattern` (an Oska string literal body) and runs
/// one `is_match` over `fill` repeated `n` times, plus `tail`.
fn search_program(pattern: &str, fill: &str, n: u32, tail: &str) -> String {
    format!(
        "use std.regex\n\n\
         fn main(io: Stdout) -> Result<(), IoError> {{\n    \
             match regex.compile(\"{pattern}\") {{\n        \
                 Ok(re) => {{\n            \
                     let head = \"{fill}\".repeat({n})\n            \
                     let input = \"{{head}}{tail}\"\n            \
                     let hit = re.is_match(input)\n            \
                     io.println(if hit {{ \"match\" }} else {{ \"none\" }})?\n        \
                 }}\n        \
                 Err(e) => {{ io.println(e.code)? }}\n    \
             }}\n    \
             Ok(())\n\
         }}\n"
    )
}

/// The size of the program for `pattern`, read from a run.
fn size_of(pattern: &str) -> u64 {
    let outcome = common::run_fake(&compile_program(&format!("\"{pattern}\"")), &[]);
    let line = outcome.stdout.trim().to_string();
    line.strip_prefix("ok ")
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{pattern}: {line}"))
}

/// ADR 0044: one search takes at most `64 * (n + 1) * m` steps, where `m`
/// is the program's size, after compiling (at most `16 * m + 8 * len +
/// 6000` steps). The classic patterns that make a backtracking engine
/// take exponential time run on 10, 100 and 1000 characters within it, and
/// the cost of 1000 characters is about ten times that of 100.
#[test]
fn the_redos_patterns_stay_within_the_step_bound_and_grow_in_proportion() {
    let cases: &[(&str, &str, &str)] = &[
        ("(a*)*b", "a", "c"),
        ("(a|a)*b", "a", "c"),
        ("(a+)+$", "a", "!"),
        ("(x+x+)+y", "x", ""),
        ("(.*a)\\{12\\}", "a", "b"),
        ("\\\\w+\\\\s", "a", ""),
        ("(?i)(\\\\w|\\\\d)+!", "é", ""),
    ];
    for (pattern, fill, tail) in cases {
        let m = size_of(pattern);
        let len = pattern.len() as u64;
        let mut costs = Vec::new();
        for n in [10u32, 100, 1000] {
            let src = search_program(pattern, fill, n, tail);
            let bound = 64 * (u64::from(n) + 1) * m + 16 * m + 8 * len + 6000;
            assert!(
                completes(&src, bound),
                "{pattern} on {n} characters passes {bound} steps"
            );
            // The least limit under which it completes, by bisection.
            let (mut lo, mut hi) = (1u64, bound);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if completes(&src, mid) {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            costs.push(lo);
        }
        // Compile cost is the same for every n, so the difference is the
        // search: 1000 characters cost at most 12 times 100.
        let (c100, c1000) = (costs[1], costs[2]);
        assert!(
            c1000 - costs[0] <= 12 * (c100 - costs[0]).max(1),
            "{pattern}: {costs:?} grows faster than the input"
        );
    }
}

#[test]
fn a_step_limit_stops_a_long_match() {
    let src = search_program("(a|a)*b", "a", 5000, "c");
    assert!(
        !completes(&src, 20_000),
        "5000 characters are not 20000 steps"
    );
    assert!(completes(&src, 5_000_000));
}
