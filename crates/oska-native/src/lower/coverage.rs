// SPDX-License-Identifier: Apache-2.0
//! `oskac test --coverage` (ADR 0030, spec #780): counting how often each
//! coverable unit of the program runs.
//!
//! Only a test executable built for it ([`Entry::CoveredTests`]) counts.
//! Each coverable unit the checker's table lists (a statement, a block's
//! value, a `match` arm that is not a block) has one counter, a word in
//! the writable data after the runtime's, numbered by the order of
//! [`crate::coverage_offsets`]. The unit adds 1 to its counter as it
//! starts, with the backend's plain loads and stores before register
//! allocation, so every target counts alike and a panic loses nothing:
//! the counts are in memory when `std.rt`'s `exit` hands them to `oskac`
//! (`crate::coverage_counts`). Without the flag no counter exists and no
//! code counts.

use super::*;

impl Body<'_, '_> {
    /// Before `main` and the tests run: tell `std.rt` how many counters
    /// there are, in the word its `exit` reads.
    pub(super) fn start_coverage(&mut self) {
        let count = self.lowering.counters.len() as i64;
        let globals = self.temp();
        self.push(Inst::Addr {
            dst: globals,
            symbol: Symbol::Data(0),
        });
        let count = self.constant(count);
        self.store(globals, COVERAGE_COUNT_WORD * layout::WORD, count);
    }

    /// Count one run of the coverable unit that starts at the byte offset
    /// `at` of the program's text: nothing unless the unit is in the
    /// program's own code and the executable counts.
    pub(super) fn cover(&mut self, at: usize) {
        if self.source != Source::User {
            return;
        }
        let Some(&counter) = self.lowering.counters.get(&at) else {
            return;
        };
        let word = self.temp();
        self.push(Inst::Addr {
            dst: word,
            symbol: Symbol::Data((COVERAGE_COUNTERS + counter) * layout::WORD),
        });
        let ran = self.load(word, 0);
        let one = self.constant(1);
        let ran = self.binary_op(BinOp::Add, ran, one);
        self.store(word, 0, ran);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Module;

    const SOURCE: &str = "fn twice(n: Int) -> Int {\n    let m = n * 2\n    m\n}\n\ntest \"t\" {\n    t.assert_eq(twice(2), 4)\n}\n";

    fn lower(kind: Entry) -> Module {
        let report = oska_check::check_module(SOURCE);
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let program = report.program.expect("the program should check");
        let rt = oska_check::check_toolchain_rt()
            .program
            .expect("std.rt should check");
        super::super::program(
            &program,
            &rt,
            &crate::Unplaced,
            kind,
            Target::LinuxX86_64,
            Limits::NONE,
            false,
        )
        .expect("the program should lower")
    }

    /// How many instructions address a counter word.
    fn counter_uses(module: &Module) -> usize {
        let first = COVERAGE_COUNTERS * layout::WORD;
        module
            .functions
            .iter()
            .flat_map(|f| &f.insts)
            .filter(
                |inst| matches!(inst, Inst::Addr { symbol: Symbol::Data(d), .. } if *d >= first),
            )
            .count()
    }

    #[test]
    fn only_a_covered_test_executable_has_counters() {
        let report = oska_check::check_module(SOURCE);
        let program = report.program.expect("the program should check");
        let units = crate::coverage_offsets(&program).len();
        assert_eq!(units, 2, "a statement and a block's value");
        let plain = lower(Entry::Tests);
        let counted = lower(Entry::CoveredTests);
        assert_eq!(counter_uses(&plain), 0, "no flag, no counting code");
        assert_eq!(counter_uses(&counted), units);
        assert_eq!(
            counted.data_size - plain.data_size,
            units as u32 * layout::WORD,
            "one word for each counter, and none without the flag"
        );
        assert_eq!(counter_uses(&lower(Entry::Main)), 0);
    }
}
