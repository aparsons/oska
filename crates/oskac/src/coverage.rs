// SPDX-License-Identifier: Apache-2.0
//! `oskac test --coverage`: the summary that ends the text report, the
//! JSON `"coverage"` object and the LCOV tracefile (ADR 0030).
//!
//! The checker's table of coverable lines says which lines each function
//! has; the run (native or interpreted) says how often each unit ran. The
//! summary gives each function's and each file's share of lines run, and
//! the lines that never ran. A function no test calls shows 0 lines run,
//! and the lines of a `std` module are left out. Each function's row is
//! worked out once, and the file rows and the total are sums of them.

use crate::cli::Flags;
use oska_check::program::Program;
use oska_check::FunctionHits;
use oska_check::Locator;
use oska_run::Hits;
use oska_syntax::json_escape;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::process::ExitCode;

/// Write the LCOV tracefile of what `hits` ran in `program` to the path of
/// `--coverage-lcov=<path>`, if `flags` has one. `oskac` writes it, never
/// the program under test. A tracefile that cannot be written, or that
/// has nothing to say, is a usage error (exit code 2), so a run never
/// leaves a missing or stale file behind with exit code 0.
pub(crate) fn write_lcov(
    flags: Flags,
    locator: &Locator,
    program: &Program,
    hits: &Hits,
) -> Option<ExitCode> {
    let path = flags.coverage_lcov?;
    let functions = locator.line_hits(program, hits);
    match write(path, functions.as_deref()) {
        Ok(()) => None,
        Err(error) => {
            eprintln!("error: {error}");
            Some(ExitCode::from(2))
        }
    }
}

/// Write the tracefile of `functions` (those of `std` left out) to `path`,
/// through a temporary file beside it that replaces it in one step.
/// `None`, a package with no modules, is an error and writes nothing.
fn write(path: &str, functions: Option<&[FunctionHits]>) -> Result<(), String> {
    let shown = oska_run::escape_control(path);
    let Some(functions) = functions else {
        return Err(format!(
            "no coverage to write to {shown}: the package has no modules"
        ));
    };
    let own: Vec<&FunctionHits> = functions.iter().filter(|f| !f.std).collect();
    let temporary = format!("{path}.{}.tmp", std::process::id());
    std::fs::write(&temporary, lcov(&own)).map_err(|e| format!("cannot write {shown}: {e}"))?;
    std::fs::rename(&temporary, path).map_err(|e| {
        let _ = std::fs::remove_file(&temporary);
        format!("cannot write {shown}: {e}")
    })
}

/// A function of a tracefile section: where it starts and how often it ran.
struct Entry<'a> {
    name: String,
    start: usize,
    count: u64,
    function: &'a FunctionHits,
}

/// The LCOV tracefile of `functions`, one section per file in path order,
/// in the layout of the geninfo man page (section "TRACEFILE FORMAT",
/// lcov v2.0): `TN:`, `SF:`, an `FN:<line>,<name>` and an
/// `FNDA:<count>,<name>` for each function, `FNF:`, `FNH:`, a `DA:<line>,
/// <count>` for each line, `LH:`, `LF:`, `end_of_record`. A function
/// starts at its first coverable line and its count is the hits of that
/// line. A function with no coverable line is left out. Names and paths
/// have their control characters escaped, so that none can start a line.
fn lcov(functions: &[&FunctionHits]) -> String {
    let mut files: BTreeMap<&str, Vec<Entry>> = BTreeMap::new();
    for function in functions {
        if let Some((start, count)) = function.lines.iter().next() {
            files.entry(&function.file).or_default().push(Entry {
                name: oska_run::escape_control(&function.name),
                start: *start,
                count: *count,
                function,
            });
        }
    }
    let mut out = String::new();
    for (file, mut entries) in files {
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let _ = writeln!(out, "TN:\nSF:{}", oska_run::escape_control(file));
        for entry in &entries {
            let _ = writeln!(out, "FN:{},{}", entry.start, entry.name);
        }
        for entry in &entries {
            let _ = writeln!(out, "FNDA:{},{}", entry.count, entry.name);
        }
        let ran = entries.iter().filter(|entry| entry.count > 0).count();
        let _ = writeln!(out, "FNF:{}\nFNH:{ran}", entries.len());
        let mut lines: BTreeMap<usize, u64> = BTreeMap::new();
        for entry in &entries {
            for (line, count) in &entry.function.lines {
                let seen = lines.entry(*line).or_default();
                *seen = (*seen).max(*count);
            }
        }
        for (line, count) in &lines {
            let _ = writeln!(out, "DA:{line},{count}");
        }
        let run = lines.values().filter(|count| **count > 0).count();
        let _ = writeln!(out, "LH:{run}\nLF:{}\nend_of_record", lines.len());
    }
    out
}

/// The coverage of a run, as the text summary that ends the human report
/// and as the JSON object of the `"coverage"` key of the JSON report.
pub(crate) struct Coverage {
    pub(crate) text: String,
    pub(crate) json: String,
}

/// What one function ran: the lines that count, how many ran, which never.
struct Row<'a> {
    function: &'a FunctionHits,
    ran: usize,
    never: Vec<usize>,
}

/// The lines run and the lines that count, of a file or of everything.
#[derive(Default, Clone, Copy)]
struct Tally {
    run: usize,
    all: usize,
}

/// The coverage of what `hits` ran in `program`, in the requested format
/// only. `None` for a package with no modules.
pub(crate) fn report(
    locator: &Locator,
    program: &Program,
    hits: &Hits,
    json: bool,
) -> Option<Coverage> {
    let functions = locator.line_hits(program, hits)?;
    let rows = rows(&functions);
    let files = files(&rows);
    let total = total(&rows);
    Some(if json {
        Coverage {
            text: String::new(),
            json: json_of(&rows, &files, total),
        }
    } else {
        Coverage {
            text: text_of(&rows, &files, total),
            json: String::new(),
        }
    })
}

