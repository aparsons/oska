// SPDX-License-Identifier: Apache-2.0
//! The refused set of `--target wasm32` (ADR 0047, ticket #981): one table,
//! `oska_check::wasm_refusal::REFUSED`, that the docs page and the checker
//! share, and the reachability rule of the refusal.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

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

/// The refusal messages of `src`, which must check.
fn messages(src: &str) -> Vec<String> {
    refusals(&program(src))
        .into_iter()
        .map(|d| d.message)
        .collect()
}

/// Whether a refusal names `capability` and `function` and `what`.
fn names(messages: &[String], capability: &str, function: &str, what: &str) -> bool {
    messages.iter().any(|m| {
        m.contains(&format!("capability `{capability}`"))
            && m.contains(&format!("`{function}`"))
            && m.contains(what)
    })
}

#[test]
fn a_trait_call_reaches_the_implementation_that_needs_a_capability() {
    let found = messages(
        "cap struct Dialer { held: HostConnect }\n\
         trait Run {\n    fn run(self) -> Int\n}\n\
         impl Run for Dialer {\n    fn run(self) -> Int {\n        let _ = self.held.connect()\n        1\n    }\n}\n\
         fn go<T: Run>(x: T) -> Int {\n    x.run()\n}\n\
         fn main(net: Net) {\n    let _ = go(Dialer(held: net.restrict_to(\"example.com\", 80)))\n}\n",
    );
    assert!(
        names(
            &found,
            "HostConnect",
            "<Dialer as Run>.run",
            "`HostConnect.connect`"
        ),
        "{found:?}"
    );
}

#[test]
fn a_closure_body_counts_where_the_closure_is_written() {
    let found = messages(
        "fn main(net: Net) {\n    let held = net.restrict_to(\"example.com\", 80)\n    let f = || {\n        let _ = held.connect()\n        1\n    }\n    let _ = f()\n}\n",
    );
    assert!(
        names(&found, "HostConnect", "main", "`HostConnect.connect`"),
        "{found:?}"
    );
}

#[test]
fn a_capability_in_a_struct_field_is_held_by_a_parameter_of_that_struct() {
    let found = messages(
        "cap struct Dialer { held: HostConnect }\n\
         fn dial(d: Dialer) -> Int {\n    1\n}\n\
         fn main(net: Net) {\n    let _ = dial(Dialer(held: net.restrict_to(\"example.com\", 80)))\n}\n",
    );
    assert!(
        names(&found, "HostConnect", "dial", "its parameter `d`"),
        "{found:?}"
    );
}

#[test]
fn a_capability_in_a_function_field_is_held_by_a_parameter_of_that_struct() {
    let found = messages(
        "use std.proc.{Spawn}\n\n\
         struct Hook { f: fn(Spawn) -> Int }\n\
         fn take(_: Spawn) -> Int {\n    1\n}\n\
         fn use_hook(k: Hook) -> Int {\n    2\n}\n\
         fn main(io: Stdout) {\n    let _ = use_hook(Hook(f: take))\n}\n",
    );
    assert!(
        names(&found, "Spawn", "use_hook", "its parameter `k`"),
        "{found:?}"
    );
}

/// A callee the program does not hold, or a type it does not declare, is
/// a refusal, not something the walk steps over.
#[test]
fn a_callee_or_a_type_the_program_lacks_is_refused() {
    let mut p = program(
        "fn helper() -> Int {\n    1\n}\n\nfn main(io: Stdout) {\n    let _ = helper()\n}\n",
    );
    assert!(refusals(&p).is_empty());
    let helper = p.functions.remove("helper").expect("helper");
    let found = refusals(&p);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].message.contains("the function `helper`"),
        "{found:?}"
    );
    assert_eq!(found[0].code, "E0437");

    p.functions.insert("helper".to_string(), helper);
    let mut q = program(
        "struct Box { n: Int }\n\nfn take(b: Box) -> Int {\n    1\n}\n\nfn main(io: Stdout) {\n    let _ = take(Box(n: 1))\n}\n",
    );
    assert!(refusals(&q).is_empty());
    q.types.remove("Box");
    let found = refusals(&q);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.contains("the type `Box`"), "{found:?}");
}
