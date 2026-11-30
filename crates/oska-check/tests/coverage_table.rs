// SPDX-License-Identifier: Apache-2.0
//! The checker builds the table of coverable lines (ADR 0030, #781): for
//! each function of the checked program, its file and the lines that can
//! run. A function no test calls is in it, and the lines of `std` are
//! marked, so a report can leave them out.

use oska_check::{check_package, CheckOptions, CoverageTable, Locator, ModuleSource, Package};

fn table_of(package: &Package) -> CoverageTable {
    let report = check_package(package, CheckOptions::default());
    let program = report
        .program
        .unwrap_or_else(|| panic!("should check: {:#?}", report.diagnostics));
    Locator::new(package).coverage_table(&program)
}

fn single(src: &str) -> CoverageTable {
    table_of(&Package::single_file("prog.osk", src))
}

const PROGRAM: &str = "\
fn covered(n: Int) -> Int {
    let doubled = n * 2
    if doubled > 10 {
        doubled
    } else {
        0
    }
}

fn never_called() -> Int {
    let a = 1
    let b = 2
    a + b
}

fn main() {
    let x = covered(3)
}

test \"calls covered\" {
    t.assert_eq(covered(1), 0)
}
";

#[test]
fn lists_every_function_including_one_no_test_calls() {
    let table = single(PROGRAM);
    let names: Vec<&str> = table.functions.iter().map(|f| f.name.as_str()).collect();
    for expected in ["covered", "never_called", "main"] {
        assert!(
            names.contains(&expected),
            "{expected} missing from {names:?}"
        );
    }
    let never = table.function("never_called").expect("in the table");
    assert_eq!(never.file, "prog.osk");
    assert_eq!(never.lines, vec![11, 12, 13]);
    assert!(!never.std);
}

#[test]
fn a_function_lists_the_lines_of_its_statements_and_branches() {
    let table = single(PROGRAM);
    // `let`, the `if`, and the value of each branch.
    assert_eq!(
        table.function("covered").expect("in the table").lines,
        vec![2, 3, 4, 6]
    );
    assert_eq!(
        table.function("main").expect("in the table").lines,
        vec![17]
    );
}

#[test]
fn a_match_arm_and_a_closure_count_for_their_function() {
    let table = single(
        "\
fn pick(n: Int) -> Int {
    match n {
        0 => 10
        _ => {
            let f = |x: Int| x + 1
            f(n)
        }
    }
}
fn main() {
    let _ = pick(1)
}
",
    );
    let lines = &table.function("pick").expect("in the table").lines;
    for line in [2, 3, 5, 6] {
        assert!(lines.contains(&line), "line {line} missing from {lines:?}");
    }
}

#[test]
fn lines_of_a_module_name_its_own_file() {
    let package = Package {
        manifest: None,
        modules: vec![
            ModuleSource {
                module: "main".to_string(),
                path: "src/main.osk".to_string(),
                source: "use pkg.util\nfn main() {\n    let _ = util.twice(2)\n}\n".to_string(),
            },
            ModuleSource::in_package(
                "util",
                "\n\npub fn twice(n: Int) -> Int {\n    n * 2\n}\n\npub fn spare() -> Int {\n    7\n}\n",
            ),
        ],
        ..Package::default()
    };
    let table = table_of(&package);
    let spare = table
        .functions
        .iter()
        .find(|f| f.name.ends_with("spare"))
        .expect("spare is in the table");
    assert_eq!(spare.file, "src/util.osk");
    assert_eq!(spare.lines, vec![8]);
    let main = table.function("main").expect("in the table");
    assert_eq!(main.file, "src/main.osk");
    assert_eq!(main.lines, vec![3]);
}

#[test]
fn lines_of_std_are_marked() {
    let table = single("use std.json\nfn main() {\n    let _ = json.parse(\"1\")\n}\n");
    let own = table.function("main").expect("in the table");
    assert!(!own.std);
    let std: Vec<_> = table.functions.iter().filter(|f| f.std).collect();
    assert!(!std.is_empty(), "std.json's functions are in the table");
    assert!(std.iter().all(|f| f.file.starts_with("std/")));
    assert!(table
        .functions
        .iter()
        .filter(|f| !f.std)
        .all(|f| f.file == "prog.osk"));
}

#[test]
fn the_table_is_a_function_of_the_program_alone() {
    // Both backends read the one table: building it twice, from the same
    // checked program, gives the same table.
    assert_eq!(single(PROGRAM), single(PROGRAM));
}
