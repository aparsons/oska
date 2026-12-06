// SPDX-License-Identifier: Apache-2.0
//! The worker pool shuts down when a run ends (#1199): a run that spawns
//! pure tasks and finishes joins its workers, however the end of the run
//! falls between a worker's last check and its wait. A lost wake-up there
//! would hang the run for ever, so the loop runs under its own timeout.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{run, FakeHost};
use std::sync::mpsc;
use std::time::Duration;

const SRC: &str = "fn work(n: Int) -> Int {
    n * n
}

fn main(io: Stdout) -> Result<(), IoError> {
    let total = scope |s| {
        let a = s.spawn(|| work(2))
        let b = s.spawn(|| work(3))
        a.join() + b.join()
    }
    io.println(\"{total}\")
}
";

/// How many runs: each ends with workers that may be on their way back to
/// wait for a task.
const RUNS: usize = 3000;

#[test]
fn a_run_that_ends_always_joins_its_workers() {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let args = vec!["/main.osk".to_string()];
        for _ in 0..RUNS {
            let mut host = FakeHost::new();
            let outcome = run(SRC, &mut host, &args);
            assert_eq!(outcome.stdout, "13\n", "{outcome:#?}");
        }
        let _ = done.send(());
    });
    finished
        .recv_timeout(Duration::from_secs(120))
        .expect("a run did not end: a worker missed the end of the run");
}
