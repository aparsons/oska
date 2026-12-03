// SPDX-License-Identifier: Apache-2.0
//! `t.sched`, the seeded scheduler of a test (ADR 0046, #969): the seed
//! chooses the order of the tasks of a `scope(t.sched)`, the same seed
//! gives the same order, and the report names the seed of a test that used
//! it.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{FakeHost, TestOptions, TestReport, TestStatus, DEFAULT_SEED};

/// A test that spawns four tasks that each print a digit, in a scope that
/// holds `t.sched`, then fails with the order they printed in.
const SCHED_TEST: &str = "test \"order\" {
    scope(t.sched) |s| {
        let a = s.spawn(|| t.stdout.println(\"1\"))
        let b = s.spawn(|| t.stdout.println(\"2\"))
        let c = s.spawn(|| t.stdout.println(\"3\"))
        let d = s.spawn(|| t.stdout.println(\"4\"))
        let _ = a.join()
        let _ = b.join()
        let _ = c.join()
        let _ = d.join()
    }
    t.assert_eq(t.printed(), [\"-\"])
}
";

fn run(src: &str, seed: Option<u64>) -> TestReport {
    // The native backend does not run a `Sched` scope yet, so this does not
    // go through the differential suite.
    let report = oska_run::test(
        src,
        &mut FakeHost::new(),
        TestOptions {
            seed,
            ..TestOptions::default()
        },
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report
}

/// The order the tasks ran in, from the failure message.
fn order(report: &TestReport) -> String {
    let failure = report.tests[0].failure.as_ref().expect("the test fails");
    failure.message.clone()
}

#[test]
fn the_same_seed_gives_the_same_order() {
    for seed in [0, 1, 7, 12345] {
        let first = run(SCHED_TEST, Some(seed));
        let second = run(SCHED_TEST, Some(seed));
        assert_eq!(order(&first), order(&second), "seed {seed}");
    }
}

#[test]
fn different_seeds_give_different_orders() {
    let orders: std::collections::BTreeSet<String> = (0..40)
        .map(|seed| order(&run(SCHED_TEST, Some(seed))))
        .collect();
    assert!(orders.len() > 1, "{orders:?}");
}

#[test]
fn a_scope_without_a_sched_keeps_spawn_order() {
    let src = SCHED_TEST.replace("scope(t.sched)", "scope");
    for seed in 0..10 {
        let report = run(&src, Some(seed));
        assert!(
            order(&report).contains("1\", \"2\", \"3\", \"4"),
            "{}",
            order(&report)
        );
        assert_eq!(
            report.tests[0].seed, None,
            "a test that never used `t.sched`"
        );
    }
}

#[test]
fn the_report_names_the_seed_of_a_test_that_used_the_scheduler() {
    let report = run(SCHED_TEST, Some(42));
    assert_eq!(report.tests[0].status, TestStatus::Failed);
    assert_eq!(report.tests[0].seed, Some(42));
    assert!(
        report.to_json().contains("\"seed\":42"),
        "{}",
        report.to_json()
    );
    assert!(report.to_human("f.osk").contains("--seed 42"));
}

#[test]
fn without_a_seed_the_default_seed_is_used() {
    let report = run(SCHED_TEST, None);
    assert_eq!(report.tests[0].seed, Some(DEFAULT_SEED));
    assert_eq!(order(&report), order(&run(SCHED_TEST, Some(DEFAULT_SEED))));
}

#[test]
fn a_test_that_never_uses_the_scheduler_has_no_seed_in_its_report() {
    let report = run("test \"plain\" {\n    t.assert(true)\n}\n", Some(5));
    assert_eq!(report.tests[0].seed, None);
    assert!(!report.to_json().contains("seed"));
}
