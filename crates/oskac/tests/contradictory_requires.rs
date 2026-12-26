// SPDX-License-Identifier: Apache-2.0
//! Contradictory `requires` clauses on the command line (ticket #1454,
//! ADR 0085): `oskac check --release` rejects the `requires` clauses of a
//! function that no integers can satisfy (`E0364`), and accepts every set
//! of clauses that some input satisfies.
//!
//! The golden files are `tests/golden/contradictory_requires/<case>.txt`.
//! To regenerate them after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test contradictory_requires` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::golden::assert_run_and_file;
use common::portable::Scratch;
use std::path::Path;
use std::process::{Command, Output};

/// Functions whose `requires` clauses no input satisfies, one diagnostic
/// each.
const CONTRADICTORY: &str = "\
struct Bounds {
    lo: Int,
}

impl Bounds {
    fn both(self)
        requires self.lo > 0
        requires self.lo < 0
    {
    }
}

trait Bounded {
    fn bound(self, x: Int)
        requires x > 0
        requires x < 0
}

impl Bounded for Bounds {
    fn bound(self, x: Int) {
    }
}

fn plain(x: Int)
    requires x > 0
    requires x < 0
{
}

fn reversed(x: Int)
    requires 0 < x
    requires 0 > x
{
}

fn one_clause(x: Int)
    requires x > 5 && x < 6
{
}

fn gap(x: Int, y: Int)
    requires x > 0
    requires y > 0
    requires x <= 0
{
}

fn either(x: Int)
    requires x < 0 || x > 10
    requires x >= 0
    requires x <= 10
{
}

fn negated(x: Int)
    requires !(x != 3)
    requires !(x >= 3 && x <= 3)
{
}

fn implied(x: Int)
    requires x > 0 implies x > 10
    requires x > 0
    requires x <= 10
{
}

fn above_max(x: Int)
    requires x > 9223372036854775807
{
}

fn below_min(x: Int)
    requires x < -9223372036854775808
{
}

fn below_zero(x: U8)
    requires x < 0
{
}

fn above_u8(x: U8)
    requires x >= 200
    requires x > 254
    requires x != 255
{
}

fn above_u64(x: U64)
    requires x > 18446744073709551615
{
}

fn outside_i8(x: I8)
    requires x != -128
    requires x <= -128
{
}

fn twice(x: Int)
    requires x == 1
    requires x == 2
    requires x == 3
{
}

fn stable(n: Int, s: String)
    requires n > 0
    requires s.len() > 0
    requires n < 0
{
}

fn main() {
}
";

/// Clauses that some input satisfies, or that the checker cannot judge.
const ACCEPTED: &str = "\
struct Source {
    n: Int,
}

impl Source {
    fn next(var self) -> Int {
        self.n = self.n + 1
        self.n
    }

    fn mutated(var self)
        requires self.n < 1
        requires self.next() > 0
        requires self.n > 0
    {
    }

    fn varies(var self)
        requires self.next() > 5
        requires self.next() < 3
    {
    }
}

fn at_max(x: Int)
    requires x >= 9223372036854775807
    requires x <= 9223372036854775807
{
}

fn at_min(x: Int)
    requires x <= -9223372036854775808
    requires x == -9223372036854775808
{
}

fn unsigned(a: U8, b: U32, c: U64)
    requires a <= 0
    requires a >= 0
    requires b > 4294967294
    requires c >= 18446744073709551615
{
}

fn beyond_int(x: U64)
    requires x > 9223372036854775807
{
}

fn either(x: Int)
    requires x > 0 || x < 0
    requires x < 0
{
}

fn negated(x: Int)
    requires !(x > 0 && x < 10)
    requires x > 0
{
}

fn implied(x: Int)
    requires x > 0 implies x < 0
    requires x < 5
{
}

fn two(x: Int, y: Int)
    requires x > 0
    requires y < 0
{
}

fn related(x: Int, y: Int)
    requires x < y
    requires y < x
{
}

fn computed(x: Int)
    requires x + 1 > 0
    requires x + 1 < 0
    requires x > 1 + 1
    requires x < 1 + 1
{
}

fn flags(x: Int, on: Bool)
    requires on || x > 0
    requires x < 0
{
}

fn lengths(xs: List<Int>)
    requires xs.len() > 3
    requires xs.len() < 2
{
}

fn floats(x: Float)
    requires x > 0.0
    requires x < 0.0
{
}

fn text(s: String)
    requires s > \"b\"
    requires s < \"a\"
{
}

fn main() {
}
";

fn scratch(name: &str, program: &str) -> Scratch {
    let dir = Scratch::new("contradictory_requires", name);
    std::fs::write(dir.join("app.osk"), program).expect("should write the program");
    dir
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

fn assert_golden(name: &str, program: &str, args: &[&str], code: i32) {
    let dir = scratch(name, program);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/contradictory_requires")
        .join(format!("{name}.txt"));
    let output = assert_run_and_file(&golden, &dir, args, "app.osk");
    assert_eq!(output.status.code(), Some(code));
}

#[test]
fn the_release_check_rejects_contradictory_requires() {
    assert_golden(
        "check_release",
        CONTRADICTORY,
        &["check", "app.osk", "--release"],
        1,
    );
}

#[test]
fn an_ordinary_check_accepts_contradictory_requires() {
    let dir = scratch("check", CONTRADICTORY);
    let output = oskac(&dir, &["check", "app.osk"]);
    assert_eq!(output.status.code(), Some(0));
}

#[test]
fn the_release_check_accepts_clauses_that_some_input_satisfies_or_it_cannot_judge() {
    let dir = scratch("accepted", ACCEPTED);
    let output = oskac(&dir, &["check", "app.osk", "--release"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn explain_describes_the_code_with_its_fix() {
    let output = oskac(Path::new(env!("CARGO_MANIFEST_DIR")), &["explain", "E0364"]);
    assert_eq!(output.status.code(), Some(0));
    let human = String::from_utf8_lossy(&output.stdout);
    assert!(
        human.contains("To fix it, ") && human.contains("\nFixed:\n"),
        "{human}"
    );
}
