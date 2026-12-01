// SPDX-License-Identifier: Apache-2.0
//! `oskac test --coverage`: the per-function summary that ends the text
//! report (ADR 0030, spec #780).
//!
//! The checker's table of coverable lines says which lines each function
//! has; the interpreter says how often each unit ran. The summary gives
//! each function's share of lines run, and the lines that never ran. A
//! function no test calls shows 0 lines run, and the lines of a `std`
//! module are left out.

use crate::cli::Flags;
use crate::native;
use oska_check::program::Program;
use oska_check::Locator;
use oska_run::Hits;
use std::process::ExitCode;

/// The refusal of `--coverage`, a usage error (exit code 2), where the
/// run cannot give it: `--format=json` has no coverage in it yet (#783),
/// and the native backend counts lines on x86_64 Linux only so far (#785;
/// the other platforms are #786 to #788), so another host that runs tests
/// natively needs `--interpret`.
pub(crate) fn refuse(flags: Flags) -> Option<ExitCode> {
    let message = if flags.json {
        "--coverage has no JSON report yet; drop --format=json"
    } else if native::native_target(flags).is_some_and(|target| !counts_lines(target)) {
        "--coverage counts lines on the interpreter only for now; add --interpret"
    } else {
        return None;
    };
    eprintln!("error: {message}");
    Some(ExitCode::from(2))
}

/// Whether the native backend counts lines for `target`.
pub(crate) fn counts_lines(target: oska_native::Target) -> bool {
    target == oska_native::Target::LinuxX86_64
}

/// The summary of what `hits` ran in `program`, as text ending in a
/// newline. `None` for a package with no modules.
pub(crate) fn summary(locator: &Locator, program: &Program, hits: &Hits) -> Option<String> {
    let mut out = String::from("coverage:\n");
    let (mut run, mut all) = (0usize, 0usize);
    for function in locator.line_hits(program, hits)? {
        if function.std {
            continue;
        }
        let never: Vec<usize> = function
            .lines
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(line, _)| *line)
            .collect();
        let ran = function.lines.len() - never.len();
        run += ran;
        all += function.lines.len();
        out.push_str(&oska_run::escape_control(&format!(
            "  {} ({}): {}",
            function.name,
            function.file,
            share(ran, function.lines.len())
        )));
        if !never.is_empty() {
            out.push_str(&format!("; never ran: {}", ranges(&never)));
        }
        out.push('\n');
    }
    out.push_str(&format!("  total: {}\n", share(run, all)));
    Some(out)
}

/// `ran` of `all` lines as `3/4 lines run (75%)`, the percentage rounded
/// down so that only a full run shows 100%. A function with no coverable
/// line shows no percentage.
fn share(ran: usize, all: usize) -> String {
    if all == 0 {
        return "0/0 lines run".to_string();
    }
    format!("{ran}/{all} lines run ({}%)", ran * 100 / all)
}

/// Sorted `lines` as ranges: `3, 5-7`.
fn ranges(lines: &[usize]) -> String {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for &line in lines {
        match spans.last_mut() {
            Some((_, end)) if *end + 1 == line => *end = line,
            _ => spans.push((line, line)),
        }
    }
    let shown: Vec<String> = spans
        .into_iter()
        .map(|(start, end)| {
            if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            }
        })
        .collect();
    shown.join(", ")
}
