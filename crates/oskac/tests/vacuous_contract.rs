// SPDX-License-Identifier: Apache-2.0
//! Vacuous contracts on the command line (ticket #1453, ADR 0085):
//! `oskac check --release` rejects a constant clause (`E0361`), a
//! comparison of a value with itself (`E0362`) and an `ensures` that never
//! uses the result (`E0363`); a plain `oskac check` accepts them;
//! `oskac obligations` and `oskac verify` report them; and no program the
//! repository ships, and no `std` module, is newly refused.
//!
//! Each golden case writes its program into a fresh scratch directory,
//! runs the real binary there, and compares the exit code, stdout, stderr
//! and the program afterwards with
//! `tests/golden/vacuous_contract/<case>.txt`. To regenerate the golden
//! files after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test vacuous_contract` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::golden::assert_run_and_file;
use common::portable::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Each kind of vacuous clause: on a function, an inherent method and a
/// trait method.
const VACUOUS: &str = "\
struct Counter {
    n: Int,
}

impl Counter {
    fn get(self) -> Int
        ensures |r| self.n == self.n
    {
        self.n
    }
}

trait Sized {
    fn size(self) -> Int
        ensures |_| true
}

impl Sized for Counter {
    fn size(self) -> Int {
        self.n
    }
}

fn always(n: Int) -> Int
    requires true
    ensures |r| true
{
    n
}

fn never(n: Int) -> Int
    requires false
    ensures |r| r > n && false
{
    n
}

fn folded(n: Int) -> Int
    requires 1 < 2
    requires !(n > 0 && false)
    requires \"a\" != \"b\"
    requires \"b\" < \"a\"
    requires () == ()
    ensures |r| r > 0 || true
{
    n
}

fn itself(n: Int, xs: List<Int>) -> Int
    requires n >= n
    requires xs != xs
    requires n + 1 > 0 && n + 1 < n + 1
    ensures |r| r == r
{
    n
}

fn silent(n: Int) -> Int
    ensures |r| n > 0
    ensures |_| n > 1
    ensures |r| [1].all(|r| r > 0)
{
    n
}

fn main(out: Stdout) -> Result<(), IoError> {
    let c = Counter(n: 1)
    let total = c.get() + c.size() + always(1) + never(1) + folded(1) + itself(1, []) + silent(2)
    out.println(\"{total}\")
}
";

/// Comparisons of a value with itself where the value is or holds a
/// `Float`, or may, and clauses close to the rule that say something.
const ACCEPTED: &str = "\
struct Point {
    x: Float,
}

struct Wrapped {
    points: List<Point>,
}

enum Reading {
    Missing,
    Value(Float),
}

impl Eq for Point {
    fn eq(self, other: Point) -> Bool {
        self.x == other.x
    }
}

impl Eq for Wrapped {
    fn eq(self, other: Wrapped) -> Bool {
        self.points.len() == other.points.len()
    }
}

impl Eq for Reading {
    fn eq(self, other: Reading) -> Bool {
        true
    }
}

struct Source {
    n: Int,
}

impl Source {
    fn next(var self) -> Int {
        self.n = self.n + 1
        self.n
    }

    fn drain(var self) -> Int
        requires self.next() < self.next()
        requires self.n + self.next() != self.n + self.next()
    {
        self.n
    }

    fn reset(var self)
        ensures |_| self.n == 0
    {
        self.n = 0
    }
}

fn lengths(xs: List<Int>) -> Int
    requires xs.len() >= xs.len()
    ensures |r| r >= 0
{
    xs.len()
}

fn nothing(n: Int)
    ensures |_| n > 0
{
}

fn written(n: Int) -> ()
    ensures |r| n > 0
{
}

fn number(x: Float) -> Float
    requires x == x
    ensures |r| r <= r
{
    x
}

fn holders(p: Point, w: Wrapped, xs: List<Float>, m: Option<Float>, v: Reading) -> Int
    requires p == p
    requires w == w
    requires xs == xs
    requires m == m
    requires v == v
    requires p.x == p.x
    ensures |r| r > 0
{
    1
}

fn generic<T: Eq>(x: T) -> T
    requires x == x
    ensures |r| r == x
{
    x
}

fn close(n: Int, s: String) -> Int
    requires n > 0 || n < 0
    requires s != \"a\"
    requires s.len() >= n
    ensures |r| r >= n
{
    n
}

