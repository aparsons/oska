// SPDX-License-Identifier: Apache-2.0
//! The contract task class (ADR 0045): `validate` holds a contract task's
//! wrong solution to a contract panic, and the baseline batch plans without
//! the live flag. Refresh the golden file with
//! `UPDATE_GOLDEN=1 cargo test -p oska-eval --test contracts`. No test
//! calls a model.

mod common;

use common::{assert_golden, harness, oskac};

fn validate(case: &str) -> common::Outcome {
    let oskac = oskac();
    let tasks = format!("tests/fixtures/validate/{case}");
    harness(&["validate", "--oskac", &oskac, &tasks])
}

/// A contract task's wrong solution must be stopped by a contract panic
/// (`P0007`): `caught` is, `plain` is stopped by an assertion only.
#[test]
fn a_contract_task_is_valid_only_when_a_contract_catches_its_wrong_solution() {
    let outcome = validate("contracts");
    assert_eq!(outcome.code, 1, "{}{}", outcome.stdout, outcome.stderr);
    assert_golden("validate_contracts.json", &outcome.stdout);
    assert!(outcome.stdout.contains("P0007: postcondition violated"));
    assert!(outcome
        .stdout
        .contains("no security test of the insecure solution stops with a contract panic"));
}

/// The contract baseline (`eval/batches/contracts-baseline.json`) plans
/// without the live flag: two contract tasks, five attempts each, in one
/// variant, within its budget. Nothing here calls a model.
#[test]
fn the_contract_baseline_plans_and_prints_its_cost() {
    let outcome = harness(&[
        "plan",
        "../../eval/tasks",
        "../../eval/batches/contracts-baseline.json",
    ]);
    assert_eq!(outcome.code, 0, "{}{}", outcome.stdout, outcome.stderr);
    let plan = &outcome.stdout;
    for expected in [
        "\"batch\": \"contracts-baseline\"",
        "\"runs\": 10,",
        "\"cost_usd\": 5.0000,",
        "\"within_budget\": true",
        "contracts-wrap-index",
        "contracts-average",
    ] {
        assert!(plan.contains(expected), "no {expected} in {plan}");
    }
}
