// SPDX-License-Identifier: Apache-2.0
//! The flow path follows statement order (#1449): a definition or a
//! mutation that cannot reach the use is no part of it.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::Scratch;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What `oskac check` says of `body`, a function of `a` and `b`, which has
/// one `E0300`: the message of each step of its flow path.
fn steps(body: &str) -> Vec<String> {
    static CASES: AtomicUsize = AtomicUsize::new(0);
    let case = CASES.fetch_add(1, Ordering::Relaxed).to_string();
    let scratch = Scratch::new("oskac-flow-order", &case);
    let source = format!(
        "fn run(command: String) -> Int {{\n    command.len()\n}}\n\
         fn f(a: Untrusted<String>, b: Untrusted<String>, c: Bool) -> Int {{\n{body}\n}}\n"
    );
    std::fs::write(scratch.path().join("case.osk"), source).expect("should write");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(["check", "case.osk"])
        .current_dir(scratch.path())
        .output()
        .expect("oskac should run");
    let report = String::from_utf8(output.stderr).expect("output should be UTF-8");
    assert_eq!(report.matches("error[").count(), 1, "{body}\n{report}");
    assert!(report.contains("error[E0300]"), "{body}\n{report}");
    report
        .lines()
        .filter_map(|line| line.strip_prefix("    flow: case.osk:"))
        .filter_map(|step| step.split_once(": "))
        .map(|(_, message)| message.to_string())
        .collect()
}

#[test]
fn a_later_definition_or_mutation_is_no_source() {
    for body in [
        "var xs: List<Untrusted<String>> = []\n let n = xs.len()\n \
         let r = run(xs.get(0).unwrap_or(\"x\"))\n xs.push(a)\n r + n",
        "var x = a\n x = \"\"\n run(x)",
        "var x = a\n x = Bytes.new().to_text().unwrap_or(\"\")\n run(x)",
        "var x = \"\"\n if c {\n x = a\n return 0\n }\n run(x)",
        "var xs = [\"x\"]\n for i in 0..2 {\n if c {\n xs.push(a)\n return i\n }\n }\n \
         run(xs.get(0).unwrap_or(\"y\"))",
    ] {
        assert_eq!(steps(body), Vec::<String>::new(), "{body}");
    }
}

#[test]
fn a_path_holds_only_what_reaches_the_use() {
    for body in [
        "var x = a\n let r = run(x)\n x = b\n r",
        "var x = a\n if c {\n x = \"\"\n }\n run(x)",
        "var x = \"\"\n x = a\n run(x)",
        "var x = \"\"\n var r = 0\n while c {\n r = run(x)\n x = a\n }\n r",
        "var x = \"\"\n while true {\n x = a\n break\n }\n run(x)",
        "var xs = [\"x\"]\n xs.push(a)\n let r = run(xs.get(0).unwrap_or(\"y\"))\n xs.push(b)\n r",
    ] {
        let path = steps(body);
        assert!(
            path.first()
                .is_some_and(|s| s == "untrusted from the parameter `a`"),
            "{body}\n{path:?}"
        );
    }
}

#[test]
fn a_reassignment_from_itself_keeps_its_step() {
    let path = steps("var x = a\n x = \"{x}!\"\n run(x)");
    assert_eq!(
        path,
        [
            "untrusted from the parameter `a`",
            "bound to `x`",
            "interpolated into a string",
            "assigned to `x`",
            "refused here",
        ]
    );
}
