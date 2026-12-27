// SPDX-License-Identifier: Apache-2.0
//! An unknown method or type with another language's name suggests the
//! Oska name (ticket #1456), and every entry of the table compiles.
//!
//! The golden files are `tests/golden/foreign_names/<name>.txt`. To
//! regenerate them after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test foreign_names` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

mod common;

use common::golden::assert_run_and_file;
use common::portable::Scratch;
use oska_check::foreign_names::{METHODS, TYPES};
use std::path::Path;
use std::process::Command;

/// What `oskac check` says about `source`: whether it passes, and its
/// errors.
fn check(dir: &Path, source: &str) -> (bool, String) {
    std::fs::write(dir.join("x.osk"), source).expect("should write the source");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "x.osk"])
        .current_dir(dir)
        .output()
        .expect("oskac should run");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The receiver type a method entry is tried on.
fn receiver_type(receiver: &str) -> &str {
    match receiver {
        "List" => "List<Int>",
        "Map" => "Map<String, Int>",
        "Set" => "Set<Int>",
        "Deque" => "Deque<Int>",
        "Option" => "Option<Int>",
        "Result" => "Result<Int, IoError>",
        other => other,
    }
}

/// Arguments that the method takes.
fn arguments(receiver: &str, method: &str) -> &'static str {
    match (receiver, method) {
        (_, "contains" | "starts_with" | "ends_with" | "find") if receiver == "String" => "\"a\"",
        ("String", "slice") => "0, 0",
        ("String", "replace") => "\"a\", \"b\"",
        ("List" | "Set", "contains") | ("List", "push") | ("Set", "add" | "remove") => "1",
        ("Deque", "push_back" | "push_front") => "1",
        ("List", "fold") => "0, |a: Int, b: Int| a + b",
        ("List", "any" | "all") => "|a: Int| a > 0",
        ("Map", "contains_key" | "remove") | ("Env", "get") => "\"a\"",
        ("Map", "put") => "\"a\", 1",
        ("Option" | "Result", "unwrap_or") => "0",
        ("Option", "and_then") => "|a: Int| Some(a)",
        ("Result", "and_then") => "|a: Int| Ok(a)",
        ("Result", "map_err") => "|e: IoError| 1",
        ("DirRead", _) | ("DirWrite", "create_dir" | "remove_file" | "remove_dir") => {
            "Path.new(\"a\")"
        }
        ("DirWrite", "write") => "Path.new(\"a\"), \"x\"",
        ("FileWrite", "write") | ("Stdout" | "Stderr", "println") | ("Connection", "send") => {
            "\"x\""
        }
        ("Float", "fmt") => "2",
        _ => "",
    }
}

fn program(receiver: &str, expression: &str) -> String {
    format!(
        "fn f(x: {}) {{\n    var v = x\n    let r = {expression}\n}}\n",
        receiver_type(receiver)
    )
}

