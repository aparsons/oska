// SPDX-License-Identifier: Apache-2.0
//! `oskac test --coverage` (ADR 0030): counting how often each
//! coverable unit of the program runs.
//!
//! Only a test executable built for it ([`Entry::CoveredTests`]) counts.
//! Each coverable unit the checker's table lists (a statement, a block's
//! value, a `match` arm that is not a block) has one counter, a word in
//! the writable data after the runtime's, numbered by the order of
//! [`crate::coverage_offsets`]. The unit adds 1 to its counter as it
//! starts, with the backend's plain loads and stores before register
//! allocation, so every target counts alike and a panic loses nothing:
//! the counts are in memory when `std.rt`'s `exit_covered` hands them to
//! `oskac` (`crate::coverage_counts`). Without the flag no counter exists and no
//! code counts.

use super::*;

impl Body<'_, '_> {
    /// Before the tests run: tell `std.rt` how many counters there are,
    /// in the word its `exit_covered` reads, and have it take this run's
    /// nonce from the environment.
    pub(super) fn start_coverage(&mut self) -> Result<(), Diagnostic> {
        let count = self.lowering.counters.len() as i64;
        let globals = self.temp();
        self.push(Inst::Addr {
            dst: globals,
            symbol: Symbol::Data(0),
        });
        let count = self.constant(count);
        self.store(globals, COVERAGE_COUNT_WORD * layout::WORD, count);
        self.call_runtime("coverage_begin", Vec::new(), NOWHERE)?;
        Ok(())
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
    #![expect(
        clippy::expect_used,
        reason = "test code: a failed expect fails the test"
    )]

    use super::*;
    use crate::ir::Module;

    const SOURCE: &str = "fn twice(n: Int) -> Int {\n    let m = n * 2\n    m\n}\n\ntest \"t\" {\n    t.assert_eq(twice(2), 4)\n}\n";

    fn lower(kind: Entry) -> Module {
        lower_for(kind, Target::LinuxX86_64)
    }

    fn lower_for(kind: Entry, target: Target) -> Module {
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
            target,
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
            (COVERAGE_COUNTERS - GLOBALS + units as u32) * layout::WORD,
            "the header words and one for each counter, and none without the flag"
        );
        assert_eq!(counter_uses(&lower(Entry::Main)), 0);
        let has = |module: &Module, name: &str| module.functions.iter().any(|f| f.name == name);
        for name in ["std.rt.exit_covered", "std.rt.coverage_begin"] {
            assert!(has(&counted, name), "{name} is in a covered executable");
            assert!(!has(&plain, name), "{name} is not in a plain one");
            assert!(
                !has(&lower(Entry::Main), name),
                "{name} is not in a program"
            );
        }
    }

    /// macOS counts as Linux does: the same words and counters in
    /// the writable data of a Mach-O executable of either architecture,
    /// which a program written for the Linux lowering cannot tell apart.
    #[test]
    fn a_macos_covered_test_executable_counts_as_linux_does() {
        let source = oska_check::check_module(SOURCE)
            .program
            .expect("the program should check");
        let units = crate::coverage_offsets(&source).len();
        let linux = lower_for(Entry::CoveredTests, Target::LinuxX86_64);
        for target in [Target::MacosAarch64, Target::MacosX86_64] {
            let covered = lower_for(Entry::CoveredTests, target);
            let plain = lower_for(Entry::Tests, target);
            assert_eq!(counter_uses(&covered), units, "{target:?}");
            assert_eq!(counter_uses(&plain), 0, "{target:?}: no flag, no counting");
            assert_eq!(covered.data_size, linux.data_size, "{target:?}");
            assert_eq!(plain.data_size, lower_for(Entry::Main, target).data_size);
            for name in ["std.rt.exit_covered", "std.rt.coverage_begin"] {
                let has = |m: &Module| m.functions.iter().any(|f| f.name == name);
                assert!(has(&covered) && !has(&plain), "{target:?}: {name}");
            }
        }
    }

    /// The Mach-O executables are written for both architectures, with a
    /// writable segment that holds the counters, and a plain test
    /// executable is the one `build_tests_hooked` writes.
    #[test]
    fn a_macos_covered_test_executable_is_written_and_a_plain_one_is_unchanged() {
        let program = oska_check::check_module(SOURCE)
            .program
            .expect("the program should check");
        for target in [Target::MacosAarch64, Target::MacosX86_64] {
            let covered = crate::build_tests_covered(&program, target, false)
                .expect("a covered test executable is built");
            let plain = crate::build_tests_hooked(&program, target, false)
                .expect("a plain test executable is built");
            assert_eq!(
                &covered[..4],
                &[0xcf, 0xfa, 0xed, 0xfe],
                "{target:?}: Mach-O"
            );
            assert_ne!(covered, plain, "{target:?}");
            assert_eq!(
                plain,
                crate::build_tests_hooked(&program, target, false).expect("again"),
                "{target:?}: building is deterministic"
            );
        }
    }

    /// The lowering is the same for every target (plain loads and stores
    /// before register allocation), so aarch64 Linux counts as x86_64 does: the same counters, and the same words of data.
    #[test]
    fn aarch64_linux_lowers_the_same_counters_as_x86_64() {
        for kind in [Entry::Tests, Entry::CoveredTests, Entry::Main] {
            let (x86, arm) = (
                lower_for(kind, Target::LinuxX86_64),
                lower_for(kind, Target::LinuxAarch64),
            );
            assert_eq!(counter_uses(&x86), counter_uses(&arm));
            assert_eq!(x86.data_size, arm.data_size);
        }
        let counted = lower_for(Entry::CoveredTests, Target::LinuxAarch64);
        assert_eq!(counter_uses(&counted), 2);
        for name in ["std.rt.exit_covered", "std.rt.coverage_begin"] {
            assert!(counted.functions.iter().any(|f| f.name == name), "{name}");
        }
    }

    /// A covered test executable for aarch64 Linux assembles to an aarch64
    /// ELF that differs from the plain one, and the plain one is the same
    /// with or without this code existing (it builds twice alike).
    #[test]
    fn a_covered_aarch64_executable_builds_and_a_plain_one_is_unchanged() {
        let program = oska_check::check_module(SOURCE)
            .program
            .expect("the program should check");
        let build = |covered: bool| {
            if covered {
                crate::build_tests_covered(&program, Target::LinuxAarch64, false)
            } else {
                crate::build_tests(&program, Target::LinuxAarch64)
            }
            .expect("the tests should build")
        };
        let (plain, covered) = (build(false), build(true));
        for elf in [&plain, &covered] {
            assert_eq!(&elf[..4], b"\x7fELF");
            assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), 183, "EM_AARCH64");
        }
        assert_eq!(plain, build(false), "a build is reproducible");
        assert_ne!(plain, covered);
        assert!(covered.len() > plain.len());
    }

    /// Windows counts as Linux does: the same counters and words of
    /// data, and a fault handler that hands over the counts, which no other
    /// executable holds.
    #[test]
    fn windows_lowers_the_same_counters_and_hands_over_on_a_fault() {
        let has = |module: &Module, name: &str| module.functions.iter().any(|f| f.name == name);
        for kind in [Entry::Tests, Entry::CoveredTests, Entry::Main] {
            let (linux, windows) = (
                lower_for(kind, Target::LinuxX86_64),
                lower_for(kind, Target::WindowsX86_64),
            );
            assert_eq!(counter_uses(&linux), counter_uses(&windows));
            assert_eq!(linux.data_size, windows.data_size);
        }
        let counted = lower_for(Entry::CoveredTests, Target::WindowsX86_64);
        assert_eq!(counter_uses(&counted), 2);
        for name in [
            "std.rt.exit_covered",
            "std.rt.coverage_begin",
            "std.rt.on_exception_covered",
        ] {
            assert!(has(&counted, name), "{name}");
        }
        for kind in [Entry::Tests, Entry::Main] {
            let plain = lower_for(kind, Target::WindowsX86_64);
            for name in ["std.rt.on_exception_covered", "std.rt.coverage_trailer"] {
                assert!(!has(&plain, name), "{name} is only in a covered one");
            }
            assert!(has(&plain, "std.rt.on_exception"));
        }
        let linux = lower_for(Entry::CoveredTests, Target::LinuxX86_64);
        assert!(!has(&linux, "std.rt.on_exception_covered"));
    }

    /// A covered test executable for Windows assembles to a PE that differs
    /// from the plain one, which a build repeats byte for byte.
    #[test]
    fn a_covered_windows_executable_builds_and_a_plain_one_is_unchanged() {
        let program = oska_check::check_module(SOURCE)
            .program
            .expect("the program should check");
        let build = |covered: bool| {
            if covered {
                crate::build_tests_covered(&program, Target::WindowsX86_64, false)
            } else {
                crate::build_tests(&program, Target::WindowsX86_64)
            }
            .expect("the tests should build")
        };
        let (plain, covered) = (build(false), build(true));
        for pe in [&plain, &covered] {
            assert_eq!(&pe[..2], b"MZ");
        }
        assert_eq!(plain, build(false), "a build is reproducible");
        assert_ne!(plain, covered);
        assert!(covered.len() > plain.len());
    }

    /// Nothing changes without the flag: a plain test executable's
    /// writable data is a program's, with no word for coverage.
    #[test]
    fn a_plain_test_executable_has_the_data_of_a_program() {
        let (plain, main) = (lower(Entry::Tests), lower(Entry::Main));
        assert_eq!(plain.data_size, main.data_size);
        assert_eq!(plain.extra_args, GLOBALS * layout::WORD);
        assert_eq!(main.extra_args, GLOBALS * layout::WORD);
    }

    /// `std.rt` names the coverage words as numbers, which must be the
    /// lowering's.
    #[test]
    fn std_rt_names_the_words_the_lowering_lays_out() {
        let rt = include_str!("../../../oska-check/src/std/rt.osk");
        let tail = rt
            .split("// ---- Coverage in a test executable")
            .nth(1)
            .expect("the coverage section of std.rt");
        for word in [COVERAGE_COUNT_WORD, COVERAGE_NONCE_WORD, COVERAGE_COUNTERS] {
            assert!(tail.contains(&format!("global({word})")), "global({word})");
        }
        assert_eq!(COVERAGE_COUNTERS - COVERAGE_NONCE_WORD, 4, "32 bytes");
        assert_eq!(crate::COVERAGE_NONCE_LEN, 32);
    }

    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    /// A process's stdout: `head`, the mark, `nonce` and each of `counts`.
    fn stdout_of(head: &str, nonce: &str, counts: &[u64]) -> Vec<u8> {
        let mut bytes = head.as_bytes().to_vec();
        bytes.extend_from_slice(crate::COVERAGE_MARK.as_bytes());
        bytes.extend_from_slice(nonce.as_bytes());
        for count in counts {
            bytes.extend_from_slice(&count.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn the_trailer_is_read_when_it_is_exactly_the_process_s() {
        let out = stdout_of("report\n", NONCE, &[3, 0, 70_000]);
        assert_eq!(
            crate::coverage_counts(&out, NONCE, 3),
            Some((vec![3, 0, 70_000], &b"report\n"[..]))
        );
        let none = stdout_of("", NONCE, &[]);
        assert_eq!(
            crate::coverage_counts(&none, NONCE, 0),
            Some((vec![], &b""[..])),
            "a program with no unit still hands over its header"
        );
    }

    #[test]
    fn a_forged_short_or_missing_trailer_is_not_read() {
        let forged = stdout_of("", "ffffffffffffffffffffffffffffffff", &[9, 9, 9]);
        assert_eq!(
            crate::coverage_counts(&forged, NONCE, 3),
            None,
            "wrong nonce"
        );
        let out = stdout_of("", NONCE, &[1, 2]);
        assert_eq!(crate::coverage_counts(&out, NONCE, 3), None, "short");
        assert_eq!(crate::coverage_counts(&out, NONCE, 1), None, "long");
        assert_eq!(
            crate::coverage_counts(b"report\n", NONCE, 0),
            None,
            "missing"
        );
        assert_eq!(crate::coverage_counts(&out, "short", 2), None, "bad nonce");
        let cut = &out[..out.len() - 3];
        assert_eq!(crate::coverage_counts(cut, NONCE, 2), None, "cut off");
    }
}
