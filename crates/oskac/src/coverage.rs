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

/// The refusal of `--coverage` on a run that would use the native
/// backend, which does not count lines yet: say to use `--interpret`.
pub(crate) fn refuse_native(flags: Flags) -> Option<ExitCode> {
    native::native_target(flags)?;
    eprintln!("error: --coverage counts lines on the interpreter only for now; add --interpret");
    Some(ExitCode::FAILURE)
}

/// The summary of what `hits` ran in `program`, as text ending in a
/// newline. `None` for a package with no modules.
pub(crate) fn summary(locator: &Locator, program: &Program, hits: &Hits) -> Option<String> {
    let table = locator.coverage_table(program)?;
    let counted = locator.line_hits(program, hits)?;
    let mut out = String::from("coverage:\n");
    let (mut run, mut all) = (0usize, 0usize);
    for (function, (_, lines)) in table.functions.iter().zip(&counted) {
        if function.std {
            continue;
        }
        let never: Vec<usize> = lines
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(line, _)| *line)
            .collect();
        let ran = lines.len() - never.len();
        run += ran;
        all += lines.len();
        out.push_str(&oska_run::escape_control(&format!(
            "  {} ({}): {}",
            function.name,
            function.file,
            share(ran, lines.len())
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
