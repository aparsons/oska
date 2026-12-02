// SPDX-License-Identifier: Apache-2.0
//! `oskac fmt [path] [--check] [--format=json]` and `oskac fmt -`: rewrite
//! Oska source into the one canonical style (`oska_syntax::format_source`).
//!
//! A file is formatted in place, through a new file beside it that then
//! replaces it in one step, as `oskac fix` writes (`package::Files`): never
//! through a symlink, and the original is untouched when anything fails. A
//! file the formatter refuses (a syntax error, a symlink, a file that
//! cannot be read) is never written. A package is its `.osk` files under
//! `src/` and `tests/`; `target/` and dependencies are not looked at.
//!
//! Exit codes: 0 nothing to change (with `--check`) or success, 1 `--check`
//! found a file that is not formatted, 2 a file was refused.

use std::path::Path;
use std::process::ExitCode;

use oska_syntax::{format_source, json_escape, Diagnostic, FormatError};

use crate::cli::Flags;
use crate::package::{self, Files};

/// The directories of a package whose `.osk` files are formatted.
const DIRECTORIES: [&str; 2] = ["src", "tests"];

/// A file, named under the directory its `Files` was opened on.
struct Item {
    /// As the report shows it.
    shown: String,
    /// Its names beneath the directory.
    names: Vec<String>,
}

/// What formatting one file came to.
enum Outcome {
    Unchanged,
    /// The new text.
    Changed(String),
    Refused(Refusal),
}

struct Refusal {
    message: String,
    diagnostics: Vec<Diagnostic>,
}

impl Refusal {
    fn message(message: String) -> Refusal {
        Refusal {
            message,
            diagnostics: Vec::new(),
        }
    }
}

/// What a run did, by file.
#[derive(Default)]
struct Report {
    formatted: Vec<String>,
    unchanged: Vec<String>,
    refused: Vec<(String, Refusal)>,
}

/// `oskac fmt [path]`.
pub fn command(path: Option<&str>, flags: Flags) -> ExitCode {
    let mut report = Report::default();
    match package::target(path) {
        package::Target::File(file) => {
            let (parent, name) = match package::parent_and_name(&file) {
                Ok(split) => split,
                Err(err) => {
                    eprintln!("error: cannot read {file}: {err}");
                    return ExitCode::from(2);
                }
            };
            match Files::open(parent) {
                Ok(files) => {
                    let item = Item {
                        shown: file.clone(),
                        names: vec![name.to_string()],
                    };
                    run_item(&files, &item, flags, &mut report);
                }
                Err(err) => report.refused.push((
                    file.clone(),
                    Refusal::message(format!("cannot read {file}: {err}")),
                )),
            }
        }
        package::Target::Dir(dir) => {
            let files = match Files::open(Path::new(&dir)) {
                Ok(files) => files,
                Err(err) => {
                    eprintln!("error: cannot read {dir}: {err}");
                    return ExitCode::from(2);
                }
            };
            let items = match collect(&dir, &mut report) {
                Ok(items) => items,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::from(2);
                }
            };
            if items.is_empty() && report.refused.is_empty() {
                eprintln!(
                    "error: `{dir}` has no `.osk` file under `src/` or `tests/`; nothing to format"
                );
                return ExitCode::from(2);
            }
            for item in &items {
                run_item(&files, item, flags, &mut report);
            }
        }
    }
    finish(&report, flags)
}

/// `oskac fmt -`: the module on standard input, formatted, on standard
/// output. With `--check` nothing is printed and the exit code says
/// whether it was already formatted.
pub fn stdin(flags: Flags) -> ExitCode {
    let Some(src) = crate::stdin::read() else {
        return ExitCode::from(2);
    };
    match format_source(&src) {
        Ok(out) if flags.check => ExitCode::from(u8::from(out != src)),
        Ok(out) => {
            out!("{out}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            let refusal = refusal_of(err, crate::stdin::PATH, &src);
            print_refusal(crate::stdin::PATH, &refusal);
            ExitCode::from(2)
        }
    }
}

/// Every `.osk` file under the package directories of `dir`, in name
/// order. A symlink, at any depth, is refused into `report`, and not
/// followed.
fn collect(dir: &str, report: &mut Report) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    for name in DIRECTORIES {
        let path = Path::new(dir).join(name);
        match std::fs::symlink_metadata(&path) {
            Err(_) => {}
            Ok(meta) if meta.file_type().is_symlink() => {
                report.refused.push((
                    package::from_here(dir, name),
                    Refusal::message(format!(
                        "refusing `{name}`: it is a symlink, and `oskac fmt` never writes \
                         through one"
                    )),
                ));
            }
            Ok(meta) if meta.is_dir() => {
                walk(dir, &path, &[name.to_string()], &mut items, report)?;
            }
            Ok(_) => {}
        }
    }
    Ok(items)
}

