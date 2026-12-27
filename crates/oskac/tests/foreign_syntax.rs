// SPDX-License-Identifier: Apache-2.0
//! Code written in another language's habit on the command line (ticket
//! #1455): the error says the Oska form, and keeps its code.
//!
//! The golden files are `tests/golden/foreign_syntax/<construct>.txt`.
//! To regenerate them after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test foreign_syntax` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

mod common;

use common::golden::assert_run_and_file;
use common::portable::Scratch;
use std::path::Path;
use std::process::{Command, Output};

struct Case {
    name: &'static str,
    /// The program in the foreign habit, refused with `code`.
    bad: &'static str,
    code: &'static str,
    /// What the message quotes from the other language.
    foreign: &'static [&'static str],
    /// A program using every Oska form the message suggests, as written.
    good: &'static str,
}

const ADD: &str = "fn add(a: Int, b: Int) -> Int { return a + b }\n";

const CASES: &[Case] = &[
    Case {
        name: "def",
        bad: "def add(a, b):\n    return a + b\n",
        code: "E0107",
        foreign: &["def"],
        good: ADD,
    },
    Case {
        name: "function",
        bad: "function add(a, b) {\n    return a + b\n}\n",
        code: "E0107",
        foreign: &["function"],
        good: ADD,
    },
    Case {
        name: "func",
        bad: "pub func add(a int) int {\n    return a\n}\n",
        code: "E0107",
        foreign: &["func"],
        good: ADD,
    },
    Case {
        name: "fun",
        bad: "fun add(a: Int): Int {\n    return a\n}\n",
        code: "E0107",
        foreign: &["fun"],
        good: ADD,
    },
    Case {
        name: "nested_def",
        bad: "fn main() {\n    def double(n) {\n    }\n}\n",
        code: "E0101",
        foreign: &["def"],
        good: "fn main() {\n    let double = |n: Int| n * 2\n}\n",
    },
    Case {
        name: "method_def",
        bad: "struct Point { x: Int }\nimpl Point {\n    def get(self) {\n    }\n}\n",
        code: "E0101",
        foreign: &["def"],
        good: ADD,
    },
    Case {
        name: "class",
        bad: "class Point {\n}\n",
        code: "E0107",
        foreign: &["class"],
        good: "struct Point { x: Int }\n\
               impl Point { fn get(self) -> Int { return self.x } }\n",
    },
    Case {
        name: "interface",
        bad: "interface Area {\n}\n",
        code: "E0107",
        foreign: &["interface"],
        good: "trait Area { fn area(self) -> Int }\n",
    },
    Case {
        name: "import",
        bad: "import std.sql\n",
        code: "E0107",
        foreign: &["import"],
        good: "use std.sql\n",
    },
    Case {
        name: "from_import",
        bad: "from std.sql import Db\n",
        code: "E0107",
        foreign: &["from"],
        good: "use std.sql.{Db}\n",
    },
    Case {
        name: "var_at_module_level",
        bad: "var limit = 10\n",
        code: "E0107",
        foreign: &["var"],
        good: "const LIMIT: Int = 10\nfn main() {\n    var x = 1\n}\n",
    },
    Case {
        name: "const_in_a_body",
        bad: "fn main() {\n    const x = 1\n}\n",
        code: "E0100",
        foreign: &["const"],
        good: "fn main() {\n    let x = 1\n}\n",
    },
    Case {
        name: "let_mut",
        bad: "fn main() {\n    let mut x = 1\n}\n",
        code: "E0104",
        foreign: &["let mut"],
        good: "fn main() {\n    var x = 1\n}\n",
    },
    Case {
        name: "c_style_for",
        bad: "fn main() {\n    for (var i = 0; i < 10; i++) {\n    }\n}\n",
        code: "E0101",
        foreign: &["for"],
        good: "fn main() {\n    for i in 0..10 { }\n    var i = 0\n    \
               while i < 10 { i = i + 1 }\n}\n",
    },
    Case {
        name: "for_without_in_keyword",
        bad: "fn main() {\n    for i := 0; i < 10; i++ {\n    }\n}\n",
        code: "E0101",
        foreign: &["for"],
        good: "fn main() {\n    for i in 0..10 { }\n    var i = 0\n    \
               while i < 10 { i = i + 1 }\n}\n",
    },
    Case {
        name: "parenthesised_for",
        bad: "fn main() {\n    for (x in [1]) {\n    }\n}\n",
        code: "E0101",
        foreign: &["for", "in"],
        good: "fn main() {\n    let xs = [1]\n    for x in xs { }\n}\n",
    },
    Case {
        name: "for_of",
        bad: "fn main() {\n    for x of [1] {\n    }\n}\n",
        code: "E0101",
        foreign: &["for", "in"],
        good: "fn main() {\n    let xs = [1]\n    for x in xs { }\n}\n",
    },
    Case {
        name: "f_string",
        bad: "fn main() {\n    let n = 1\n    let s = f\"n is {n}\"\n}\n",
        code: "E0004",
        foreign: &["f"],
        good: "fn main() {\n    let n = 1\n    let s = \"n is {n}\"\n}\n",
    },
    Case {
        name: "f_string_without_holes",
        bad: "fn main() {\n    let s = f\"hello\"\n}\n",
        code: "E0311",
        foreign: &["f"],
        good: "fn main() {\n    let n = 1\n    let s = \"n is {n}\"\n}\n",
    },
    Case {
        name: "template_string",
        bad: "fn main() {\n    let s = `hello`\n}\n",
        code: "E0001",
        foreign: &["$"],
        good: "fn main() {\n    let name = \"a\"\n    let s = \"hello {name}\"\n}\n",
    },
    Case {
        name: "single_quotes",
        bad: "fn main() {\n    let s = 'hello'\n}\n",
        code: "E0001",
        foreign: &["$"],
        good: "fn main() {\n    let name = \"a\"\n    let s = \"hello {name}\"\n}\n",
    },
    Case {
        name: "plus_equals",
        bad: "fn main() {\n    var total = 1\n    total += 2\n}\n",
        code: "E0100",
        foreign: &["+="],
        good: "fn main() {\n    var total: Int = 1\n    total = total + 2\n    \
               let a = \"x\"\n    let b = \"y\"\n    let s = \"{a}{b}\"\n}\n",
    },
    Case {
        name: "minus_equals_an_expression",
        bad: "fn main() {\n    var total = 1\n    total -= 2 * 3\n}\n",
        code: "E0100",
        foreign: &["-="],
        good: "fn main() {\n    var total = 1\n    total = total - (2 * 3)\n}\n",
    },
    Case {
        name: "increment",
        bad: "fn main() {\n    var i = 1\n    i++\n}\n",
        code: "E0100",
        foreign: &["++"],
        good: "fn main() {\n    var i: Int = 1\n    i = i + 1\n    \
               var f: Float = 1.0\n    var i = f\n    i = i + 1.0\n}\n",
    },
    Case {
        name: "decrement",
        bad: "fn main() {\n    var i = 1\n    i--\n}\n",
        code: "E0100",
        foreign: &["--"],
        good: "fn main() {\n    var i: Int = 1\n    i = i - 1\n    \
               var f: Float = 1.0\n    var i = f\n    i = i - 1.0\n}\n",
    },
    Case {
        name: "strict_equality",
        bad: "fn main() {\n    let same = 1 === 1\n}\n",
        code: "E0100",
        foreign: &["==="],
        good: "fn main() {\n    let same = 1 == 1\n}\n",
    },
    Case {
        name: "and",
        bad: "fn main() {\n    if true and false {\n    }\n}\n",
        code: "E0101",
        foreign: &["and"],
        good: "fn main() {\n    let a = true\n    let b = true\n    let c = a && b\n}\n",
    },
    Case {
        name: "or",
        bad: "fn main() {\n    let c = true or false\n}\n",
        code: "E0101",
        foreign: &["or"],
        good: "fn main() {\n    let a = true\n    let b = true\n    let c = a || b\n}\n",
    },
    Case {
        name: "not",
        bad: "fn main() {\n    let done = true\n    if not done {\n    }\n}\n",
        code: "E0101",
        foreign: &["not"],
        good: "fn main() {\n    let done = true\n    let c = !done\n}\n",
    },
    Case {
        name: "elif",
        bad: "fn main() {\n    if true {\n    } elif false {\n    }\n}\n",
        code: "E0101",
        foreign: &["elif"],
        good: "fn main() {\n    if true {\n    } else if false {\n    }\n}\n",
    },
    Case {
        name: "switch",
        bad: "fn main() {\n    let x = 1\n    switch x {\n    }\n}\n",
        code: "E0101",
        foreign: &["switch"],
        good: "fn main() {\n    let x = 1\n    let y = match x { _ => 0 }\n}\n",
    },
    Case {
        name: "lambda",
        bad: "fn main() {\n    let f = lambda x: x\n}\n",
        code: "E0101",
        foreign: &["lambda"],
        good: "fn main() {\n    let f = |n: Int| n * 2\n}\n",
    },
    Case {
        name: "arrow_function",
        bad: "fn main() {\n    let f = (x) => x\n}\n",
        code: "E0101",
        foreign: &["=>"],
        good: "fn main() {\n    let f = |n: Int| n * 2\n}\n",
    },
    Case {
        name: "colon_block",
        bad: "fn main() {\n    if true:\n        main()\n}\n",
        code: "E0101",
        foreign: &[":"],
        good: "fn main() {\n    let x = 1\n    if x > 0 { }\n}\n",
    },
    Case {
        name: "const_in_an_impl",
        bad: "struct P { x: Int }\nimpl P {\n    const LIMIT: Int = 10\n}\n",
        code: "E0101",
        foreign: &["const", "impl", "trait"],
        good: "const LIMIT: Int = 10\n",
    },
    Case {
        name: "var_in_a_trait",
        bad: "trait Area {\n    var limit = 10\n}\n",
        code: "E0101",
        foreign: &["var", "impl", "trait"],
        good: "const LIMIT: Int = 10\n",
    },
];

