// SPDX-License-Identifier: Apache-2.0
//! A type, enum or trait that a program declares wins over a prelude
//! name (spec #1041, ADR 0052): `Map`, `Entry`, `Set`, `Deque`,
//! `SortedMap` and `SortedSet` are prelude names, and a program that
//! declares one uses its own. `E0202` stays for two declarations in one
//! program. The prelude's own type stays reachable by its module path, and
//! a comment that says `Map` does not bring the map module into a program.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_errors, assert_modules_errors, assert_modules_ok, assert_ok, check};

#[test]
fn a_user_struct_named_like_a_prelude_type_wins() {
    for name in ["Map", "Entry", "Set", "Deque", "SortedMap", "SortedSet"] {
        assert_ok(&format!(
            "struct {name} {{ n: Int }}\n\nfn main() {{\n    let v = {name}(n: 1)\n    let k: Int = v.n\n}}\n"
        ));
    }
}

#[test]
fn a_user_enum_and_trait_named_like_a_prelude_type_win() {
    assert_ok("enum Entry {\n    A,\n    B,\n}\n\nfn main() {\n    let e = Entry.A\n}\n");
    assert_ok(
        "trait Set {\n    fn size(self) -> Int\n}\n\nstruct Bag { n: Int }\n\n\
         impl Set for Bag {\n    fn size(self) -> Int {\n        self.n\n    }\n}\n\n\
         fn main() {\n    let b = Bag(n: 1)\n    let s = b.size()\n}\n",
    );
}

#[test]
fn the_user_type_wins_over_the_prelude_type_at_a_call() {
    // `Entry(key:, value:)` is the prelude's constructor; with a user
    // `Entry { n }` it is a call of the user's struct, which is refused.
    let report = check(
        "struct Entry { n: Int }\n\nfn main() {\n    let e = Entry(key: \"a\", value: 1)\n}\n",
    );
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(
        codes,
        ["E0224", "E0225", "E0220"],
        "{:#?}",
        report.diagnostics
    );
}

#[test]
fn a_user_map_does_not_hide_the_other_prelude_types() {
    assert_ok(
        "struct Map { n: Int }\n\nfn main() {\n    let m = Map(n: 1)\n    var s: Set<Int> = Set.new()\n    \
         s.add(m.n)\n    let e = Entry(key: \"b\", value: 2)\n}\n",
    );
}

#[test]
fn two_declarations_in_one_program_are_still_e0202() {
    assert_errors(
        "struct Entry { n: Int }\n\nstruct Entry { m: Int }\n\nfn main() {}\n",
        &[("E0202", "Entry")],
    );
    assert_errors(
        "struct Map { n: Int }\n\nenum Map {\n    A,\n}\n\nfn main() {}\n",
        &[("E0202", "Map")],
    );
}

#[test]
fn a_package_module_may_declare_a_prelude_name_but_not_twice() {
    assert_modules_ok(&[
        ("main", "fn main() {}\n"),
        ("util", "pub enum Map {\n    A,\n}\n"),
    ]);
    assert_modules_errors(
        &[
            ("main", "fn main() {}\n"),
            (
                "util",
                "pub enum Set {\n    A,\n}\n\npub struct Set { n: Int }\n",
            ),
        ],
        &[("src/util.osk", "E0202", "Set")],
    );
}

#[test]
fn another_module_still_sees_the_prelude_type() {
    assert_modules_ok(&[
        (
            "main",
            "use pkg.util\n\nfn main() {\n    let n = count(Map.new())\n    let m = util.Kind.A\n}\n\n\
             fn count(m: Map<Int, Int>) -> Int {\n    m.len()\n}\n",
        ),
        ("util", "pub enum Kind {\n    A,\n}\n"),
    ]);
    assert_modules_ok(&[
        (
            "main",
            "use pkg.util\n\nfn main() {\n    let n = count(Map.new())\n}\n\n\
             fn count(m: Map<Int, Int>) -> Int {\n    m.len()\n}\n",
        ),
        ("util", "pub enum Map {\n    A,\n}\n"),
    ]);
}

#[test]
fn a_selected_import_of_a_prelude_name_the_program_declares_is_still_refused() {
    assert_errors(
        "use std.map.{Map}\n\nstruct Map { n: Int }\n\nfn main() {}\n",
        &[("E0208", "Map")],
    );
}

#[test]
fn use_std_map_still_works_beside_a_user_entry() {
    assert_ok(
        "use std.map\n\nstruct Entry { n: Int }\n\nfn main() {\n    var m: Map<String, Int> = Map.new()\n    \
         m.put(\"a\", 1)\n    let e = Entry(n: 2)\n}\n",
    );
}

#[test]
fn a_comment_that_says_map_does_not_join_the_map_module() {
    let with_comment = "// A Map of Entry values would do here.\nfn main() {\n    let n = 1\n}\n";
    let without = "fn main() {\n    let n = 1\n}\n";
    assert_ok(with_comment);
    // The same program with and without the comment has the same
    // functions: the 431 lines of `std.map` are not joined.
    assert_eq!(size(with_comment), size(without));
}

#[test]
fn a_user_map_does_not_join_the_map_module() {
    let own = "struct Map { n: Int }\n\nfn main() {\n    let m = Map(n: 1)\n}\n";
    let bare = "struct Cell { n: Int }\n\nfn main() {\n    let m = Cell(n: 1)\n}\n";
    assert_eq!(size(own), size(bare));
}

#[test]
fn a_program_that_writes_map_joins_the_map_module() {
    let uses = "fn main() {\n    let m: Map<Int, Int> = Map.new()\n}\n";
    let bare = "fn main() {\n    let m = 1\n}\n";
    assert!(size(uses) > size(bare));
}

/// How many functions the checked program has: the module's own and every
/// `std` module that was joined.
fn size(src: &str) -> usize {
    let report = check(src);
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    report.program.expect("a program").functions.len()
}