fn walk(
    dir: &str,
    path: &Path,
    relative: &[String],
    items: &mut Vec<Item>,
    report: &mut Report,
) -> Result<(), String> {
    let mut names: Vec<_> = std::fs::read_dir(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    names.sort();
    for name in names {
        let child_path = path.join(&name);
        let mut child = relative.to_vec();
        child.push(name.to_string_lossy().into_owned());
        let kind = std::fs::symlink_metadata(&child_path)
            .map_err(|e| format!("cannot read {}: {e}", child_path.display()))?
            .file_type();
        let shown = package::from_here(dir, &child.join("/"));
        if kind.is_symlink() {
            let message = format!(
                "refusing {shown}: it is a symlink, and `oskac fmt` never reads or writes \
                 through one"
            );
            report.refused.push((shown, Refusal::message(message)));
        } else if kind.is_dir() {
            walk(dir, &child_path, &child, items, report)?;
        } else if kind.is_file() && child_path.extension().is_some_and(|e| e == "osk") {
            items.push(Item {
                shown,
                names: child,
            });
        }
    }
    Ok(())
}

/// Format the file `item`, write it unless `--check`, and record it.
fn run_item(files: &Files, item: &Item, flags: Flags, report: &mut Report) {
    let names: Vec<&str> = item.names.iter().map(String::as_str).collect();
    match format_file(files, &names, &item.shown) {
        Outcome::Unchanged => report.unchanged.push(item.shown.clone()),
        Outcome::Refused(refusal) => report.refused.push((item.shown.clone(), refusal)),
        Outcome::Changed(text) => {
            if !flags.check {
                if let Err(err) = files.replace(&names, text.as_bytes()) {
                    let message =
                        format!("cannot write {}: {err}; the file is unchanged", item.shown);
                    report
                        .refused
                        .push((item.shown.clone(), Refusal::message(message)));
                    return;
                }
            }
            report.formatted.push(item.shown.clone());
        }
    }
}

fn format_file(files: &Files, names: &[&str], shown: &str) -> Outcome {
    let bytes = match files.read(names) {
        Ok(bytes) => bytes,
        Err(err) => return Outcome::Refused(read_refusal(shown, &err)),
    };
    let src = match String::from_utf8(bytes) {
        Ok(src) => src,
        Err(err) => {
            return Outcome::Refused(Refusal::message(format!("cannot read {shown}: {err}")));
        }
    };
    match format_source(&src) {
        Ok(out) if out == src => Outcome::Unchanged,
        Ok(out) => Outcome::Changed(out),
        Err(err) => Outcome::Refused(refusal_of(err, shown, &src)),
    }
}

/// A file that cannot be read: a symlink is named as one.
fn read_refusal(shown: &str, err: &std::io::Error) -> Refusal {
    let symlink = std::fs::symlink_metadata(shown).is_ok_and(|m| m.file_type().is_symlink());
    if symlink {
        Refusal::message(format!(
            "refusing {shown}: it is a symlink, and `oskac fmt` never writes through one"
        ))
    } else {
        Refusal::message(format!("cannot read {shown}: {err}"))
    }
}

fn refusal_of(err: FormatError, shown: &str, src: &str) -> Refusal {
    match err {
        FormatError::Syntax(diagnostic) => Refusal {
            message: "syntax error; the file is unchanged".to_string(),
            diagnostics: vec![diagnostic.locate(shown, src)],
        },
        other => Refusal::message(format!(
            "cannot format {shown}: {other}; the file is unchanged"
        )),
    }
}

fn print_refusal(shown: &str, refusal: &Refusal) {
    if refusal.diagnostics.is_empty() {
        eprintln!("error: {}", refusal.message);
    } else {
        eprint!("{}", crate::check::diagnostics_text(&refusal.diagnostics));
        eprintln!("error: {shown}: {}", refusal.message);
    }
}

fn finish(report: &Report, flags: Flags) -> ExitCode {
    if flags.json {
        out!("{}", to_json(report, flags.check));
    } else {
        for path in &report.formatted {
            outln!("{path}");
        }
        for (path, refusal) in &report.refused {
            print_refusal(path, refusal);
        }
    }
    if !report.refused.is_empty() {
        ExitCode::from(2)
    } else if flags.check && !report.formatted.is_empty() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// `{"check": bool, "formatted": [...], "unchanged": [...], "refused":
/// [{"path", "error", "diagnostics": [...]}]}`, one line. With `--check`,
/// `formatted` lists the files that are not formatted and were not
/// written.
fn to_json(report: &Report, check: bool) -> String {
    let paths = |list: &[String]| {
        list.iter()
            .map(|p| format!("\"{}\"", json_escape(p)))
            .collect::<Vec<_>>()
            .join(",")
    };
    let refused = report
        .refused
        .iter()
        .map(|(path, refusal)| {
            let diagnostics = refusal
                .diagnostics
                .iter()
                .map(Diagnostic::to_json)
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"path\":\"{}\",\"error\":\"{}\",\"diagnostics\":[{diagnostics}]}}",
                json_escape(path),
                json_escape(&refusal.message)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"check\":{check},\"formatted\":[{}],\"unchanged\":[{}],\"refused\":[{refused}]}}\n",
        paths(&report.formatted),
        paths(&report.unchanged)
    )
}
