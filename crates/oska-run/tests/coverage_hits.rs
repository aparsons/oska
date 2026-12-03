// SPDX-License-Identifier: Apache-2.0
//! `test_program_covered` counts only the tests that ran
//! (ADR 0030): a `--filter` leaves out the units of the tests it
//! filters out, and an `#[integration]` test adds counts only with
//! `integration` set.

use oska_check::{check_package, CheckOptions, Package};
use oska_run::{FakeHost, Hits, TestOptions};

const SRC: &str = "fn a() -> Int {\n    1\n}\n\nfn b() -> Int {\n    2\n}\n\ntest \"first\" {\n    t.assert_eq(a(), 1)\n}\n\n#[integration]\ntest \"second\" {\n    t.assert_eq(b(), 2)\n}\n";

/// What a run of `SRC` left out and counted.
struct Run {
    left_out: Option<usize>,
    lines: Vec<(usize, u64)>,
}

/// The report's `filtered` count and each coverable line's hits for the
/// run of `SRC` with `options`, as `(line, hits)` in the order of lines.
fn run(options: TestOptions) -> Result<Run, String> {
    let package = Package::single_file("t.osk", SRC);
    let checked = check_package(&package, CheckOptions::default());
    let program = checked.program.ok_or("the program checks")?;
    let (report, hits): (_, Hits) =
        oska_run::test_program_covered(&program, &mut FakeHost::new(), options);
    let locator = oska_check::Locator::new(&package);
    let functions = locator
        .line_hits(&program, &hits)
        .ok_or("the package has modules")?;
    let lines = functions
        .iter()
        .filter(|f| !f.std)
        .flat_map(|f| f.lines.iter().map(|(l, c)| (*l, *c)))
        .collect();
    Ok(Run {
        left_out: report.filtered.map(|f| f.left_out),
        lines,
    })
}

fn hits_of(lines: &[(usize, u64)], line: usize) -> Option<u64> {
    lines.iter().find(|(l, _)| *l == line).map(|(_, c)| *c)
}

#[test]
fn an_integration_test_counts_only_with_the_option() -> Result<(), String> {
    let without = run(TestOptions::default())?.lines;
    let with = run(TestOptions {
        integration: true,
        filter: None,
        seed: None,
    })?
    .lines;
    assert_eq!(hits_of(&without, 6), Some(0), "{without:?}");
    assert_eq!(hits_of(&with, 6), Some(1), "{with:?}");
    assert_eq!(hits_of(&without, 2), Some(1), "{without:?}");
    Ok(())
}

#[test]
fn a_filter_counts_only_the_tests_it_kept_and_says_how_many_it_left_out() -> Result<(), String> {
    let Run { left_out, lines } = run(TestOptions {
        integration: true,
        filter: Some("second"),
        seed: None,
    })?;
    assert_eq!(left_out, Some(1));
    assert_eq!(hits_of(&lines, 2), Some(0), "{lines:?}");
    assert_eq!(hits_of(&lines, 6), Some(1), "{lines:?}");
    Ok(())
}
