// SPDX-License-Identifier: Apache-2.0
//! `--workers=<n>` (ADR 0046, #972): the most worker threads for tasks,
//! on `oskac run` and `oskac test`. A bad value, or the flag on any other
//! command, is a usage error (exit code 2). It never changes a result.

mod common;

use common::run_limits::{oskac_in, program};

const PAR: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    \
    let squares = [1, 2, 3, 4, 5].par_map(|n| n * n)\n    \
    let total = squares.fold(0, |a, b| a + b)\n    \
    io.println(\"{total}\")\n}\n";

#[test]
fn any_worker_count_gives_the_same_result() {
    let dir = program("workers-same", PAR);
    for flags in [
        &["run", "main.osk", "--workers=1"][..],
        &["run", "main.osk", "--workers=3"][..],
        &["run", "main.osk", "--interpret", "--workers=8"][..],
    ] {
        let out = oskac_in(&dir, flags);
        assert_eq!(out.status.code(), Some(0), "{flags:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "55\n", "{flags:?}");
    }
}

#[test]
fn a_bad_count_or_the_flag_on_another_command_is_a_usage_error() {
    let dir = program("workers-usage", PAR);
    for flags in [
        &["run", "main.osk", "--workers=0"][..],
        &["run", "main.osk", "--workers=-2"][..],
        &["run", "main.osk", "--workers=many"][..],
        &["run", "main.osk", "--workers=2", "--workers=3"][..],
        &["check", "main.osk", "--workers=2"][..],
    ] {
        let out = oskac_in(&dir, flags);
        assert_eq!(out.status.code(), Some(2), "{flags:?}");
    }
}
