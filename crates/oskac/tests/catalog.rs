// SPDX-License-Identifier: Apache-2.0
//! The error-code catalog (spec #70, ticket #76).
//!
//! Every diagnostic code the toolchain can report is documented in
//! `docs/checker.md` (syntax and checker codes) or `docs/runtime.md`
//! (refusals and panics): a table row says what the code means and
//! whether a machine-applicable fix exists, and a pair of fenced blocks
//! under the table gives a short program that fails with that code and
//! the same program fixed:
//!
//! ```text
//! #### `E0300`
//!
//! ```oska error=E0300
//! ...
//! ```
//!
//! ```oska fixed=E0300
//! ...
//! ```
//! ```
//!
//! These tests keep four things in step: the codes the source defines, the
//! documented entries, `oskac explain`, and the site's `codes.json` and
//! per-code pages. They also run every example against the real
//! toolchain.
//!
//! A block may add the word `release` (checked as `oskac check --release`),
//! `note` (the codes of the report's informational notes count, which
//! are no diagnostics), `tests` (run as `oskac test`, for the `P001x` codes that only a
//! `test` block reaches), or a run limit such as `max-output=16`,
//! `max-steps=1000`, `timeout=50` or `max-memory=1048576` (run as `oskac
//! run` with that flag, for the limits' panics).
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use oska_check::limits::Limit;
use oska_run::{FakeHost, TestOptions, TestStatus};

#[path = "../src/fence.rs"]
mod fence;

use fence::{FenceLine, Fences};

/// Codes no program can reach, so they have no example: `E0170` is for the
/// prelude only (user code gets `E0132` instead), `P0005` is a second
/// line of defence behind the checker (`E0292`), `E0411` is a symlink,
/// which a documentation example cannot write, `E0391` is an output
/// path, `E0393` and `E0394` a `--target`, and `E0395`, `E0396` and
/// `E0397` `oskac release`'s version, key and name, which are no part of
/// a program, `P0047` and `P0048` are
/// defined ahead of the first function that panics with them (ADR 0027: a
/// function that needs a number, a statistic), and
/// `E0417` and `E0418` a package cache, which is a directory on disk, `E0419` to `E0421`
/// the resolution of the packages in one, `E0426` to `E0429` a lockfile and a cached package, `E0430` a widening in a cached package, `E0435` and `E0436` the lockfile that `--locked` refuses to change or that cannot be written, `E0437` a `--target wasm32` build that needs a refused capability, `E0438` a `--target wasm32` build that computes on a secret integer, `E0440` and `E0441` a build's `--embed`/`[[embed]]` manifest, which the catalog's examples check with no build flags, and
/// `E0171` a tree with an error node, which the parser makes only once it recovers (spec #1222),
/// `E0392` a fault in the native backend and `E0398` a bug in it, which no
/// program is meant to reach.
const UNREACHABLE: [&str; 31] = [
    "E0170", "E0171", "E0391", "E0392", "E0393", "E0394", "E0395", "E0396", "E0397", "E0398",
    "E0411", "E0417", "E0418", "E0419", "E0420", "E0421", "E0426", "E0427", "E0428", "E0429",
    "E0430", "E0435", "E0436", "E0437", "E0438", "E0440", "E0441", "E0442", "P0005", "P0047",
    "P0048",
];

/// How the meaning of a code with no example ends, after the reason why.
/// `oskac explain` and the code's page both show the meaning.
const NO_EXAMPLE: &str = "so it has no example.";