fn check(dir: &Path, name: &str, source: &str) -> Output {
    std::fs::write(dir.join(name), source).expect("should write the source");
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", name])
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The `error[..]` line of the first diagnostic with `code`.
fn line_of<'a>(errors: &'a str, code: &str) -> &'a str {
    errors
        .lines()
        .find(|line| line.contains(&format!("error[{code}]: ")))
        .unwrap_or_else(|| panic!("no {code} in\n{errors}"))
}

/// What `message` quotes between backticks.
fn quoted(message: &str) -> Vec<&str> {
    message.split('`').skip(1).step_by(2).collect()
}

#[test]
fn each_construct_has_its_golden_file_and_keeps_its_code() {
    for case in CASES {
        let dir = Scratch::new("foreign-golden", case.name);
        let source = format!("{}.osk", case.name);
        std::fs::write(dir.path().join(&source), case.bad).expect("should write the source");
        let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/foreign_syntax")
            .join(format!("{}.txt", case.name));
        let output = assert_run_and_file(&golden, dir.path(), &["check", &source], &source);
        assert_eq!(output.status.code(), Some(1), "{}", case.name);
        line_of(&stderr(&output), case.code);
    }
}

#[test]
fn every_suggested_form_compiles() {
    for case in CASES {
        let dir = Scratch::new("foreign-forms", case.name);
        let good = check(dir.path(), "good.osk", case.good);
        assert!(good.status.success(), "{}: {}", case.name, stderr(&good));

        let errors = stderr(&check(dir.path(), "bad.osk", case.bad));
        let message = line_of(&errors, case.code);
        let message = message.split("]: ").nth(1).expect("a message");
        let message = message.rsplit_once(" (bytes").expect("a span").0;
        for form in quoted(message) {
            assert!(
                case.foreign.contains(&form) || case.good.contains(form),
                "{}: `{form}` is not in the program that checks",
                case.name
            );
        }
    }
}

