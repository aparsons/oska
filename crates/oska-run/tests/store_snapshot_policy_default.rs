// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot policy (#1087, spec #1045, ADR 0040): a commit
//! takes a snapshot by itself once N records or M bytes of log lines were
//! written since the last one, in the order of an explicit `snapshot()`
//! (`formal/tla/store-log.md`). The ordinary tests are programs that also run
//! natively on Linux and must print the same (`common/mod.rs`); the crash
//! tests run on the interpreter over `oska_run::CrashHost`, crash the
//! sequence at every boundary of an automatic snapshot, and open what is left.
//!
//! This file: the default policy, a snapshot at the thousandth record.

mod common;
#[path = "common/store_snapshot_policy.rs"]
mod policy_common;

use oska_run::run;
use policy_common::*;

#[test]
fn the_default_policy_takes_a_snapshot_at_a_thousand_records() {
    // 999 puts of 3 keys leave a log of 999 lines; the thousandth snapshots.
    let ops = "        for i in 0..999 {\n            let k = i % 3 + 1\n            let _ = st.put(\"k{k}\", Item(name: \"x\", qty: i))\n        }\n";
    let mut host = world();
    let out = run(
        &program(&writing(None, ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    assert!(host.file("data/snapshot").is_none());
    assert_eq!(log_lines(&host), 999);
    let more = "        let _ = st.put(\"k1\", Item(name: \"x\", qty: 0))\n";
    let out = run(
        &program(&writing(None, more)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(log_lines(&host), 1);
}
