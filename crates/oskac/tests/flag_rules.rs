// SPDX-License-Identifier: Apache-2.0
//! Command flag rules (#1476): a flag a command does not use is refused,
//! and the CLI reference's flag table says what the code's rules say.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

#[path = "../src/flag_rules.rs"]
#[expect(dead_code, reason = "the test reads only the names and who takes them")]
mod flag_rules;

use common::portable::Scratch;
use flag_rules::{used_by, Flag};
use std::path::Path;
use std::process::{Command, Output};

/// Not in the form `oskac fmt` writes.
const UNFORMATTED: &str = "fn main(){}\n";

fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

#[test]
fn fmt_refuses_dry_run_and_leaves_the_file_alone() {
    let dir = Scratch::new("oska-flag-rules", "fmt-dry-run");
    let file = dir.join("main.osk");
    std::fs::write(&file, UNFORMATTED).expect("should write the program");

    let out = oskac(&dir, &["fmt", "main.osk", "--dry-run"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "error: `oskac fmt` does not take --dry-run, which is taken by `oskac fix`\n"
    );

    let out = oskac(&dir, &["fmt", "main.osk", "--dry-run", "--format=json"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "{\"ok\":false,\"error\":\"usage\",\"message\":\"`oskac fmt` does not take --dry-run, \
         which is taken by `oskac fix`\"}\n"
    );

    let after = std::fs::read_to_string(&file).expect("should read the program");
    assert_eq!(after, UNFORMATTED);
}

#[test]
fn the_cli_reference_flag_table_matches_the_rules() {
    let reference = include_str!("../../../docs/guide/cli-reference.md");
    // A row is `| `--flag...` | used by | effect |`; a row may name one flag
    // with several values.
    let rows: Vec<(&str, &str)> = reference
        .lines()
        .filter_map(|line| line.strip_prefix("| `--"))
        .filter_map(|row| {
            let mut cells = row.split(" | ");
            let flag = cells.next()?.split(['`', '=']).next()?;
            Some((flag, cells.next()?))
        })
        .collect();
    assert!(rows.len() > 40, "the flag table: {} rows", rows.len());
    for (name, documented) in &rows {
        // `--format=json`'s row is the one row written with its value.
        let flag = Flag::ALL
            .iter()
            .copied()
            .find(|flag| flag.name().split('=').next() == Some(&format!("--{name}")))
            .expect("every row of the table is a flag of the rules");
        assert_eq!(
            *documented,
            used_by(flag),
            "the \"Used by\" cell of --{name}"
        );
    }
    // `-o` is not a `--` flag, so the table has no row for it.
    for flag in Flag::ALL.iter().filter(|flag| **flag != Flag::Output) {
        let name = flag.name().split('=').next().expect("a name");
        assert!(
            rows.iter().any(|(row, _)| format!("--{row}") == name),
            "the flag table has no row for {name}"
        );
    }
}