#[test]
fn every_method_entry_is_suggested_and_compiles() {
    let dir = Scratch::new("foreign-names", "methods");
    let mut wrong = Vec::new();
    for entry in METHODS {
        let (receiver, method) = (entry.receiver, entry.method);
        let args = arguments(receiver, method);
        let good = program(receiver, &format!("v.{method}({args})"));
        let (passes, errors) = check(dir.path(), &good);
        if !passes {
            wrong.push(format!("{receiver}.{method} does not check:\n{errors}"));
        }
        for name in entry.foreign {
            let bad = program(receiver, &format!("v.{name}({args})"));
            let (passes, errors) = check(dir.path(), &bad);
            let asked = format!("has no method `{name}`; did you mean `{method}`?");
            if passes || !errors.contains(&asked) {
                wrong.push(format!("{receiver}.{name}: no `{method}` in\n{errors}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_field_in_another_languages_habit_is_the_method_call() {
    let dir = Scratch::new("foreign-names", "fields");
    for entry in METHODS.iter().filter(|e| e.method == "len") {
        for name in entry.foreign {
            let bad = program(entry.receiver, &format!("v.{name}"));
            let (_, errors) = check(dir.path(), &bad);
            let asked = format!("has no field `{name}`; did you mean `len()`?");
            assert!(
                errors.contains(&asked),
                "{}.{name}: {errors}",
                entry.receiver
            );
        }
        let good = program(entry.receiver, "v.len()");
        assert!(check(dir.path(), &good).0, "{}", entry.receiver);
    }
}

#[test]
fn every_type_entry_is_suggested_and_compiles() {
    let dir = Scratch::new("foreign-names", "types");
    for entry in TYPES {
        let args = ["", "<Int>", "<String, Int>"][entry.arity];
        let good = format!("fn f(x: Option<{}{args}>) {{ }}\n", entry.ty);
        let (passes, errors) = check(dir.path(), &good);
        assert!(passes, "{}: {errors}", entry.ty);
        for name in entry.foreign {
            let bad = format!("fn f(x: Option<{name}{args}>) {{ }}\n");
            let (passes, errors) = check(dir.path(), &bad);
            let asked = format!("unknown type `{name}`; did you mean `{}`?", entry.ty);
            assert!(!passes && errors.contains(&asked), "{name}: {errors}");
        }
    }
    let (passes, errors) = check(dir.path(), "fn f() -> () { }\n");
    assert!(passes, "{errors}");
}

#[test]
fn no_entry_takes_the_flag_off_a_value() {
    for entry in METHODS {
        assert!(!["assume_trusted", "expose"].contains(&entry.method));
    }
    // Nor does the closest spelling.
    let dir = Scratch::new("foreign-names", "flags");
    for source in [
        "fn f(x: Untrusted<String>) { let y = x.assume_truste() }\n",
        "fn f(x: Secret<String>) { let y = x.expos() }\n",
    ] {
        let (passes, errors) = check(dir.path(), source);
        assert!(!passes && !errors.contains("did you mean"), "{errors}");
    }
}

/// A name is suggested only where the receiver can call it.
#[test]
fn a_method_the_receiver_cannot_call_is_not_suggested() {
    let dir = Scratch::new("foreign-names", "unfit");
    for source in [
        "struct P { x: Int }\nfn f(v: List<P>, p: P) { let y = v.includes(p) }\n",
        "fn f(v: Secret<String>) { let y = v.length() }\n",
        "struct P { x: Int }\nfn f(v: P) { let y = v.length() }\n",
        "struct P { x: Int }\nfn f(v: P) { let y = v.length }\n",
        "fn f(v: Int) { let y = v.length() }\n",
    ] {
        let (passes, errors) = check(dir.path(), source);
        assert!(!passes && !errors.contains("did you mean `"), "{errors}");
    }
}

/// The table's names stay ordinary names: a program that declares them is
/// accepted as before.
#[test]
fn a_declared_name_is_never_replaced() {
    let dir = Scratch::new("foreign-names", "declared");
    let source = "struct Unit { length: Int }\n\
                  struct Vec { size: Int }\n\
                  impl Unit { fn append(self) -> Int { return self.length } }\n\
                  fn f(u: Unit, v: Vec) -> Int { return u.append() + u.length + v.size }\n";
    let (passes, errors) = check(dir.path(), source);
    assert!(passes, "{errors}");
}

#[test]
fn each_case_has_its_golden_file() {
    for (name, source, args) in [
        (
            "read_text",
            "fn f(dir: DirRead, p: Path) {\n    let s = dir.read_text(p)\n}\n",
            &["check"][..],
        ),
        (
            "length",
            "fn f(s: String) -> Int {\n    return s.length\n}\n",
            &["check"][..],
        ),
        (
            "append",
            "fn f(s: List<Int>) {\n    var v = s\n    v.append(1)\n}\n",
            &["check", "--json"][..],
        ),
        ("unit", "fn f() -> Unit {\n}\n", &["check"][..]),
    ] {
        let dir = Scratch::new("foreign-names-golden", name);
        let file = format!("{name}.osk");
        std::fs::write(dir.path().join(&file), source).expect("should write the source");
        let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/foreign_names")
            .join(format!("{name}.txt"));
        let mut args = args.to_vec();
        args.push(&file);
        let output = assert_run_and_file(&golden, dir.path(), &args, &file);
        if output.status.code() != Some(1) {
            panic!("{name} should be refused");
        }
    }
}

/// The fix writes a method call, which cannot be assigned to.
#[test]
fn an_assigned_field_is_not_replaced_by_a_call() {
    let dir = Scratch::new("foreign-names", "assigned");
    for source in [
        "fn f(s: String) { var v = s\n    v.length = 1\n}\n",
        "struct P { s: String }\nfn f(p: P) { var v = p\n    v.s.length = 1\n}\n",
    ] {
        let (passes, errors) = check(dir.path(), source);
        assert!(!passes && !errors.contains("did you mean `"), "{errors}");
    }
}

/// The fix renames only the method, so the arguments must already fit it.
#[test]
fn a_method_whose_arguments_do_not_fit_is_not_suggested() {
    let dir = Scratch::new("foreign-names", "arguments");
    let add = "fn add(a: Int, b: Int) -> Int { return a + b }\n";
    for body in [
        "fn f(v: List<Int>) { let y = v.reduce(|a: Int, b: Int| a + b) }\n",
        "fn f(v: List<Int>) { let y = v.reduce(|a: Int, b: Int| a + b, 0) }\n",
        "fn f(v: List<Int>) { let y = v.reduce(add, 0) }\n",
        "fn f(v: List<Int>) { let y = v.reduce(0, |a: Int| a) }\n",
        "fn f(v: String) { let y = v.substring(1) }\n",
        "fn f(v: Option<Int>) { let y = v.orElse(Some(1)) }\n",
        "fn f(v: Option<Int>) { let y = v.orElse(|| Some(1)) }\n",
        "fn f(v: String) { let y = v.length(1) }\n",
    ] {
        let (passes, errors) = check(dir.path(), &format!("{add}{body}"));
        assert!(!passes && errors.contains("has no method"), "{errors}");
        assert!(!errors.contains("did you mean `"), "{body}{errors}");
    }
    // A named function and literals of another width fit.
    for body in [
        "fn f(v: List<Int>) { let y = v.reduce(0, add) }\n",
        "fn f(v: List<U8>) { var w = v\n    w.append(1) }\n",
    ] {
        let (passes, errors) = check(dir.path(), &format!("{add}{body}"));
        assert!(!passes && errors.contains("did you mean `"), "{errors}");
    }
}

/// A type the program declares is not the one another language means.
#[test]
fn a_declared_type_is_not_suggested_for_a_foreign_name() {
    let dir = Scratch::new("foreign-names", "own-types");
    for source in [
        "struct Set { x: Int }\nfn f(v: HashSet<Int>) { }\n",
        "struct Map { x: Int }\nfn f(v: HashMap<String, Int>) { }\n",
        "trait Deque { }\nfn f(v: VecDeque<Int>) { }\n",
    ] {
        let (passes, errors) = check(dir.path(), source);
        assert!(!passes && !errors.contains("did you mean `"), "{errors}");
    }
    // Nor in a package, where the module's names are linked.
    let package = Scratch::new("foreign-names", "own-types-package");
    std::fs::create_dir(package.path().join("src")).expect("should make src");
    for (file, source) in [
        (
            "oska.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("src/main.osk", "use pkg.a\nfn main() { }\n"),
        (
            "src/a.osk",
            "struct Set { x: Int }\nfn f(v: HashSet<Int>) { }\n",
        ),
    ] {
        std::fs::write(package.path().join(file), source).expect("should write the package");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "."])
        .current_dir(package.path())
        .output()
        .expect("oskac should run");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("unknown type `HashSet`"), "{errors}");
    assert!(!errors.contains("did you mean `"), "{errors}");
}
