// SPDX-License-Identifier: Apache-2.0
//! Spec #1222, ticket #1235 (ADR 0066): the mutation sweep. Every valid
//! `.osk` file in the repo is broken in three ways, at many places: cut at
//! a line, one token deleted, one stray token inserted. For each broken
//! copy the parser must end without a panic; every error span must lie
//! inside the copy; the error count must stay under the cap; the items
//! wholly before the damage must parse to the same tree as in the
//! original; and the copy must not build or run.
//!
//! "Does not build or run" is the program `oskac build`, `run` and `test`
//! take from a check report: `CheckReport::runnable` (`oskac`'s
//! `build_report`, `run` and `test` all start from it). A broken copy has
//! none.
//!
//! A bounded deterministic sample runs by default (pull requests). With
//! `OSKA_RECOVERY_SWEEP=full` in the environment, the sample is twenty
//! times denser (set by hand until a workflow edit sets it in `main`'s CI
//! job; every mutation of every file would be about a million copies).

#![expect(
    clippy::expect_used,
    clippy::print_stderr,
    reason = "test code: a failed expect fails the test, and the sweep reports on stderr"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use oska_check::check_module;
use oska_syntax::ast::Item;
use oska_syntax::{lex, parse_module_result, TokenKind};

/// The most syntax errors one parse lists (`MAX_SYNTAX_ERRORS` in
/// `oska-syntax`, 100).
const ERROR_CAP: usize = 100;

/// Mutations of each kind per file in the pull-request sample. Spread
/// evenly over the file, from a start that depends on the file.
const SAMPLE_PER_KIND: usize = 2;

/// Mutations of each kind per file in the full sweep. Every cut, deletion
/// and insertion of every file is about a million broken copies (measured:
/// over 50 minutes), too many for one CI job, so the full sweep is the
/// same even spread, denser.
const FULL_PER_KIND: usize = 40;

/// No copy may take longer than this to parse and check. A loop never
/// ends; this ends the run and names the copy.
const WATCHDOG: Duration = Duration::from_secs(120);

/// Stray tokens, taken in turn: closers, an opener, a separator, an
/// operator, a keyword, and a string left open.
const STRAYS: [&str; 9] = [")", "}", "]", "(", ",", "=", "fn", "\"", "{"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cut,
    Delete,
    Insert,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Delete => "delete",
            Self::Insert => "insert",
        }
    }
}

/// One broken copy: its text, and the offset of the first byte of the
/// original that it changes.
struct Copy {
    kind: Kind,
    at: usize,
    /// The stray `{` that starts a line continues the line before it
    /// (the lexer's rule), so the item before it is part of the damage.
    joins_previous: bool,
    text: String,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

/// Every `.osk` file under `dir`, in path order, leaving out build output
/// and version control.
fn osk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry").path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = name.unwrap_or_default();
        if path.is_dir() {
            if !matches!(name.as_str(), "target" | ".git" | "node_modules") {
                osk_files(&path, out);
            }
        } else if name.ends_with(".osk") {
            out.push(path);
        }
    }
}

/// The offsets in `0..n` that a sample takes: at most `budget`, evenly
/// spread, from a start that depends on `salt`. All of them when `budget`
/// is `None` or `n` is small.
fn picks(n: usize, budget: Option<usize>, salt: usize) -> Vec<usize> {
    match budget {
        Some(b) if n > b => {
            let step = n / b;
            (0..b)
                .map(|i| (salt % step + i * step).min(n - 1))
                .collect()
        }
        _ => (0..n).collect(),
    }
}

fn copies(src: &str, budget: Option<usize>, salt: usize) -> Vec<Copy> {
    let mut out = Vec::new();
    // Cuts at the start of each line after the first.
    let starts: Vec<usize> = src
        .match_indices('\n')
        .map(|(i, _)| i + 1)
        .filter(|&i| i < src.len())
        .collect();
    for i in picks(starts.len(), budget, salt) {
        let at = starts[i];
        out.push(Copy {
            kind: Kind::Cut,
            at,
            joins_previous: false,
            text: src[..at].to_string(),
        });
    }
    // Tokens with text of their own (a line break token has none worth
    // deleting: the line break stays).
    let tokens: Vec<_> = lex(src)
        .expect("a valid file lexes")
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Newline) && t.span.end > t.span.start)
        .collect();
    for i in picks(tokens.len(), budget, salt + 1) {
        let span = tokens[i].span;
        out.push(Copy {
            kind: Kind::Delete,
            at: span.start,
            joins_previous: false,
            text: format!("{}{}", &src[..span.start], &src[span.end..]),
        });
    }
    for i in picks(tokens.len(), budget, salt + 2) {
        let at = tokens[i].span.start;
        let stray = STRAYS[(i + salt) % STRAYS.len()];
        out.push(Copy {
            kind: Kind::Insert,
            at,
            joins_previous: stray == "{",
            text: format!("{}{stray} {}", &src[..at], &src[at..]),
        });
    }
    out
}

