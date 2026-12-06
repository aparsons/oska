// SPDX-License-Identifier: Apache-2.0
//! `dbg` shows each kind of value in one stable form on stderr and gives
//! the value back, and the intrinsics beside it (`todo`, the rotations,
//! `Env.secret`, `Secret` comparison) refuse what they must.

mod common;

use common::{assert_panics, run_fake, run_on};
use oska_run::FakeHost;

/// What `main` writes to stderr running `body` with `dbg` calls, after
/// `decls`.
fn dbg_lines(decls: &str, body: &str) -> String {
    let src = format!("{decls}\nfn main() {{\n{body}\n}}\n");
    let outcome = run_fake(&src, &[]);
    assert!(
        outcome.diagnostics.is_empty() && outcome.panic.is_none() && outcome.exit_code == 0,
        "{src} should run: {outcome:#?}"
    );
    outcome.stderr
}

#[test]
fn dbg_shows_scalars_text_and_bytes() {
    let shown = dbg_lines(
        "",
        "    let _ = dbg(())\n\
         \x20   let _ = dbg(true)\n\
         \x20   let _ = dbg(-7)\n\
         \x20   let _ = dbg(1.5)\n\
         \x20   let _ = dbg(\"a\\\"b\\\\c\\n\\t\\r\")\n\
         \x20   let _ = dbg(\"\".to_bytes())\n\
         \x20   let _ = dbg(\"hi\".to_bytes())",
    );
    assert_eq!(
        shown,
        "[dbg] ()\n[dbg] true\n[dbg] -7\n[dbg] 1.5\n\
         [dbg] \"a\\\"b\\\\c\\n\\t\\r\"\n[dbg] Bytes()\n[dbg] Bytes(6869)\n"
    );
}

#[test]
fn dbg_shows_structs_variants_lists_ranges_and_options() {
    let shown = dbg_lines(
        "struct Point { x: Int, y: Int }\nenum Shape { Dot, Line(Int, Int) }",
        "    let _ = dbg(Point(x: 1, y: 2))\n\
         \x20   let _ = dbg(Shape.Dot)\n\
         \x20   let _ = dbg(Shape.Line(3, 4))\n\
         \x20   let _ = dbg([1, 2])\n\
         \x20   let empty: List<Int> = []\n\
         \x20   let _ = dbg(empty)\n\
         \x20   let _ = dbg(0..3)\n\
         \x20   let _ = dbg(Some(5))",
    );
    assert_eq!(
        shown,
        "[dbg] Point(1, 2)\n[dbg] Shape.Dot\n[dbg] Shape.Line(3, 4)\n\
         [dbg] [1, 2]\n[dbg] []\n[dbg] 0..3\n[dbg] Option.Some(5)\n"
    );
}

#[test]
fn dbg_shows_closures_and_functions_without_their_bodies() {
    let shown = dbg_lines(
        "fn double(n: Int) -> Int {\n    n * 2\n}",
        "    let _ = dbg(|n: Int| n + 1)\n    let _ = dbg(double)",
    );
    assert_eq!(shown, "[dbg] <closure>\n[dbg] <fn>\n");
}

#[test]
fn dbg_gives_its_argument_back() {
    let src = "fn main(io: Stdout) {\n\
               \x20   let n = dbg(41) + 1\n\
               \x20   let _ = io.println(n.to_string())\n\
               }\n";
    let outcome = run_fake(src, &[]);
    assert_eq!(outcome.stdout, "42\n", "{outcome:#?}");
    assert_eq!(outcome.stderr, "[dbg] 41\n");
}

#[test]
fn dbg_shows_the_program_arguments() {
    let src = "fn main(args: Args) {\n    let _ = dbg(args)\n}\n";
    let outcome = run_fake(src, &["one", "t\"wo"]);
    assert_eq!(outcome.exit_code, 0, "{outcome:#?}");
    assert!(
        outcome.stderr.ends_with(", \"one\", \"t\\\"wo\"]\n"),
        "{}",
        outcome.stderr
    );
    assert!(outcome.stderr.starts_with("[dbg] Args[\""), "{outcome:#?}");
}

#[test]
fn a_missing_secret_panics_and_names_the_variable() {
    let src = "fn main(env: Env) {\n    let _ = env.secret(\"NOPE_KEY\")\n}\n";
    assert_panics(src, "P0020", "env.secret(\"NOPE_KEY\")");
    let outcome = run_fake(src, &[]);
    let message = outcome.panic.map(|p| p.message).unwrap_or_default();
    assert!(message.contains("`NOPE_KEY`"), "{message}");
}

#[test]
fn secret_comparison_tells_equal_from_unequal_and_different_lengths() {
    let src = "fn main(io: Stdout, env: Env) {\n\
               \x20   let a = env.secret(\"A\")\n\
               \x20   let b = env.secret(\"B\")\n\
               \x20   let c = env.secret(\"C\")\n\
               \x20   let ab = a.constant_time_eq_secret(b)\n\
               \x20   let ac = a.constant_time_eq_secret(c)\n\
               \x20   let a_short = a.constant_time_eq(\"abc\")\n\
               \x20   let a_long = a.constant_time_eq(\"abcdx\")\n\
               \x20   let a_same = a.constant_time_eq(\"abcd\")\n\
               \x20   let a_empty = a.constant_time_eq(\"\")\n\
               \x20   let _ = io.println(if ab { \"1\" } else { \"0\" })\n\
               \x20   let _ = io.println(if ac { \"1\" } else { \"0\" })\n\
               \x20   let _ = io.println(if a_short { \"1\" } else { \"0\" })\n\
               \x20   let _ = io.println(if a_long { \"1\" } else { \"0\" })\n\
               \x20   let _ = io.println(if a_same { \"1\" } else { \"0\" })\n\
               \x20   let _ = io.println(if a_empty { \"1\" } else { \"0\" })\n\
               }\n";
    let host = FakeHost::new()
        .with_env("A", "abcd")
        .with_env("B", "abcd")
        .with_env("C", "abce");
    let outcome = run_on(host, src, &[]);
    assert_eq!(outcome.stdout, "1\n0\n0\n0\n1\n0\n", "{outcome:#?}");
}

#[test]
fn rotations_wrap_bits_and_refuse_an_amount_past_the_width() {
    let src = "fn main(io: Stdout) {\n\
               \x20   let a: U8 = 129\n\
               \x20   let l = a.rotl(1).to_int()\n\
               \x20   let r = a.rotr(1).to_int()\n\
               \x20   let w: U32 = 1\n\
               \x20   let w32 = w.rotr(1).to_int()\n\
               \x20   let _ = io.println(\"{l} {r} {w32}\")\n\
               }\n";
    let outcome = run_fake(src, &[]);
    assert_eq!(outcome.stdout, "3 192 2147483648\n", "{outcome:#?}");
    let bad = "fn main() {\n    let a: U8 = 1\n    let _ = a.rotl(8)\n}\n";
    assert_panics(bad, "P0008", "a.rotl(8)");
    let bad = "fn main() {\n    let a: U64 = 1\n    let _ = a.rotr(64)\n}\n";
    assert_panics(bad, "P0008", "a.rotr(64)");
}

#[test]
fn todo_panics_when_reached() {
    assert_panics("fn main() {\n    todo()\n}\n", "P0003", "todo()");
}