/// The words of the other languages are ordinary identifiers in Oska.
#[test]
fn a_valid_program_using_the_same_words_is_accepted() {
    const VALID: &str = "\
struct Words {
    class: Int,
    interface: Int,
}

fn def(function: Int) -> Int {
    return function
}

fn func(fun: Int, import: Int, from: Int) -> Int {
    var mut = fun + import
    mut = mut + from
    return mut
}

fn main() {
    let and = true
    let or = false
    let not = and || or
    let elif = 1
    let switch = def(elif)
    let lambda = func(switch, 2, 3)
    let of = [lambda]
    for in_ in of { }
    if not {
    } else if and {
    }
    if and && !not {
    }
    let f = 1
    let s = \"f {f} 'quoted' `ticked` x += 1; i++\"
    let words = Words(class: f, interface: f)
}
";
    let dir = Scratch::new("foreign-valid", "valid-words");
    let output = check(dir.path(), "valid.osk", VALID);
    assert!(output.status.success(), "{}", stderr(&output));
}

/// A hint never guesses at a value or a type it cannot see.
#[test]
fn a_compound_assignment_hint_invents_nothing() {
    for (name, statement) in [
        ("expression", "s -= a * 2"),
        ("string", "s += \"b\""),
        ("leading_operator", "s -= a\n        * 2"),
        ("trailing_operator", "s -= a *\n        2"),
        ("value_below", "s -=\n        2"),
        ("call", "s += f()"),
        ("no_value", "s +="),
        ("call_target", "a().b++"),
    ] {
        let dir = Scratch::new("foreign-general", name);
        let source = format!("fn main() {{\n    {statement}\n}}\n");
        let errors = stderr(&check(dir.path(), "x.osk", &source));
        let line = errors
            .lines()
            .find(|line| line.contains("Oska has no `"))
            .unwrap_or_else(|| panic!("{name}: no hint in\n{errors}"));
        assert!(line.contains("repeating the target"), "{name}: {line}");
        assert!(
            !line.contains("x = x") && !line.contains("s = s"),
            "{name}: {line}"
        );
    }
}

