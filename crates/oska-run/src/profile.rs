// SPDX-License-Identifier: Apache-2.0
//! `oskac profile`: where a program's steps go (spec #986).
//!
//! The interpreter counts each **step** (ADR 0021: a call of a function
//! written in Oska, or a loop back-edge) for the frame that takes it: a
//! call's step belongs to the callee it enters, a back-edge's to the
//! function (or test body) whose loop it is. The counts are plain
//! integers, so the same program gives the same profile on every run and
//! platform. A profile holds names, positions and counts, never a value of
//! the program.
//!
//! [`profile_tests`] runs a checked program's plain tests, each on a fresh
//! [`crate::FakeHost`] (a fixed clock, a seeded random source, an empty
//! filesystem), as `oskac test` does, and adds up the steps of all of them.
//! `#[integration]` tests never run: a profile uses no real authority.

use std::collections::BTreeMap;

use oska_check::limits::Limits;
use oska_check::program::Program;
use oska_syntax::{Diagnostic, Span};

use crate::testing::{run_profiled, test_refusal, Filtered, TestOptions};

/// The steps a run has taken, by the name of the frame that took them:
/// `half`, `Point.norm`, `<closure in main>`, or `test "name"`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Counters {
    steps: BTreeMap<String, u64>,
}

impl Counters {
    /// One step, taken in the frame named `frame`.
    #[inline]
    pub(crate) fn step(&mut self, frame: &str) {
        match self.steps.get_mut(frame) {
            Some(steps) => *steps += 1,
            None => {
                self.steps.insert(frame.to_string(), 1);
            }
        }
    }

    /// The steps counted for the frame named `frame`.
    pub fn steps(&self, frame: &str) -> u64 {
        self.steps.get(frame).copied().unwrap_or(0)
    }
}

/// One test a profile ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfiledTest {
    pub name: String,
    /// Whether it passed. A test that fails still counts the steps it took.
    pub passed: bool,
    /// The steps the test took in all, its callees' included.
    pub steps: u64,
}

/// One frame of a profile: a function, or a test body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfiledFunction {
    /// As a panic's call stack names it: `half`, `Point.norm`,
    /// `<closure in main>`, `test "name"`.
    pub name: String,
    /// Where it is declared, an offset into the program; `None` for a
    /// closure, which is named after the function it is written in.
    pub span: Option<Span>,
    /// The steps the frame took itself.
    pub steps: u64,
}

/// What `oskac profile` found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileReport {
    /// The tests that ran, by name.
    pub tests: Vec<ProfiledTest>,
    /// Every frame that took a step, the most steps first, then by name.
    pub functions: Vec<ProfiledFunction>,
    /// Why nothing ran, when the program is refused.
    pub diagnostics: Vec<Diagnostic>,
    /// A `--filter` that left tests out, as [`crate::test_program`] reports it.
    pub filtered: Option<Filtered>,
}

/// Run the plain tests of `program` that `options` selects under `limits`
/// and add up their steps. The report does not depend on the order the
/// tests are written in.
pub fn profile_tests(program: &Program, options: TestOptions, limits: Limits) -> ProfileReport {
    if let Some(refusal) = test_refusal(program) {
        return ProfileReport {
            diagnostics: vec![refusal],
            ..ProfileReport::default()
        };
    }
    let mut totals = Counters::default();
    let mut tests = Vec::new();
    for test in program
        .tests
        .iter()
        .filter(|test| !test.integration && options.selects(&test.name))
    {
        let (outcome, counters) = run_profiled(program, test, limits);
        let steps = counters.steps.values().sum();
        for (name, count) in counters.steps {
            *totals.steps.entry(name).or_insert(0) += count;
        }
        tests.push(ProfiledTest {
            name: test.name.clone(),
            passed: outcome.is_ok(),
            steps,
        });
    }
    tests.sort_by(|a, b| a.name.cmp(&b.name));
    let test_spans: BTreeMap<String, Span> = program
        .tests
        .iter()
        .map(|test| (oska_syntax::Frame::test(&test.name), test.span))
        .collect();
    let mut functions: Vec<ProfiledFunction> = totals
        .steps
        .into_iter()
        .map(|(name, steps)| {
            let span = program
                .functions
                .get(&name)
                .map(|function| function.span)
                .or_else(|| test_spans.get(&name).copied());
            ProfiledFunction { name, span, steps }
        })
        .collect();
    functions.sort_by(|a, b| b.steps.cmp(&a.steps).then_with(|| a.name.cmp(&b.name)));
    ProfileReport {
        tests,
        functions,
        diagnostics: Vec::new(),
        filtered: options.filtered(program),
    }
}