/// A row for each function of the program, in the order of `functions`,
/// with the lines of `std` left out.
fn rows(functions: &[FunctionHits]) -> Vec<Row<'_>> {
    functions
        .iter()
        .filter(|function| !function.std)
        .map(|function| {
            let never: Vec<usize> = function
                .lines
                .iter()
                .filter(|(_, count)| **count == 0)
                .map(|(line, _)| *line)
                .collect();
            Row {
                function,
                ran: function.lines.len() - never.len(),
                never,
            }
        })
        .collect()
}

/// The tally of each file, in path order, summed from the rows.
fn files<'a>(rows: &[Row<'a>]) -> BTreeMap<&'a str, Tally> {
    let mut files: BTreeMap<&str, Tally> = BTreeMap::new();
    for row in rows {
        let tally = files.entry(&row.function.file).or_default();
        tally.run += row.ran;
        tally.all += row.function.lines.len();
    }
    files
}

fn total(rows: &[Row]) -> Tally {
    rows.iter().fold(Tally::default(), |sum, row| Tally {
        run: sum.run + row.ran,
        all: sum.all + row.function.lines.len(),
    })
}

/// The JSON object of the coverage: `{"functions":[{"name":...,"file":...,
/// "lines_run":n,"lines_total":n,"never_ran":[line,...],"lines":[{"line":n,
/// "hits":n}]}],"files":[{"file":...,"lines_run":n,"lines_total":n}],
/// "total":{"lines_run":n,"lines_total":n}}`.
fn json_of(rows: &[Row], files: &BTreeMap<&str, Tally>, total: Tally) -> String {
    let functions: Vec<String> = rows
        .iter()
        .map(|row| {
            let never: Vec<String> = row.never.iter().map(usize::to_string).collect();
            let lines: Vec<String> = row
                .function
                .lines
                .iter()
                .map(|(line, count)| format!("{{\"line\":{line},\"hits\":{count}}}"))
                .collect();
            format!(
                "{{\"name\":\"{}\",\"file\":\"{}\",\"lines_run\":{},\"lines_total\":{},\"never_ran\":[{}],\"lines\":[{}]}}",
                json_escape(&row.function.name),
                json_escape(&row.function.file),
                row.ran,
                row.function.lines.len(),
                never.join(","),
                lines.join(",")
            )
        })
        .collect();
    let files: Vec<String> = files
        .iter()
        .map(|(file, tally)| {
            format!(
                "{{\"file\":\"{}\",\"lines_run\":{},\"lines_total\":{}}}",
                json_escape(file),
                tally.run,
                tally.all
            )
        })
        .collect();
    format!(
        "{{\"functions\":[{}],\"files\":[{}],\"total\":{{\"lines_run\":{},\"lines_total\":{}}}}}",
        functions.join(","),
        files.join(","),
        total.run,
        total.all
    )
}

/// The summary as text ending in a newline: a line for each function, then
/// one for each file, then the total.
fn text_of(rows: &[Row], files: &BTreeMap<&str, Tally>, total: Tally) -> String {
    let mut out = String::from("coverage:\n");
    for row in rows {
        out.push_str(&oska_run::escape_control(&format!(
            "  {} ({}): {}",
            row.function.name,
            row.function.file,
            share(row.ran, row.function.lines.len())
        )));
        if !row.never.is_empty() {
            out.push_str(&format!("; never ran: {}", ranges(&row.never)));
        }
        out.push('\n');
    }
    if !files.is_empty() {
        out.push_str("  files:\n");
    }
    for (file, tally) in files {
        out.push_str(&oska_run::escape_control(&format!(
            "    {file}: {}",
            share(tally.run, tally.all)
        )));
        out.push('\n');
    }
    out.push_str(&format!("  total: {}\n", share(total.run, total.all)));
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), String>;

    fn function(name: &str, file: &str, lines: &[(usize, u64)]) -> FunctionHits {
        FunctionHits {
            name: name.to_string(),
            file: file.to_string(),
            std: false,
            lines: lines.iter().copied().collect(),
        }
    }

    #[test]
    fn a_name_with_a_line_break_cannot_inject_a_record() -> Outcome {
        for control in ["\n", "\r", "\r\n", "\u{85}", "\u{2028}", "\u{b}", "\u{c}"] {
            let f = function(
                &format!("f{control}end_of_record{control}SF:evil.osk"),
                &format!("a.osk{control}SF:evil.osk"),
                &[(1, 1)],
            );
            let text = lcov(&[&f]);
            let records = text.lines().filter(|l| *l == "end_of_record").count();
            let sections = text.lines().filter(|l| l.starts_with("SF:")).count();
            // `\r` and the others end a line for some readers: none may
            // survive, so each record is one `\n`-ended line.
            let clean = text.chars().all(|c| c == '\n' || !c.is_control());
            if records != 1 || sections != 1 || !clean {
                return Err(format!("{control:?}: {text}"));
            }
        }
        Ok(())
    }

    #[test]
    fn no_coverage_is_an_error_and_writes_nothing() -> Outcome {
        let dir = std::env::temp_dir().join(format!("oskac-lcov-none-{}", std::process::id()));
        let path = dir.join("out.info");
        let shown = path.to_string_lossy().into_owned();
        match write(&shown, None) {
            Err(error) if error.contains("no coverage") && !path.exists() => Ok(()),
            other => Err(format!("{other:?}")),
        }
    }
}
