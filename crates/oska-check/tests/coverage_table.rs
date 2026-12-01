// SPDX-License-Identifier: Apache-2.0
//! The checker builds the table of coverable lines (ADR 0030, #781): for
//! each function of the checked program, its file and the lines that can
//! run. A function no test calls is in it, and the lines of `std` are
//! marked, so a report can leave them out.

use oska_check::{
    check_package, CheckOptions, CoverableFunction, CoverageTable, Locator, ModuleSource, Package,
};

type Outcome = Result<(), String>;

fn table_of(package: &Package) -> Result<CoverageTable, String> {
    let report = check_package(package, CheckOptions::default());
    let program = report
        .program
        .ok_or_else(|| format!("should check: {:#?}", report.diagnostics))?;
    Locator::new(package)
        .coverage_table(&program)
        .ok_or_else(|| "the package has modules, so it has a table".to_string())
}

fn single(src: &str) -> Result<CoverageTable, String> {
    table_of(&Package::single_file("prog.osk", src))
}

fn find<'t>(table: &'t CoverageTable, name: &str) -> Result<&'t CoverableFunction, String> {
    table
        .functions
        .iter()
        .find(|f| f.name == name)
        .ok_or_else(|| format!("{name} is not in the table"))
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
fn lists_every_function_including_one_no_test_calls() -> Outcome {
    let table = single(PROGRAM)?;
    for expected in ["covered", "never_called", "main"] {
        find(&table, expected)?;
    }
    let never = find(&table, "never_called")?;
    assert_eq!(never.file, "prog.osk");
    assert_eq!(never.lines, vec![11, 12, 13]);
    assert!(!never.std);
    Ok(())
}

#[test]
fn a_function_lists_the_lines_of_its_statements_and_branches() -> Outcome {
    let table = single(PROGRAM)?;
    // `let`, the `if`, and the value of each branch.
    assert_eq!(find(&table, "covered")?.lines, vec![2, 3, 4, 6]);
    assert_eq!(find(&table, "main")?.lines, vec![17]);
    Ok(())
}

#[test]
fn a_match_arm_and_a_closure_count_for_their_function() -> Outcome {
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
    )?;
    // The `match`, the expression arm, the `let` holding the closure, the
    // closure's body on that line, and the block's value.
    assert_eq!(find(&table, "pick")?.lines, vec![2, 3, 5, 6]);
    Ok(())
}

#[test]
fn loops_and_their_jumps_have_lines() -> Outcome {
    let table = single(
        "\
fn run() {
    var i = 0
    while i < 10 {
        i = i + 1
        if i == 2 {
            continue
        }
        if i == 5 {
            break
        }
    }
    for k in 0..3 {
        let _ = k
    }
}
fn main() {
    run()
}
",
    )?;
    assert_eq!(
        find(&table, "run")?.lines,
        vec![2, 3, 4, 5, 6, 8, 9, 12, 13]
    );
    Ok(())
}

#[test]
fn an_empty_function_is_listed_with_no_lines() -> Outcome {
    let table = single("fn nothing() {\n}\nfn main() {\n    nothing()\n}\n")?;
    let nothing = find(&table, "nothing")?;
    assert_eq!(nothing.file, "prog.osk");
    assert!(nothing.lines.is_empty());
    Ok(())
}

#[test]
fn lines_of_a_module_name_its_own_file() -> Outcome {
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
    let table = table_of(&package)?;
    let spare = table
        .functions
        .iter()
        .find(|f| f.name.ends_with("spare"))
        .ok_or("spare is not in the table")?;
    assert_eq!(spare.file, "src/util.osk");
    assert_eq!(spare.lines, vec![8]);
    let main = find(&table, "main")?;
    assert_eq!(main.file, "src/main.osk");
    assert_eq!(main.lines, vec![3]);
    Ok(())
}

#[test]
fn lines_of_std_are_marked() -> Outcome {
    let table = single("use std.json\nfn main() {\n    let _ = json.parse(\"1\")\n}\n")?;
    assert!(!find(&table, "main")?.std);
    let std: Vec<_> = table.functions.iter().filter(|f| f.std).collect();
    assert!(!std.is_empty(), "std.json's functions are in the table");
    assert!(std.iter().all(|f| f.file.starts_with("std/")));
    assert!(
        std.iter().any(|f| !f.lines.is_empty()),
        "std functions have lines, so a report has something to leave out"
    );
    assert!(table
        .functions
        .iter()
        .filter(|f| !f.std)
        .all(|f| f.file == "prog.osk"));
    Ok(())
}

#[test]
fn the_table_is_a_function_of_the_program_alone() -> Outcome {
    // Both backends read the one table: building it twice, from the same
    // checked program, gives the same table.
    assert_eq!(single(PROGRAM)?, single(PROGRAM)?);
    Ok(())
}

#[test]
fn a_package_with_no_modules_has_no_table() {
    let package = Package::default();
    let table = Locator::new(&package).coverage_table(&oska_check::program::Program::default());
    assert_eq!(table, None);
}

/// The lines of function `name` with how often each ran, given `hits` at
/// the offsets of the text `src` names by what starts there.
fn hits_of(
    src: &str,
    name: &str,
    ran: &[(&str, u64)],
) -> Result<std::collections::BTreeMap<usize, u64>, String> {
    let package = Package::single_file("prog.osk", src);
    let report = check_package(&package, CheckOptions::default());
    let program = report
        .program
        .ok_or_else(|| format!("should check: {:#?}", report.diagnostics))?;
    let mut hits = std::collections::BTreeMap::new();
    for (text, count) in ran {
        let at = src
            .find(text)
            .ok_or_else(|| format!("{text} is not in the source"))?;
        hits.insert(at, *count);
    }
    let found = Locator::new(&package)
        .line_hits(&program, &hits)
        .ok_or("the package has modules")?;
    found
        .into_iter()
        .find(|f| f.name == name)
        .map(|f| f.lines)
        .ok_or_else(|| format!("{name} is not in the hits"))
}

#[test]
fn a_line_with_two_units_ran_as_often_as_the_unit_that_ran_most() -> Result<(), String> {
    // `1` and `2` are block values on line 2; `if` is the function's own
    // value, on the same line.
    let src = "fn pick(b: Bool) -> Int {\n    if b { 1 } else { 2 }\n}\n";
    let lines = hits_of(src, "pick", &[("1 }", 3), ("2 }", 5)])?;
    assert_eq!(lines.get(&2), Some(&5));
    Ok(())
}

#[test]
fn a_line_whose_units_never_ran_is_there_with_zero() -> Result<(), String> {
    let lines = hits_of(PROGRAM, "never_called", &[])?;
    assert_eq!(lines.values().copied().collect::<Vec<_>>(), [0, 0, 0]);
    assert_eq!(lines.keys().copied().collect::<Vec<_>>(), [11, 12, 13]);
    Ok(())
}
