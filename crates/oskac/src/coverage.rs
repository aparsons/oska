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
use oska_check::FunctionHits;
use oska_check::Locator;
use oska_run::Hits;
use oska_syntax::json_escape;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::OnceLock;

/// The refusal of `--coverage`, a usage error (exit code 2), where the
/// run cannot give it: the native backend does not count lines yet (#785
/// to #788), so a host that runs tests natively needs `--interpret`.
pub(crate) fn refuse(flags: Flags) -> Option<ExitCode> {
    native::native_target(flags)?;
    eprintln!("error: --coverage counts lines on the interpreter only for now; add --interpret");
    Some(ExitCode::from(2))
}

/// The path `--coverage-lcov=<path>` gave, set once by the dispatcher.
static LCOV_PATH: OnceLock<String> = OnceLock::new();

/// Remember the path of `--coverage-lcov=<path>`.
pub(crate) fn set_lcov_path(path: String) {
    let _ = LCOV_PATH.set(path);
}

/// Write the LCOV tracefile of what `hits` ran in `program`, if
/// `--coverage-lcov` was given. `oskac` writes it, never the program under
/// test. A failure to write is a usage error (exit code 2).
pub(crate) fn write_lcov(locator: &Locator, program: &Program, hits: &Hits) -> Option<ExitCode> {
    let path = LCOV_PATH.get()?;
    let functions: Vec<FunctionHits> = locator
        .line_hits(program, hits)?
        .into_iter()
        .filter(|function| !function.std)
        .collect();
    match std::fs::write(path, lcov(&functions)) {
        Ok(()) => None,
        Err(error) => {
            eprintln!(
                "error: cannot write {}: {error}",
                oska_run::escape_control(path)
            );
            Some(ExitCode::from(2))
        }
    }
}

/// The LCOV tracefile of `functions`, one section per file in path order,
/// in the layout of the geninfo man page (section "TRACEFILE FORMAT",
/// lcov v2.0): `TN:`, `SF:`, an `FN:<line>,<name>` and an
/// `FNDA:<count>,<name>` for each function, `FNF:`, `FNH:`, a `DA:<line>,
/// <count>` for each line, `LH:`, `LF:`, `end_of_record`. A function
/// starts at its first coverable line and its count is the hits of that
/// line. A function with no coverable line is left out. Names and paths
/// have their control characters escaped, so that none can start a line.
fn lcov(functions: &[FunctionHits]) -> String {
    let mut files: BTreeMap<&str, Vec<&FunctionHits>> = BTreeMap::new();
    for function in functions {
        if !function.lines.is_empty() {
            files.entry(&function.file).or_default().push(function);
        }
    }
    let mut out = String::new();
    for (file, mut in_file) in files {
        in_file.sort_by(|a, b| a.name.cmp(&b.name));
        out.push_str(&format!("TN:\nSF:{}\n", oska_run::escape_control(file)));
        let mut lines: BTreeMap<usize, u64> = BTreeMap::new();
        let mut found = Vec::new();
        let mut hit = Vec::new();
        for function in &in_file {
            let name = oska_run::escape_control(&function.name);
            let first = function.lines.iter().next();
            let (start, count) = first.map_or((0, 0), |(line, count)| (*line, *count));
            found.push(format!("FN:{start},{name}\n"));
            hit.push(format!("FNDA:{count},{name}\n"));
            for (line, count) in &function.lines {
                let seen = lines.entry(*line).or_default();
                *seen = (*seen).max(*count);
            }
        }
        for line in found.iter().chain(&hit) {
            out.push_str(line);
        }
        let ran = in_file
            .iter()
            .filter(|f| f.lines.values().next().is_some_and(|c| *c > 0))
            .count();
        out.push_str(&format!("FNF:{}\nFNH:{ran}\n", in_file.len()));
        for (line, count) in &lines {
            out.push_str(&format!("DA:{line},{count}\n"));
        }
        let run = lines.values().filter(|c| **c > 0).count();
        out.push_str(&format!("LH:{run}\nLF:{}\nend_of_record\n", lines.len()));
    }
    out
}

/// The coverage of a run, as the text summary that ends the human report
/// and as the JSON object of the `"coverage"` key of the JSON report.
pub(crate) struct Coverage {
    pub(crate) text: String,
    pub(crate) json: String,
}

/// The coverage of what `hits` ran in `program`. `None` for a package
/// with no modules.
pub(crate) fn report(locator: &Locator, program: &Program, hits: &Hits) -> Option<Coverage> {
    Some(Coverage {
        text: summary(locator, program, hits)?,
        json: json(locator, program, hits)?,
    })
}

/// The JSON object of the coverage: `{"functions":[{"name":...,"file":...,
/// "lines_run":n,"lines_total":n,"never_ran":[line,...],"lines":[{"line":n,
/// "hits":n}]}],"total":{"lines_run":n,"lines_total":n}}`. The functions
/// are those of `summary`, in its order, with the lines of `std` left out.
fn json(locator: &Locator, program: &Program, hits: &Hits) -> Option<String> {
    let (mut run, mut all) = (0usize, 0usize);
    let mut functions = Vec::new();
    for function in locator.line_hits(program, hits)? {
        if function.std {
            continue;
        }
        let never: Vec<String> = function
            .lines
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(line, _)| line.to_string())
            .collect();
        let ran = function.lines.len() - never.len();
        run += ran;
        all += function.lines.len();
        let lines: Vec<String> = function
            .lines
            .iter()
            .map(|(line, count)| format!("{{\"line\":{line},\"hits\":{count}}}"))
            .collect();
        functions.push(format!(
            "{{\"name\":\"{}\",\"file\":\"{}\",\"lines_run\":{ran},\"lines_total\":{},\"never_ran\":[{}],\"lines\":[{}]}}",
            json_escape(&function.name),
            json_escape(&function.file),
            function.lines.len(),
            never.join(","),
            lines.join(",")
        ));
    }
    Some(format!(
        "{{\"functions\":[{}],\"total\":{{\"lines_run\":{run},\"lines_total\":{all}}}}}",
        functions.join(",")
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn function(name: &str, file: &str, lines: &[(usize, u64)]) -> FunctionHits {
        FunctionHits {
            name: name.to_string(),
            file: file.to_string(),
            std: false,
            lines: lines.iter().copied().collect(),
        }
    }

    #[test]
    fn a_name_with_a_newline_cannot_inject_a_record() -> Result<(), String> {
        let text = lcov(&[function(
            "f\nend_of_record\nSF:evil.osk",
            "a.osk\nSF:evil.osk",
            &[(1, 1)],
        )]);
        let records = text.lines().filter(|l| *l == "end_of_record").count();
        let sections = text.lines().filter(|l| l.starts_with("SF:")).count();
        if records == 1 && sections == 1 && text.contains("a.osk\\nSF:evil.osk") {
            Ok(())
        } else {
            Err(text)
        }
    }
}
