// SPDX-License-Identifier: Apache-2.0
//! The authority report names the scopes of parallel tasks (ADR 0046,
//! #966): `scope_sched` for a `scope(sched)`, and `scope_in_order` for a
//! scope with no `Sched` that spawns a task that holds a capability.
//!
//! The expected output is in `tests/golden/parallel_audit/`. To regenerate
//! it after an intended change, run `UPDATE_GOLDEN=1 cargo test -p oskac
//! --test parallel_audit` and review the diff.

mod common;

use common::golden::assert_golden_file;
use common::run_limits::{oskac_in, program};
use std::path::Path;

const SRC: &str = "use std.sched.{Sched}\nfn ordered(io: Stdout) {\n    scope |s| {\n        let a = s.spawn(|| io.println(\"in order\"))\n        let _ = a.join()\n    }\n}\n\n\
fn parallel(io: Stdout, sched: Sched) {\n    scope(sched) |s| {\n        let a = s.spawn(|| io.println(\"parallel\"))\n        let _ = a.join()\n    }\n}\n\n\
fn pure() -> Int {\n    scope |s| {\n        s.spawn(|| 1 + 2).join()\n    }\n}\n\n\
fn main(io: Stdout) {\n    ordered(io)\n}\n";

fn report(name: &str, args: &[&str]) {
    let dir = program(&format!("parallel-audit-{name}"), SRC);
    let out = oskac_in(&dir, args);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/parallel_audit")
        .join(name);
    assert_golden_file(&golden, &text);
}

#[test]
fn the_human_report_names_the_scopes() {
    report("check.txt", &["check", "main.osk"]);
}

#[test]
fn the_json_report_names_the_scopes() {
    report("check.json", &["check", "main.osk", "--format=json"]);
}
