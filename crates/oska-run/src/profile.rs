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

/// A call site: the frame that made the call, the frame it entered, and
/// the span of the call in the program.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SiteKey {
    pub caller: String,
    pub callee: String,
    /// The call's start and end offsets, which order the sites.
    pub at: (usize, usize),
}

/// What the calls from one call site cost.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SiteCost {
    /// How many times the site made a call.
    pub calls: u64,
    /// The steps those calls took, the callees' own callees' included. A
    /// recursive call counts in the call that made it as well.
    pub steps: u64,
}

/// A frame that is running: its name, the site that called it, and the
/// steps taken since, its callees' included.
#[derive(Debug, Clone)]
struct Running {
    name: String,
    site: Option<SiteKey>,
    steps: u64,
}

/// The steps a run has taken, by the name of the frame that took them:
/// `half`, `Point.norm`, `<closure in main>`, or `test "name"`.
///
/// A frame's **exclusive** steps are the ones it takes itself: its own
/// entry (a call's step belongs to the callee) and its loops' back-edges.
/// Its **inclusive** steps add those of everything it calls; in a
/// recursion an activation's steps count once, in the outermost one. The
/// exclusive steps of all frames add up to the steps of the run.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Counters {
    exclusive: BTreeMap<String, u64>,
    inclusive: BTreeMap<String, u64>,
    sites: BTreeMap<SiteKey, SiteCost>,
    stack: Vec<Running>,
    /// How many activations of each frame are on `stack`.
    active: BTreeMap<String, u32>,
}

impl PartialEq for Running {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.site == other.site && self.steps == other.steps
    }
}
impl Eq for Running {}

impl Counters {
    /// The counters of a run whose root frame is named `root`.
    pub(crate) fn new(root: &str) -> Self {
        let mut counters = Counters::default();
        counters.push(root, None);
        counters
    }

    fn push(&mut self, name: &str, site: Option<SiteKey>) {
        *self.active.entry(name.to_string()).or_insert(0) += 1;
        self.stack.push(Running {
            name: name.to_string(),
            site,
            steps: 0,
        });
    }

    /// One step, taken in the frame running now, which is named `frame`.
    #[inline]
    pub(crate) fn step(&mut self, frame: &str) {
        match self.exclusive.get_mut(frame) {
            Some(steps) => *steps += 1,
            None => {
                self.exclusive.insert(frame.to_string(), 1);
            }
        }
        if let Some(top) = self.stack.last_mut() {
            top.steps += 1;
        }
    }

    /// A call from `caller` at `span` enters `callee`: its own step is the
    /// callee's.
    pub(crate) fn enter(&mut self, caller: &str, callee: &str, span: Span) {
        let site = SiteKey {
            caller: caller.to_string(),
            callee: callee.to_string(),
            at: (span.start, span.end),
        };
        self.sites.entry(site.clone()).or_default().calls += 1;
        self.push(callee, Some(site));
        self.step(callee);
    }

    /// The call that is running ends.
    pub(crate) fn leave(&mut self) {
        let Some(done) = self.stack.pop() else { return };
        self.close(done);
    }

    fn close(&mut self, done: Running) {
        let outermost = match self.active.get_mut(&done.name) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            _ => {
                self.active.remove(&done.name);
                true
            }
        };
        if outermost {
            *self.inclusive.entry(done.name.clone()).or_insert(0) += done.steps;
        }
        if let Some(site) = &done.site {
            self.sites.entry(site.clone()).or_default().steps += done.steps;
        }
        if let Some(parent) = self.stack.last_mut() {
            parent.steps += done.steps;
        }
    }

    /// Close what is still running: the root, and any call a panic left
    /// open. Calls the counters of a finished run.
    pub(crate) fn finish(&mut self) {
        while let Some(done) = self.stack.pop() {
            self.close(done);
        }
    }

    /// The steps the frame named `frame` took itself.
    pub fn steps(&self, frame: &str) -> u64 {
        self.exclusive.get(frame).copied().unwrap_or(0)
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
    /// The steps the frame took itself (exclusive).
    pub steps: u64,
    /// Its steps and those of everything it called (inclusive).
    pub inclusive: u64,
}

/// One call site of a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfiledSite {
    pub caller: String,
    pub callee: String,
    /// The call, an offset into the program.
    pub span: Span,
    pub calls: u64,
    /// The steps of those calls, inclusive.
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
    /// Every call site, the most steps first, then by position.
    pub sites: Vec<ProfiledSite>,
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
        let steps = counters.exclusive.values().sum();
        for (name, count) in counters.exclusive {
            *totals.exclusive.entry(name).or_insert(0) += count;
        }
        for (name, count) in counters.inclusive {
            *totals.inclusive.entry(name).or_insert(0) += count;
        }
        for (site, cost) in counters.sites {
            let total = totals.sites.entry(site).or_default();
            total.calls += cost.calls;
            total.steps += cost.steps;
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
    let names: std::collections::BTreeSet<&String> = totals
        .exclusive
        .keys()
        .chain(totals.inclusive.keys())
        .collect();
    let mut functions: Vec<ProfiledFunction> = names
        .into_iter()
        .map(|name| {
            let steps = totals.exclusive.get(name).copied().unwrap_or(0);
            let span = program
                .functions
                .get(name)
                .map(|function| function.span)
                .or_else(|| test_spans.get(name).copied());
            ProfiledFunction {
                name: name.clone(),
                span,
                steps,
                inclusive: totals.inclusive.get(name).copied().unwrap_or(steps),
            }
        })
        .collect();
    functions.sort_by(|a, b| b.steps.cmp(&a.steps).then_with(|| a.name.cmp(&b.name)));
    let mut sites: Vec<ProfiledSite> = totals
        .sites
        .into_iter()
        .map(|(site, cost)| ProfiledSite {
            caller: site.caller,
            callee: site.callee,
            span: Span {
                start: site.at.0,
                end: site.at.1,
            },
            calls: cost.calls,
            steps: cost.steps,
        })
        .collect();
    sites.sort_by(|a, b| {
        b.steps
            .cmp(&a.steps)
            .then_with(|| a.span.start.cmp(&b.span.start))
            .then_with(|| a.callee.cmp(&b.callee))
    });
    ProfileReport {
        tests,
        functions,
        sites,
        diagnostics: Vec::new(),
        filtered: options.filtered(program),
    }
}