/// What went wrong with one copy, if anything.
fn judge(original: &[Item], copy: &Copy) -> Option<String> {
    let text = copy.text.as_str();
    let parsed = std::panic::catch_unwind(|| parse_module_result(text));
    let Ok(result) = parsed else {
        return Some("the parser panicked".to_string());
    };
    for e in &result.errors {
        let s = e.span;
        if s.start > s.end || s.end > text.len() {
            return Some(format!("{} has a span {s:?} outside the file", e.code));
        }
        if !text.is_char_boundary(s.start) || !text.is_char_boundary(s.end) {
            return Some(format!("{} has a span {s:?} inside a character", e.code));
        }
    }
    if result.errors.len() > ERROR_CAP {
        return Some(format!("{} errors, over the cap", result.errors.len()));
    }
    for item in &result.module.items {
        if item.span.start > item.span.end || item.span.end > text.len() {
            return Some(format!(
                "an item has a span {:?} outside the file",
                item.span
            ));
        }
    }
    // The items wholly before the damage are the original's.
    let mut before = original
        .iter()
        .take_while(|i| i.span.end <= copy.at)
        .count();
    if copy.joins_previous {
        before = before.saturating_sub(1);
    }
    let kept = &result.module.items;
    if kept.len() < before || kept[..before] != original[..before] {
        return Some(format!(
            "the {before} items before the damage differ from the original's"
        ));
    }
    let broken = !result.errors.is_empty() || result.module.has_error_node();
    if broken {
        if result.errors.is_empty() {
            return Some("an error node and no error".to_string());
        }
        let report = check_module(text);
        if report.runnable().is_some() {
            return Some("a broken copy has a program to build or run".to_string());
        }
    }
    None
}

#[test]
fn no_broken_copy_of_a_valid_repo_file_panics_loops_or_builds() {
    let full = std::env::var("OSKA_RECOVERY_SWEEP").is_ok_and(|v| v == "full");
    let root = repo_root();
    let mut files = Vec::new();
    osk_files(&root, &mut files);

    // The valid files: those that parse with no error.
    let mut valid: Vec<(String, String, Vec<Item>)> = Vec::new();
    for path in &files {
        let Ok(src) = std::fs::read_to_string(path) else {
            continue;
        };
        let result = parse_module_result(&src);
        if result.errors.is_empty() && !result.module.has_error_node() {
            let name = path.strip_prefix(&root).unwrap_or(path);
            valid.push((name.display().to_string(), src, result.module.items));
        }
    }
    assert!(
        valid.len() > 100,
        "the sweep found only {} valid files",
        valid.len()
    );

    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let in_flight: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let started = Instant::now();
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(8);

    std::thread::scope(|scope| {
        // The watchdog: no copy finishes for too long means a loop.
        scope.spawn(|| {
            let mut last = (0, Instant::now());
            while next.load(Ordering::SeqCst) < valid.len() + threads {
                std::thread::sleep(Duration::from_millis(500));
                let now = done.load(Ordering::SeqCst);
                if now != last.0 {
                    last = (now, Instant::now());
                } else if last.1.elapsed() > WATCHDOG {
                    eprintln!(
                        "the parser did not end within {WATCHDOG:?}; in flight: {:?}",
                        in_flight.lock().expect("lock")
                    );
                    std::process::exit(1);
                }
            }
        });
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some((name, src, items)) = valid.get(i) else {
                    break;
                };
                let budget = Some(if full { FULL_PER_KIND } else { SAMPLE_PER_KIND });
                for copy in copies(src, budget, i) {
                    in_flight.lock().expect("lock").push(format!(
                        "{name} {} at {}",
                        copy.kind.name(),
                        copy.at
                    ));
                    let verdict = judge(items, &copy);
                    in_flight.lock().expect("lock").pop();
                    done.fetch_add(1, Ordering::SeqCst);
                    if let Some(why) = verdict {
                        failures.lock().expect("lock").push(format!(
                            "{name}: {} at byte {}: {why}",
                            copy.kind.name(),
                            copy.at
                        ));
                    }
                }
            });
        }
    });

    eprintln!(
        "recovery sweep ({}): {} files, {} broken copies, {:?}",
        if full { "full" } else { "sample" },
        valid.len(),
        done.load(Ordering::SeqCst),
        started.elapsed()
    );
    let mut failures = failures.into_inner().expect("lock");
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} broken copies failed; the first {}:\n{}",
        failures.len(),
        failures.len().min(25),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
