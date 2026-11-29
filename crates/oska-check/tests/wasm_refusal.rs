// SPDX-License-Identifier: Apache-2.0
//! The refused set of `--target wasm32` (ADR 0047, ticket #981): one table,
//! `oska_check::wasm_refusal::REFUSED`, that the docs page and the checker
//! share, and the reachability rule of the refusal.

mod common;

use std::path::Path;

use common::check;
use oska_check::wasm_refusal::{refusals, REFUSED};

fn program(src: &str) -> oska_check::program::Program {
    let report = check(src);
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    report.program.expect("a checked program")
}

/// The docs page's table rows, as (capability, reason, fix).
fn documented() -> Vec<(String, String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guide/cli-reference.md");
    let page = std::fs::read_to_string(&path).expect("the CLI reference");
    let section = page
        .split("### The `wasm32` refused set")
        .nth(1)
        .expect("the refused set section")
        .split("\n## ")
        .next()
        .expect("a section");
    section
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line
                .strip_prefix("| `")?
                .strip_suffix(" |")?
                .split(" | ")
                .collect();
            let [cap, reason, fix] = cells.as_slice() else {
                return None;
            };
            Some((
                cap.strip_suffix('`')?.to_string(),
                reason.to_string(),
                fix.to_string(),
            ))
        })
        .collect()
}

#[test]
fn the_docs_page_prints_the_checkers_table_and_cannot_drift() {
    let table: Vec<(String, String, String)> = REFUSED
        .iter()
        .map(|r| (r.capability.into(), r.reason.into(), r.fix.into()))
        .collect();
    assert_eq!(documented(), table);
}

#[test]
fn the_table_is_the_set_of_adr_0047() {
    let names: Vec<&str> = REFUSED.iter().map(|r| r.capability).collect();
    assert_eq!(
        names,
        [
            "HostConnect",
            "NetConnect",
            "Net",
            "NetListen",
            "LoopbackListen",
            "Spawn",
            "Sched"
        ]
    );
    for r in REFUSED {
        assert!(!r.reason.contains('|') && !r.fix.contains('|'));
    }
}

#[test]
fn a_call_main_reaches_is_refused_and_names_the_capability_function_and_fix() {
    let p = program(
        "fn dial(host: HostConnect) {\n    let _ = host.connect()\n}\n\nfn main(net: Net) {\n    dial(net.restrict_to(\"example.com\", 80))\n}\n",
    );
    let found = refusals(&p);
    let text: Vec<&str> = found.iter().map(|d| d.message.as_str()).collect();
    assert!(found.iter().all(|d| d.code == "E0437"), "{text:?}");
    assert!(
        text.iter()
            .any(|m| m.contains("`Net`") && m.contains("`main`")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|m| m.contains("`HostConnect`") && m.contains("`dial`") && m.contains("Fix:")),
        "{text:?}"
    );
}

#[test]
fn code_that_main_never_calls_is_not_refused() {
    let p = program(
        "use std.http\n\nfn unused(host: HostConnect) {\n    let _ = host.connect()\n}\n\nfn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hi\")\n}\n",
    );
    assert!(refusals(&p).is_empty());
}