/// The docs that hold the catalog.
const CATALOG_DOCS: [&str; 2] = ["docs/checker.md", "docs/runtime.md"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn is_code(word: &str) -> bool {
    word.len() == 5 && word.starts_with(['E', 'P']) && word[1..].chars().all(|c| c.is_ascii_digit())
}

// ---- What the source defines ---------------------------------------------------

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot list {dir:?}: {e}")) {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every code written as a string literal, such as `"E0300"`, in the
/// source of the toolchain's crates.
fn defined_codes() -> BTreeSet<String> {
    let mut files = Vec::new();
    for krate in ["oska-syntax", "oska-check", "oska-run", "oska-native"] {
        rust_files(
            &repo_root().join("crates").join(krate).join("src"),
            &mut files,
        );
    }
    let mut codes = BTreeSet::new();
    for file in files {
        // A code is a quote, five characters, and a quote. Splitting on
        // quotes would lose its place at a `'"'` character literal.
        let text = read(&file);
        for (at, _) in text.match_indices('"') {
            if let Some(literal) = text.get(at + 1..at + 6) {
                if is_code(literal) && text[at + 6..].starts_with('"') {
                    codes.insert(literal.to_string());
                }
            }
        }
    }
    assert!(
        codes.contains("E0001") && codes.contains("E0300") && codes.contains("P0001"),
        "the source should be found and parsed, got {codes:?}"
    );
    codes
}

// ---- What the docs say ---------------------------------------------------------

/// One table row: a code, its meaning, and its fix cell, when the table
/// has one.
struct Row {
    code: String,
    meaning: String,
    fix: Option<String>,
    /// The applicability cell: a name, then any note on where it holds.
    applicability: Option<String>,
}

/// An example block under a code.
struct Example {
    code: String,
    /// `error` for the failing program, `fixed` for the fix.
    kind: String,
    words: Vec<String>,
    body: String,
    at: String,
}

fn rows_of(doc: &str) -> Vec<Row> {
    doc.lines()
        .filter_map(|line| {
            let inner = line.strip_prefix("| `")?.strip_suffix(" |")?;
            let (code, rest) = inner.split_once("` | ")?;
            if !is_code(code) {
                return None;
            }
            let cells: Vec<&str> = rest.split(" | ").collect();
            let unescape = |cell: &str| cell.replace("\\|", "|");
            Some(Row {
                code: code.to_string(),
                meaning: unescape(cells[0]),
                fix: cells.get(1).map(|c| unescape(c)),
                applicability: cells.get(2).map(|c| unescape(c)),
            })
        })
        .collect()
}

fn examples_of(doc: &str, file: &str) -> Vec<Example> {
    let mut out = Vec::new();
    let mut open: Option<Example> = None;
    let mut fences = Fences::default();
    for (index, line) in doc.lines().enumerate() {
        match fences.line(line) {
            FenceLine::Opens(info) => {
                let words: Vec<String> = info.split_whitespace().map(str::to_string).collect();
                let tagged = words.iter().skip(1).find_map(|w| {
                    let (kind, code) = w.split_once('=')?;
                    (["error", "fixed"].contains(&kind) && is_code(code))
                        .then(|| (kind.to_string(), code.to_string()))
                });
                let (kind, code) = tagged.unwrap_or_default();
                // A block with no tag is read, then dropped.
                open = Some(Example {
                    code,
                    kind,
                    words,
                    body: String::new(),
                    at: format!("{file}:{}", index + 1),
                });
            }
            FenceLine::Closes => {
                if let Some(done) = open.take().filter(|e| !e.code.is_empty()) {
                    out.push(done);
                }
            }
            FenceLine::Other => {
                if let Some(block) = &mut open {
                    block.body.push_str(line);
                    block.body.push('\n');
                }
            }
        }
    }
    assert!(open.is_none(), "{file}: a code block is never closed");
    out
}

struct Catalog {
    rows: Vec<Row>,
    examples: Vec<Example>,
}

fn catalog() -> Catalog {
    let mut rows = Vec::new();
    let mut examples = Vec::new();
    for file in CATALOG_DOCS {
        let doc = read(&repo_root().join(file));
        rows.extend(rows_of(&doc));
        examples.extend(examples_of(&doc, file));
    }
    Catalog { rows, examples }
}

impl Catalog {
    fn codes(&self) -> BTreeSet<String> {
        self.rows.iter().map(|r| r.code.clone()).collect()
    }

    fn example(&self, code: &str, kind: &str) -> Option<&Example> {
        self.examples
            .iter()
            .find(|e| e.code == code && e.kind == kind)
    }
}

// ---- Running an example --------------------------------------------------------

/// The codes `src` is refused or stopped with, per the toolchain, and
/// whether it ran to the end: for a program that fails, the codes of its
/// diagnostics or its panic; for one that does not, none.
fn codes_of(code: &str, example: &Example) -> BTreeSet<String> {
    let src = &example.body;
    let mut found = BTreeSet::new();
    if example.words.iter().any(|w| w == "package") {
        return package_codes_of(code, example);
    }
    if example.words.iter().any(|w| w == "tests") {
        let report = oska_run::test(src, &mut FakeHost::new(), TestOptions::default());
        found.extend(report.diagnostics.iter().map(|d| d.code.to_string()));
        for test in &report.tests {
            assert!(
                test.status != TestStatus::Skipped,
                "{}: a catalog test must not be skipped",
                example.at
            );
            found.extend(test.failure.iter().map(|d| d.code.to_string()));
        }
        assert!(!report.tests.is_empty(), "{}: no tests ran", example.at);
    } else if code.starts_with("E039") {
        // A native build refusal: the program checks, and the backend
        // refuses it.
        let report = oska_check::check_module(src);
        found.extend(report.diagnostics.iter().map(|d| d.code.to_string()));
        if let Some(program) = &report.program {
            if let Err(refusal) = oska_native::build(
                program,
                oska_native::Target::LinuxAarch64,
                &oska_native::Unplaced,
            ) {
                found.insert(refusal.code.to_string());
            }
        }
    } else if code.starts_with('P') || ["E0370", "E0371", "E0380"].contains(&code) {
        // A word such as `max-output=16` runs the example under that run
        // limit, as `oskac run --max-output=16` does: each limit's flag
        // without its `--`.
        let mut limits = oska_run::Limits::NONE;
        for word in &example.words {
            for limit in Limit::ALL {
                let name = limit.flag().trim_start_matches('-');
                let Some(value) = word.strip_prefix(name).and_then(|w| w.strip_prefix('=')) else {
                    continue;
                };
                let value = value.parse().ok().filter(|&v: &u64| v > 0);
                *limits.get_mut(limit) =
                    Some(value.unwrap_or_else(|| panic!("{}: a bad limit `{word}`", example.at)));
            }
        }
        let args = ["main.osk".to_string()];
        let outcome = oska_run::run_with_limits(src, &mut FakeHost::new(), &args, limits);
        found.extend(outcome.diagnostics.iter().map(|d| d.code.to_string()));
        found.extend(outcome.panic.iter().map(|d| d.code.to_string()));
    } else {
        let release = example.words.iter().any(|w| w == "release");
        // A word `today=2036-01-01` holds the example to the algorithm
        // policy on that date, as `oskac check --today` does.
        let policy_date = example
            .words
            .iter()
            .find_map(|w| w.strip_prefix("today="))
            .map(|date| oska_check::crypto_policy::Date::parse(date).expect("a date"));
        let report = oska_check::check_module_with(
            src,
            oska_check::CheckOptions {
                release,
                policy_date,
                crypto: oska_check::CryptoSettings {
                    fips: example.words.iter().any(|w| w == "fips"),
                    ..oska_check::CryptoSettings::default()
                },
                ..oska_check::CheckOptions::default()
            },
        );
        found.extend(report.diagnostics.iter().map(|d| d.code.to_string()));
        // A block marked `note` is about a note, which is no diagnostic.
        if example.words.iter().any(|w| w == "note") {
            found.extend(report.notes.iter().map(|d| d.code.to_string()));
        }
    }
    found
}

/// The files of a package example: a line `==> path <==` starts a file.
fn package_files(body: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in body.lines() {
        match line
            .strip_prefix("==> ")
            .and_then(|rest| rest.strip_suffix(" <=="))
        {
            Some(path) => files.push((path.to_string(), String::new())),
            None => {
                let (_, text) = files
                    .last_mut()
                    .expect("a package example starts with a `==> path <==` line");
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    files
}

/// The codes a package example gives: its files are written to a
/// directory, and `oskac check` (or `run`, or `test`, as the block says)
/// is run on it.
fn package_codes_of(code: &str, example: &Example) -> BTreeSet<String> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("catalog_package_{code}_{}", example.kind));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("should create the temp directory");
    for (path, text) in package_files(&example.body) {
        let file = dir.join(&path);
        std::fs::create_dir_all(file.parent().expect("a parent"))
            .expect("should create a directory");
        std::fs::write(&file, text).expect("should write the file");
    }
    let command = ["run", "test"]
        .into_iter()
        .find(|c| {
            example
                .words
                .iter()
                .any(|w| w == c || (*c == "test" && w == "tests"))
        })
        .unwrap_or("check");
    // A manifest example may name `github.com/acme/json@1.2.0`: the cache
    // holds json 1 and 2, so the fixed example resolves (the cache itself is the
    // subject of E0417 to E0421, which have no example).
    let cache = dir.with_file_name(format!("catalog_cache_{code}_{}", example.kind));
    for (path, version) in [("json", "1.2.0"), ("json/v2", "2.0.0")] {
        let package = cache.join(format!("v1/github.com/acme/{path}/{version}"));
        std::fs::create_dir_all(package.join("files/src")).expect("should create the cache");
        std::fs::write(
            package.join("commit"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .expect("should write the commit");
        std::fs::write(
            package.join("files/oska.toml"),
            format!("[package]\nname = \"json\"\nversion = \"{version}\"\n"),
        )
        .expect("should write the manifest");
        std::fs::write(
            package.join("files/src/parse.osk"),
            "// SPDX-License-Identifier: Apache-2.0\npub fn parse() -> Int {\n    1\n}\n",
        )
        .expect("should write the module");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args([command, &dir.to_string_lossy(), "--format=json"])
        .env("OSKA_PACKAGE_CACHE", &cache)
        // An example has no `oska.lock`: with `CI` set `--locked` would be
        // the default and refuse to write it (`E0435`).
        .env_remove("CI")
        .output()
        .expect("oskac should run");
    let mut found = BTreeSet::new();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for (at, _) in text.match_indices("\"code\":\"") {
        found.insert(text[at + 8..at + 13].to_string());
    }
    found
}

// ---- Tests ---------------------------------------------------------------------

#[test]
fn the_docs_document_exactly_the_codes_the_source_defines() {
    let catalog = catalog();
    let listed: Vec<&str> = catalog.rows.iter().map(|r| r.code.as_str()).collect();
    let documented = catalog.codes();
    assert_eq!(
        listed.len(),
        documented.len(),
        "each code should have one row across {CATALOG_DOCS:?}"
    );
    let defined = defined_codes();
    let undocumented: Vec<&String> = defined.difference(&documented).collect();
    let nonexistent: Vec<&String> = documented.difference(&defined).collect();
    assert!(
        undocumented.is_empty() && nonexistent.is_empty(),
        "codes with no row: {undocumented:?}; rows for codes that do not exist: {nonexistent:?}"
    );
}

#[test]
fn every_code_has_a_meaning_and_an_example_with_its_fix() {
    let catalog = catalog();
    let mut problems = Vec::new();
    for row in &catalog.rows {
        if row.meaning.trim().is_empty() {
            problems.push(format!("{}: no meaning", row.code));
        }
        let unreachable = UNREACHABLE.contains(&row.code.as_str());
        for kind in ["error", "fixed"] {
            let count = catalog
                .examples
                .iter()
                .filter(|e| e.code == row.code && e.kind == kind)
                .count();
            let wanted = usize::from(!unreachable);
            if count != wanted {
                problems.push(format!(
                    "{}: expected {wanted} `{kind}=` block, found {count}",
                    row.code
                ));
            }
        }
    }
    let documented = catalog.codes();
    for example in &catalog.examples {
        if !documented.contains(&example.code) {
            problems.push(format!(
                "{}: an example for {}, which has no row",
                example.at, example.code
            ));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn every_example_fails_with_exactly_its_code_and_every_fix_passes() {
    let catalog = catalog();
    let mut problems = Vec::new();
    for example in &catalog.examples {
        let found = codes_of(&example.code, example);
        let expected: BTreeSet<String> = match example.kind.as_str() {
            "error" => BTreeSet::from([example.code.clone()]),
            _ => BTreeSet::new(),
        };
        if found != expected {
            problems.push(format!(
                "{}: {} should give {expected:?}, but gives {found:?}",
                example.at, example.code
            ));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

// ---- oskac explain -------------------------------------------------------------

fn oskac(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .output()
        .expect("oskac should run")
}

fn stdout_of(args: &[&str]) -> String {
    let output = oskac(args);
    assert!(
        output.status.success(),
        "oskac {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("output should be UTF-8")
}

#[test]
fn explain_prints_the_entry_of_every_code() {
    let catalog = catalog();
    for row in &catalog.rows {
        let human = stdout_of(&["explain", &row.code]);
        assert!(human.starts_with(&format!("{}: ", row.code)), "{human}");
        assert!(human.contains(&row.meaning), "{}: {human}", row.code);
        for kind in ["error", "fixed"] {
            if let Some(example) = catalog.example(&row.code, kind) {
                for line in example.body.lines().filter(|l| !l.is_empty()) {
                    assert!(
                        human.contains(line),
                        "{}: `oskac explain` should show the {kind} example line {line:?}:\n{human}",
                        row.code
                    );
                }
            }
        }
        let json = stdout_of(&["explain", &row.code, "--format=json"]);
        assert!(
            json.starts_with(&format!("{{\"code\":\"{}\",\"message\":\"", row.code)),
            "{json}"
        );
        assert!(json.ends_with("}\n") && json.lines().count() == 1, "{json}");
        let machine = row.fix.as_ref().is_some_and(|f| !f.starts_with("None"));
        assert!(
            json.contains(&format!("\"machine_fix\":{machine},")),
            "{}: {json}",
            row.code
        );
    }
}

#[test]
fn explain_accepts_a_code_in_lower_case() {
    assert_eq!(
        stdout_of(&["explain", "e0300"]),
        stdout_of(&["explain", "E0300"])
    );
}

/// The site generator, written in Oska, has no way to tell one control
/// character from another, so it escapes a line break, a tab, and a
/// carriage return in JSON and nothing else. `oskac explain` escapes all of
/// them. They agree as long as the catalog holds no other.
#[test]
fn the_catalog_docs_hold_no_control_character_but_line_breaks_and_tabs() {
    for file in CATALOG_DOCS {
        let doc = read(&repo_root().join(file));
        let stray: Vec<char> = doc
            .chars()
            .filter(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            .collect();
        assert!(stray.is_empty(), "{file} holds {stray:?}");
    }
}

// ---- The site ------------------------------------------------------------------

/// The real generator, run on the real docs in a fake filesystem: what it
/// writes under `_site/`.
/// Built once per test program: a build takes seconds.
fn built_site() -> &'static BTreeMap<String, String> {
    static SITE: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
    SITE.get_or_init(build_site)
}

/// [`built_site`], built anew.
fn build_site() -> BTreeMap<String, String> {
    fn add(host: FakeHost, root: &Path, relative: &str) -> FakeHost {
        let path = root.join(relative);
        if path.is_dir() {
            let mut host = host.with_dir(relative);
            let mut names: Vec<_> = std::fs::read_dir(&path)
                .expect("a readable directory")
                .map(|e| e.expect("a directory entry").file_name())
                .collect();
            names.sort();
            for name in names {
                host = add(
                    host,
                    root,
                    &format!("{relative}/{}", name.to_string_lossy()),
                );
            }
            host
        } else {
            host.with_file(relative, &read(&path))
        }
    }
    let root = repo_root();
    let mut host = FakeHost::new();
    for relative in [
        "docs",
        "README.md",
        "GLOSSARY.md",
        "site/style.css",
        "site/search.js",
        "site/favicon.svg",
        "Cargo.toml",
    ] {
        host = add(host, &root, relative);
    }
    let build = read(&root.join("site/build.osk"));
    let outcome = oska_run::run(&build, &mut host, &["site/build.osk".to_string()]);
    assert!(
        outcome.exit_code == 0 && outcome.diagnostics.is_empty() && outcome.panic.is_none(),
        "the generator should succeed: {outcome:#?}"
    );
    host.files_under("_site")
}

#[test]
fn a_code_without_an_example_says_why_wherever_it_is_explained() {
    let catalog = catalog();
    let site = built_site();
    let docs: String = CATALOG_DOCS
        .iter()
        .map(|doc| read(&repo_root().join(doc)))
        .collect();
    let mut problems = Vec::new();
    for row in &catalog.rows {
        let has_example = catalog.examples.iter().any(|e| e.code == row.code);
        if has_example {
            if row.meaning.contains(NO_EXAMPLE) {
                problems.push(format!(
                    "{}: has an example, but says it has none",
                    row.code
                ));
            }
            continue;
        }
        if !row.meaning.contains(NO_EXAMPLE) {
            problems.push(format!(
                "{}: no example, and its meaning does not end `<why>, {NO_EXAMPLE}`",
                row.code
            ));
        }
        let note = format!("`{}` has no example: ", row.code);
        if !docs.contains(&note) {
            problems.push(format!(
                "{}: no `{note}<why>` sentence under its examples heading",
                row.code
            ));
        }
        if !stdout_of(&["explain", &row.code]).contains(NO_EXAMPLE) {
            problems.push(format!("{}: `oskac explain` does not say why", row.code));
        }
        let page = site.get(&format!("codes/{}.html", row.code));
        if !page.is_some_and(|page| page.contains(NO_EXAMPLE)) {
            problems.push(format!("{}: its page does not say why", row.code));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn the_site_has_a_page_per_code_and_codes_json_matches_explain() {
    let catalog = catalog();
    let site = built_site();
    let codes_json = site
        .get("codes.json")
        .expect("the site should publish codes.json");
    assert!(codes_json.starts_with("[\n") && codes_json.ends_with("\n]\n"));
    assert_eq!(
        codes_json.matches("{\"code\":\"").count(),
        catalog.rows.len(),
        "codes.json should hold one entry per code"
    );
    for row in &catalog.rows {
        // The entry `oskac explain` prints, with the URL of the code's
        // page after its last field.
        let entry = stdout_of(&["explain", &row.code, "--format=json"]);
        let fields = entry
            .trim_end()
            .strip_suffix('}')
            .unwrap_or_else(|| panic!("an object: {entry}"));
        let with_url = format!(
            "{fields},\"url\":\"https://oskalang.dev/codes/{}.html\"}}",
            row.code
        );
        assert!(
            codes_json.contains(&with_url),
            "codes.json should hold the entry `oskac explain {} --format=json` prints, with its url:\n{with_url}",
            row.code
        );
        let page = site
            .get(&format!("codes/{}.html", row.code))
            .unwrap_or_else(|| panic!("the site should have a page for {}", row.code));
        assert!(page.contains(&format!("<h1 id=\"{}\">", row.code.to_lowercase())));
        // The page shows the fix's applicability that `explain` gives.
        let applicability = entry
            .split_once("\"fix_applicability\":\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(name, _)| name);
        let shown = "<strong>Fix applicability:</strong>";
        // A note after the name, such as `on main, maybe elsewhere`, is
        // shown after it.
        let note = row
            .applicability
            .as_deref()
            .and_then(|cell| cell.split_once(' '))
            .map_or(String::new(), |(_, note)| format!(" {note}"));
        match applicability {
            Some(name) => assert!(
                page.contains(&format!("{shown} <code>{name}</code>{note}.")),
                "{}: the page should show the applicability {name}{note}",
                row.code
            ),
            None => assert!(
                !page.contains(shown),
                "{}: no fix, no applicability",
                row.code
            ),
        }
    }
    let index = site.get("codes/index.html").expect("an index of the codes");
    for row in &catalog.rows {
        assert!(
            index.contains(&format!("href=\"/codes/{}.html\"", row.code)),
            "the index should link {}",
            row.code
        );
    }
}