fn main() {
    let _ = number(1.0)
    let _ = holders(Point(x: 1.0), Wrapped(points: []), [], None, Reading.Missing)
    let _ = generic(1)
    var source = Source(n: 0)
    let _ = source.drain()
    source.reset()
    let _ = lengths([])
    nothing(1)
    written(1)
    let _ = close(1, \"bb\")
}
";

fn scratch(name: &str, program: &str) -> Scratch {
    let dir = Scratch::new("vacuous_contract", name);
    std::fs::write(dir.join("app.osk"), program).expect("should write the program");
    dir
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

/// Run `oskac args` in a scratch directory holding `program` and compare
/// the run with the golden file `name`.
fn assert_golden(name: &str, program: &str, args: &[&str], code: i32) {
    let dir = scratch(name, program);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/vacuous_contract")
        .join(format!("{name}.txt"));
    let output = assert_run_and_file(&golden, &dir, args, "app.osk");
    assert_eq!(output.status.code(), Some(code));
}

#[test]
fn the_release_check_rejects_each_vacuous_clause() {
    assert_golden(
        "check_release",
        VACUOUS,
        &["check", "app.osk", "--release"],
        1,
    );
}

#[test]
fn an_ordinary_check_accepts_vacuous_clauses() {
    assert_golden("check", VACUOUS, &["check", "app.osk"], 0);
}

#[test]
fn the_release_check_accepts_a_float_a_call_a_unit_result_and_a_clause_that_says_something() {
    let dir = scratch("accepted", ACCEPTED);
    let output = oskac(&dir, &["check", "app.osk", "--release"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

const ONE_OF_EACH: &str = "\
fn f(n: Int) -> Int
    requires true
    ensures |r| r == r
    ensures |r| n > 0
{
    n
}

fn main() {
    let _ = f(1)
}
";

#[test]
fn obligations_lists_each_vacuous_clause() {
    assert_golden("obligations", ONE_OF_EACH, &["obligations", "app.osk"], 0);
}

#[test]
fn verify_fails_the_release_check_on_a_vacuous_clause() {
    let dir = scratch("verify", ONE_OF_EACH);
    let output = oskac(&dir, &["verify", "app.osk", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let json = text(&output.stdout);
    assert!(
        json.contains("\"release\": {\"status\":\"fail\",\"errors\":3,"),
        "{json}"
    );
}

#[test]
fn explain_describes_each_code_with_its_fix() {
    for code in ["E0361", "E0362", "E0363"] {
        let output = oskac(Path::new(env!("CARGO_MANIFEST_DIR")), &["explain", code]);
        assert_eq!(output.status.code(), Some(0));
        let human = text(&output.stdout);
        assert!(
            human.contains("To fix it, ")
                && human.contains("\nFixed:\n")
                && human.contains("ensures |r|"),
            "{human}"
        );
    }
}

// ---- The repository's own programs --------------------------------------

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("should read the directory")
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    entries
}

/// The vacuous-contract lines of a release check of `path`.
fn vacuous(dir: &Path, path: &Path) -> Vec<String> {
    let path = path.to_str().expect("a UTF-8 path");
    let output = oskac(dir, &["check", path, "--release"]);
    format!("{}{}", text(&output.stdout), text(&output.stderr))
        .lines()
        .filter(|l| {
            ["E0361", "E0362", "E0363", "E0364"]
                .iter()
                .any(|c| l.contains(c))
        })
        .map(str::to_string)
        .collect()
}

/// No example, and no start or solution of an eval task, is newly refused.
#[test]
fn no_example_and_no_eval_task_has_a_vacuous_contract() {
    let mut programs = entries(&repo().join("examples"));
    for task in entries(&repo().join("eval/tasks")) {
        programs.push(task.join("start"));
        programs.extend(entries(&task.join("solutions")));
    }
    let refused: Vec<String> = programs
        .iter()
        .filter(|p| p.is_dir() || p.extension().is_some_and(|x| x == "osk"))
        .flat_map(|p| vacuous(&repo(), p))
        .collect();
    assert!(refused.is_empty(), "{refused:#?}");
}

/// No `std` module is newly refused: a program that imports one has its
/// contracts judged with its own.
#[test]
fn no_std_module_has_a_vacuous_contract() {
    let mut modules = 0;
    let mut refused = Vec::new();
    for file in entries(&repo().join("crates/oska-check/src/std")) {
        let name = file
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("a module name");
        let dir = scratch(
            &format!("std_{name}"),
            &format!("use std.{name}\n\nfn main() {{}}\n"),
        );
        refused.extend(vacuous(&dir, Path::new("app.osk")));
        modules += 1;
    }
    assert!(modules > 40, "found {modules} modules");
    assert!(refused.is_empty(), "{refused:#?}");
}
