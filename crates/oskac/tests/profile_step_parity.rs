// SPDX-License-Identifier: Apache-2.0
//! The profiler's step counts agree with ADR 0021 (spec #986, ticket
//! #993), on every platform CI runs.
//!
//! `oskac profile --main` counts the steps of each step fixture
//! (`tests/fixtures/run_limits/steps/`) on the interpreter. Each fixture
//! says on its second line how many steps it takes, and
//! `run_limits_steps.rs` and `run_limits_steps_native.rs` prove that the
//! interpreter and the native backend both stop at exactly that step. So
//! a profile whose total is that number counts as the native backend does:
//! the check native profiling will need, in total. A deliberate counting
//! difference in the profiler makes a fixture here fail.
//!
//! Per function the native backend counts nothing yet, so a per-function
//! comparison waits for native profiling itself, a follow-up. A difference
//! found is a bug against ADR 0021: report the failing fixture.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use common::run_limits::{step_fixtures, steps_written_in};
use common::Json;

/// The sum of the exclusive steps of every function in the profile that
/// is the last line of `stdout`.
fn profiled_steps(stdout: &str) -> u64 {
    let report = Json::parse(stdout.lines().last().expect("a profile"));
    let Some(Json::Arr(functions)) = report.get("functions") else {
        panic!("a profile has functions: {stdout}");
    };
    functions
        .iter()
        .map(|f| match f.get("steps") {
            Some(Json::Num(n)) => *n,
            other => panic!("steps are a number, not {other:?}"),
        })
        .sum()
}

#[test]
fn the_profile_of_each_step_fixture_counts_the_steps_it_says() {
    for (name, src) in step_fixtures() {
        let dir = Scratch::new("profile-parity", &name);
        std::fs::write(dir.join("main.osk"), &src).expect("the fixture");
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["profile", "--main", "--format=json", "main.osk"])
            .current_dir(&*dir)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("oskac should run");
        let stdout = String::from_utf8(output.stdout).expect("UTF-8");
        assert_eq!(output.status.code(), Some(0), "{name}: {stdout}");
        assert_eq!(
            profiled_steps(&stdout),
            steps_written_in(&name, &src),
            "{name}: the profile counts other steps than ADR 0021 says (a bug against it): {stdout}"
        );
    }
}
