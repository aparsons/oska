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

pub use crate::memory::AllocKind;
use crate::memory::{take_made, Made};
use crate::testing::{run_profiled, test_refusal, Filtered, TestOptions};

/// The size of a value in a profile: a documented formula over what the
/// value holds, never the allocator's bytes, so it is the same on every
/// backend and platform. Every value takes [`HEADER`] bytes, a text or
/// `Bytes` one more byte for each of its bytes, and a list, struct, enum
/// value or closure [`ITEM`] more for each of its items, fields or
/// captured values (a closure's receiver counts as one). A list that
/// grows in place adds [`ITEM`] for each item it takes room for, and no
/// value. The size is taken when the value is made.
pub const HEADER: u64 = 16;

/// The bytes one item, field or capture takes in the size formula.
pub const ITEM: u64 = 16;

/// The size of a value of `kind` holding `units`: its bytes for a text or
/// `Bytes`, else its items, fields or captures.
pub fn size_of(kind: AllocKind, units: usize) -> u64 {
    let units = units as u64;
    match kind {
        AllocKind::Text | AllocKind::Bytes => HEADER.saturating_add(units),
        _ => HEADER.saturating_add(ITEM.saturating_mul(units)),
    }
}

/// The values one frame made, by kind.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AllocCount {
    /// How many values were made.
    pub count: u64,
    /// Their size by the formula, growth in place included.
    pub bytes: u64,
    /// How many of those were no longer held when the run ended.
    pub released: u64,
    /// Their size.
    pub released_bytes: u64,
}

/// The allocations of one frame, by kind.
pub type Allocs = BTreeMap<AllocKind, AllocCount>;

/// What a run counted, once it has ended.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Data {
    exclusive: BTreeMap<String, u64>,
    inclusive: BTreeMap<String, u64>,
    sites: BTreeMap<SiteKey, SiteCost>,
    /// The values each frame made, by kind.
    allocs: BTreeMap<String, Allocs>,
}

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
#[derive(Default)]
pub struct Counters {
    data: Data,
    stack: Vec<Running>,
    /// How many activations of each frame are on `stack`.
    active: BTreeMap<String, u32>,
    /// The values made that a later look will find let go of or not.
    kept: Vec<(String, Made)>,
}

impl Counters {
    /// The counters of a run whose root frame is named `root`.
    pub(crate) fn new(root: &str) -> Self {
        let mut counters = Counters::default();
        counters.push(root, None);
        counters
    }

    /// Give the values made since the last boundary to the frame running:
    /// no call began or ended in between.
    fn drain(&mut self) {
        let made = take_made();
        if made.is_empty() {
            return;
        }
        let frame = match self.stack.last() {
            Some(top) => top.name.clone(),
            None => return,
        };
        let allocs = self.data.allocs.entry(frame.clone()).or_default();
        for value in made {
            let count = allocs.entry(value.kind).or_default();
            count.bytes += value.size;
            if value.is_value() {
                count.count += 1;
                self.kept.push((frame.clone(), value));
            }
        }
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
        match self.data.exclusive.get_mut(frame) {
            Some(steps) => *steps += 1,
            None => {
                self.data.exclusive.insert(frame.to_string(), 1);
            }
        }
        if let Some(top) = self.stack.last_mut() {
            top.steps += 1;
        }
    }

    /// A call from `caller` at `span` enters `callee`: its own step is the
    /// callee's.
    pub(crate) fn enter(&mut self, caller: &str, callee: &str, span: Span) {
        self.drain();
        let site = SiteKey {
            caller: caller.to_string(),
            callee: callee.to_string(),
            at: (span.start, span.end),
        };
        self.data.sites.entry(site.clone()).or_default().calls += 1;
        self.push(callee, Some(site));
        self.step(callee);
    }

    /// The call that is running ends.
    pub(crate) fn leave(&mut self) {
        self.drain();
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
            *self.data.inclusive.entry(done.name.clone()).or_insert(0) += done.steps;
        }
        if let Some(site) = &done.site {
            self.data.sites.entry(site.clone()).or_default().steps += done.steps;
        }
        if let Some(parent) = self.stack.last_mut() {
            parent.steps += done.steps;
        }
    }

    /// Close what is still running: the root, and any call a panic left
    /// open. Calls the counters of a finished run.
    pub(crate) fn finish(&mut self) {
        self.drain();
        for (frame, value) in std::mem::take(&mut self.kept) {
            if !value.alive() {
                let count = self
                    .data
                    .allocs
                    .entry(frame)
                    .or_default()
                    .entry(value.kind)
                    .or_default();
                count.released += 1;
                count.released_bytes += value.size;
            }
        }
        while let Some(done) = self.stack.pop() {
            self.close(done);
        }
    }

    /// What the run counted, once [`Counters::finish`] has closed it.
    pub(crate) fn into_data(self) -> Data {
        self.data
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
    /// The values the frame made, by kind.
    pub allocs: Allocs,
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
    let mut totals = Data::default();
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
        for (name, allocs) in counters.allocs {
            let total = totals.allocs.entry(name).or_default();
            for (kind, count) in allocs {
                let into = total.entry(kind).or_default();
                into.count += count.count;
                into.bytes += count.bytes;
                into.released += count.released;
                into.released_bytes += count.released_bytes;
            }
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
    report_of(program, tests, totals, options.filtered(program))
}

/// The report of `totals`, what the run of `tests` (or of `main`) counted.
fn report_of(
    program: &Program,
    tests: Vec<ProfiledTest>,
    totals: Data,
    filtered: Option<Filtered>,
) -> ProfileReport {
    let test_spans: BTreeMap<String, Span> = program
        .tests
        .iter()
        .map(|test| (oska_syntax::Frame::test(&test.name), test.span))
        .collect();
    let names: std::collections::BTreeSet<&String> = totals
        .exclusive
        .keys()
        .chain(totals.inclusive.keys())
        .chain(totals.allocs.keys())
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
                allocs: totals.allocs.get(name).cloned().unwrap_or_default(),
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
        filtered,
    }
}

/// The profile of one run of `main`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainProfile {
    pub report: ProfileReport,
    /// How the run ended, as `oskac run` reports it.
    pub outcome: crate::RunOutcome,
}

/// Run `main` of the checked `program` on `host`, as [`crate::run_program_with_limits`]
/// does, with the program's real capabilities if `host` is the real one,
/// and count its steps and the values it makes. `oskac profile --main`
/// uses it under the same grant and limits as `oskac run`.
pub fn profile_main(
    program: &Program,
    host: &mut dyn crate::Host,
    args: &[String],
    limits: Limits,
) -> MainProfile {
    crate::on_interpreter_stack(|| {
        if let Some(refusal) = crate::refusal(program) {
            let mut outcome = crate::RunOutcome::new(crate::UNSUPPORTED_EXIT_CODE, host);
            outcome.diagnostics.push(refusal);
            return MainProfile {
                report: ProfileReport {
                    diagnostics: outcome.diagnostics.clone(),
                    ..ProfileReport::default()
                },
                outcome,
            };
        }
        let mut data = None;
        let result = crate::run_main_profiled(program, host, args, limits, &mut data);
        let outcome = crate::outcome_of(result, host);
        let data = data.unwrap_or_default();
        MainProfile {
            report: report_of(program, Vec::new(), data, None),
            outcome,
        }
    })
}
