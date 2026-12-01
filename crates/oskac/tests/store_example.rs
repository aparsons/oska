// SPDX-License-Identifier: Apache-2.0
//! The `std.store` example `examples/store_inventory.osk` (#854): it runs
//! under `oskac run` and as a native executable with the same stdout and
//! the same files on disk (`differential::assert_same`), and it runs twice
//! so that the second run shows what the first one wrote. The two runs'
//! output is the golden file `tests/golden/store_inventory.txt`, which the
//! guide page `docs/guide/store.md` and the example page
//! `docs/guide/examples/store_inventory.md` also show.
//!
//! To regenerate the golden file after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test store_example` and review the
//! diff.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
mod differential;

use common::portable::Scratch;
use differential::{assert_same, Case};
use std::path::{Path, PathBuf};
use std::process::Command;

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/store_inventory.osk")
}

fn run(dir: &Path, interpret: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.arg("run");
    if interpret {
        command.arg("--interpret");
    }
    let output = command
        .arg(example())
        .current_dir(dir)
        .output()
        .expect("oskac should run");
    assert!(
        output.status.success(),
        "oskac run failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 output")
}

fn two_runs(interpret: bool, name: &str) -> String {
    let scratch = Scratch::new("oska-store-example", name);
    let first = run(&scratch, interpret);
    let second = run(&scratch, interpret);
    let log = std::fs::read_to_string(scratch.join("inventory/log")).expect("the log");
    assert_eq!(
        log.lines().count(),
        1,
        "a snapshot leaves the last record: {log}"
    );
    assert!(scratch.join("inventory/snapshot").is_file(), "the snapshot");
    format!("first run\n{first}second run\n{second}")
}

#[test]
fn the_example_prints_the_same_on_both_backends_and_across_runs() {
    let native = two_runs(false, "native");
    let interpreted = two_runs(true, "interpreted");
    assert_eq!(native, interpreted, "the backends print the same");
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_inventory.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &native).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        native == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{native}",
        golden.display()
    );
}

#[test]
fn the_example_leaves_the_same_files_natively_and_on_the_interpreter() {
    let src = std::fs::read_to_string(example()).expect("the example");
    let case = Case::file_at("store-inventory-example", "store_inventory.osk", &src);
    let outcome = assert_same(&case);
    assert_eq!(outcome.exit_code, Some(0), "{outcome:?}");
    for name in [
        "inventory/log",
        "inventory/snapshot",
        "inventory/.oska-lock",
    ] {
        assert!(
            outcome.tree.contains_key(name),
            "{name} in {:?}",
            outcome.tree
        );
    }
    assert!(
        outcome.stdout.contains("opened from: snapshot"),
        "{}",
        outcome.stdout
    );
}

#[test]
fn the_example_page_shows_the_output_of_both_runs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join("docs/guide/examples/store_inventory.md"))
        .expect("the example page");
    let golden =
        std::fs::read_to_string(root.join("crates/oskac/tests/golden/store_inventory.txt"))
            .expect("the golden file");
    let (first, second) = golden
        .strip_prefix("first run\n")
        .and_then(|rest| rest.split_once("second run\n"))
        .expect("two runs in the golden file");
    for run in [first, second] {
        assert!(
            page.contains(&format!("```text\n{run}```")),
            "the page should show:\n{run}"
        );
    }
}