/// A `;` in the body of an Oska `for` loop is not a C-style loop head.
#[test]
fn a_semicolon_in_a_for_body_is_not_a_c_style_loop() {
    let dir = Scratch::new("foreign-other", "for_body");
    let source = "fn main() {\n    var t = 0\n    for i in 0..3 { t += i; }\n}\n";
    let errors = stderr(&check(dir.path(), "x.osk", source));
    assert!(!errors.contains("C-style"), "{errors}");
    assert!(errors.contains("`t = t + i`"), "{errors}");
}

/// Errors that are not the habit keep their own message.
#[test]
fn an_unrelated_error_gets_no_hint() {
    for (name, source) in [
        ("two_names", "fn main() {\n    let a = 1\n    a def\n}\n"),
        ("minus_minus", "fn main() {\n    let a = 1 --\n    2 +\n}\n"),
        ("two_calls", "fn main() {\n    elif() main()\n}\n"),
        ("module_call", "def(1)\n"),
        (
            "match_arrow",
            "fn main() {\n    match 1 { x => x => 2 }\n}\n",
        ),
        ("fence", "```oska\nfn main() {\n}\n```\n"),
        ("plus_plus", "fn main() {\n    let a = 1 ++ 2\n}\n"),
        ("spaced", "fn main() {\n    var a = 1\n    a + = 2\n}\n"),
    ] {
        let dir = Scratch::new("foreign-other", name);
        let errors = stderr(&check(dir.path(), "x.osk", source));
        assert!(
            !errors.contains("Oska has no") && !errors.contains("Oska writes"),
            "{name}: {errors}"
        );
    }
}
