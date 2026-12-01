// SPDX-License-Identifier: Apache-2.0
//! `oskac profile`'s allocation counters (spec #986, ticket #989): the
//! values a frame makes, by kind, and their size by the profile's formula
//! (`oska_run::profile::size_of`: 16 bytes a value, one more for each byte
//! of a text or `Bytes`, 16 more for each item, field or capture). A test
//! fails if the formula or the counting changes.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::profile::{profile_tests, AllocKind, ProfileReport};
use oska_run::{Limits, TestOptions};

fn profile(src: &str) -> ProfileReport {
    let checked = oska_check::check_module(src);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let program = checked.program.expect("the program checks");
    profile_tests(&program, TestOptions::default(), Limits::NONE)
}

/// What `frame` made of `kind`: values, bytes, values released.
fn made(report: &ProfileReport, frame: &str, kind: AllocKind) -> (u64, u64, u64) {
    report
        .functions
        .iter()
        .find(|f| f.name == frame)
        .and_then(|f| f.allocs.get(&kind))
        .map_or((0, 0, 0), |c| (c.count, c.bytes, c.released))
}

#[test]
fn the_formula_is_a_header_plus_the_contents() {
    use oska_run::profile::{size_of, HEADER, ITEM};
    assert_eq!((HEADER, ITEM), (16, 16));
    assert_eq!(size_of(AllocKind::Text, 5), 21);
    assert_eq!(size_of(AllocKind::Bytes, 0), 16);
    assert_eq!(size_of(AllocKind::List, 3), 64);
    assert_eq!(size_of(AllocKind::Struct, 2), 48);
    assert_eq!(size_of(AllocKind::Enum, 1), 32);
    assert_eq!(size_of(AllocKind::Closure, 0), 16);
}

#[test]
fn a_list_of_three_is_one_list_of_64_bytes() {
    let report = profile(
        "fn three() -> List<Int> { [1, 2, 3] }\n\ntest \"list\" {\n    t.assert_eq(three().len(), 3)\n}\n",
    );
    assert_eq!(made(&report, "three", AllocKind::List), (1, 64, 1));
}

#[test]
fn a_struct_counts_its_fields() {
    let report = profile(
        "struct Point { x: Int, y: Int }\n\nfn origin() -> Point { Point(x: 0, y: 0) }\n\ntest \"struct\" {\n    t.assert_eq(origin().x, 0)\n}\n",
    );
    assert_eq!(made(&report, "origin", AllocKind::Struct), (1, 48, 1));
}

#[test]
fn a_text_counts_its_bytes() {
    let report = profile(
        "fn word() -> String { \"hello\" }\n\ntest \"text\" {\n    t.assert_eq(word(), \"hello\")\n}\n",
    );
    assert_eq!(made(&report, "word", AllocKind::Text), (1, 21, 1));
}

#[test]
fn a_closure_counts_its_captures() {
    let report = profile(
        "fn adder(n: Int) -> fn(Int) -> Int { |x| x + n }\n\ntest \"closure\" {\n    let f = adder(2)\n    t.assert_eq(f(1), 3)\n}\n",
    );
    assert_eq!(made(&report, "adder", AllocKind::Closure), (1, 32, 1));
}

#[test]
fn a_value_the_test_keeps_to_the_end_is_not_released_and_one_let_go_of_is() {
    let report = profile(
        "fn make() -> List<Int> { [1] }\n\ntest \"churn\" {\n    var i = 0\n    while i < 3 {\n        let l = make()\n        i = i + 1\n    }\n    t.assert_eq(i, 3)\n}\n",
    );
    // Three lists of one item (32 bytes each), all let go of by the end.
    assert_eq!(made(&report, "make", AllocKind::List), (3, 96, 3));
}

#[test]
fn growing_a_list_in_place_adds_room_but_no_value() {
    let report = profile(
        "fn grow() -> List<Int> {\n    var l: List<Int> = []\n    l.push(1)\n    l.push(2)\n    l\n}\n\ntest \"grow\" {\n    t.assert_eq(grow().len(), 2)\n}\n",
    );
    let (count, bytes, _) = made(&report, "grow", AllocKind::List);
    assert_eq!(count, 1, "the empty list is the one value");
    assert_eq!(bytes, 16 + 2 * 16, "its header and the room of two pushes");
}

#[test]
fn the_same_program_gives_the_same_counts_twice() {
    let src = "fn make() -> List<String> { [\"a\", \"bc\"] }\n\ntest \"t\" {\n    t.assert_eq(make().len(), 2)\n}\n";
    assert_eq!(profile(src), profile(src));
}
