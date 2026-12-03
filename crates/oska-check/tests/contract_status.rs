// SPDX-License-Identifier: Apache-2.0
//! The contract status report (ADR 0045): each `requires` and `ensures`
//! clause is listed with its function, kind, position and status, and
//! `contract_counts` counts them by status. Only `runtime-checked` is
//! produced; the schema also holds `proved` and `counterexample`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{check, check_modules, compact, path_of};
use oska_check::contracts::{ContractKind, ContractStatus};

const SHAPE: &str = "trait Shape {
    fn area(self) -> Int
        requires self.sides() > 0
        ensures |r| r >= 0
    fn sides(self) -> Int
}

struct Square { side: Int }

impl Shape for Square {
    fn area(self) -> Int { self.side * self.side }
    fn sides(self) -> Int { 4 }
}

fn clamp(n: Int, top: Int) -> Int
    requires top >= 0
    ensures |r| r <= top
{
    if n > top { top } else { n }
}
";

/// `(function, kind, status, clause text)` for each contract.
fn listed(src: &str) -> Vec<(String, &'static str, &'static str, String)> {
    check(src)
        .contracts
        .iter()
        .map(|c| {
            (
                c.function.clone(),
                c.kind.as_str(),
                c.status.as_str(),
                src[c.span.start..c.span.end].to_string(),
            )
        })
        .collect()
}

#[test]
fn every_clause_of_a_function_and_a_trait_method_is_runtime_checked() {
    let got = listed(SHAPE);
    let rc = "runtime-checked";
    assert_eq!(
        got,
        vec![
            (
                "Shape.area".into(),
                "requires",
                rc,
                "requires self.sides() > 0".into()
            ),
            (
                "Shape.area".into(),
                "ensures",
                rc,
                "ensures |r| r >= 0".into()
            ),
            ("clamp".into(), "requires", rc, "requires top >= 0".into()),
            ("clamp".into(), "ensures", rc, "ensures |r| r <= top".into()),
        ]
    );
}

#[test]
fn a_trait_contract_is_reported_once_not_once_per_impl() {
    let src = format!(
        "{SHAPE}struct Tri {{ side: Int }}\nimpl Shape for Tri {{\n    fn area(self) -> Int {{ self.side }}\n    fn sides(self) -> Int {{ 3 }}\n}}\n"
    );
    let areas = listed(&src).iter().filter(|c| c.0 == "Shape.area").count();
    assert_eq!(areas, 2, "one requires and one ensures, whatever the impls");
}

#[test]
fn a_package_with_no_contracts_has_an_empty_list_and_zero_counts() {
    let json = compact(&check("fn main() {}\n").to_json());
    assert!(json.contains("\"contracts\":[]"), "{json}");
    assert!(
        json.contains(
            "\"contract_counts\":{\"runtime-checked\":0,\"proved\":0,\"counterexample\":0}"
        ),
        "{json}"
    );
}

#[test]
fn the_counts_sum_the_contracts_by_status() {
    let json = compact(&check(SHAPE).to_json());
    assert!(
        json.contains(
            "\"contract_counts\":{\"runtime-checked\":4,\"proved\":0,\"counterexample\":0}"
        ),
        "{json}"
    );
}

#[test]
fn the_contracts_come_after_attenuations_so_old_readers_ignore_them() {
    let json = check(SHAPE).to_json();
    let at = json.find("\"attenuations\"").expect("attenuations key");
    let ct = json.find("\"contracts\"").expect("contracts key");
    assert!(at < ct);
}

#[test]
fn a_package_names_the_file_of_each_contract() {
    let report = check_modules(&[(
        "main",
        "fn pos(n: Int) -> Int\n    requires n > 0\n{ n }\nfn main() { let _ = pos(1) }\n",
    )]);
    assert_eq!(report.contracts.len(), 1);
    assert_eq!(
        path_of(report.contracts[0].location.as_ref()),
        "src/main.osk"
    );
}

#[test]
fn the_three_statuses_exist_and_any_other_text_is_rejected() {
    let names: Vec<&str> = ContractStatus::ALL.iter().map(|s| s.as_str()).collect();
    assert_eq!(names, ["runtime-checked", "proved", "counterexample"]);
    for status in ContractStatus::ALL {
        assert_eq!(ContractStatus::parse(status.as_str()), Some(status));
    }
    for other in ["", "Proved", "runtime_checked", "unknown", "checked"] {
        assert_eq!(ContractStatus::parse(other), None, "{other:?}");
    }
    assert_eq!(ContractKind::Requires.as_str(), "requires");
}
