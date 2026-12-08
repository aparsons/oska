// SPDX-License-Identifier: Apache-2.0
//! A type a program declares wins over a prelude name of the same kind
//! (spec #1041, ticket #1058, ADR 0052), with the same output on the
//! interpreter and in native code (ADR 0014).

#![cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

mod common;
mod differential;

use differential::{assert_same, Case};

const USER_ENTRY_AND_MAP: &str = r#"use std.map

struct Entry {
    label: String,
    weight: Int,
}

struct Set {
    items: List<Int>,
}

impl Set {
    fn total(self) -> Int {
        self.items.fold(0, |a, b| a + b)
    }
}

fn main(io: Stdout) {
    let e = Entry(label: "own", weight: 7)
    let s = Set(items: [1, 2, 3])
    var m: map.Map<String, Int> = map.Map.new()
    m.put(e.label, e.weight)
    m.put("other", s.total())
    let total = s.total()
    let n = m.len()
    let _ = io.println("{e.label} {e.weight} {total} {n}")
}
"#;

const USER_MAP: &str = r#"struct Map {
    name: String,
}

fn main(io: Stdout) {
    let m = Map(name: "mine")
    let _ = io.println("{m.name}")
}
"#;

#[test]
fn a_user_entry_and_set_win_beside_the_prelude_map_on_both_backends() {
    let outcome = assert_same(&Case::file("shadow_entry_set", USER_ENTRY_AND_MAP));
    assert_eq!(outcome.exit_code, Some(0), "{outcome:#?}");
    assert_eq!(outcome.stdout, "own 7 6 2\n", "{outcome:#?}");
}

#[test]
fn a_user_map_wins_on_both_backends() {
    let outcome = assert_same(&Case::file("shadow_map", USER_MAP));
    assert_eq!(outcome.exit_code, Some(0), "{outcome:#?}");
    assert_eq!(outcome.stdout, "mine\n", "{outcome:#?}");
}
