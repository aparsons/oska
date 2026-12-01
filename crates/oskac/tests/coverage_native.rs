// SPDX-License-Identifier: Apache-2.0
//! `oskac test --coverage` on the native backend (spec #780, ticket #785,
//! x86_64 Linux; #786, aarch64 Linux; #788, Windows): the report ends with
//! the summary the interpreter gives for the same tests, a panic keeps the counts, and the build cache
//! never gives a build without the flag for one with it.
//!
//! The hit counts themselves are compared by the unit tests of
//! `native_test.rs`, where the two backends' `Hits` are in hand; here the
//! report is what the user sees.

#![cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64")
))]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::portable::{literal_path, output_of, Scratch};

type Outcome = Result<(), String>;

const FILE: &str = "crates/oskac/tests/fixtures/coverage.osk";
const COUNTS: &str = "crates/oskac/tests/fixtures/coverage_counts.osk";
const PACKAGE: &str = "crates/oskac/tests/fixtures/packages/multi";

fn repo_root() -> PathBuf {
    literal_path(Path::new(env!("CARGO_MANIFEST_DIR")), &["..", ".."])
}

/// `oskac <args>` from the repository root, with its build cache in `cache`
/// when given, and no cache otherwise.
fn oskac(args: &[&str], cache: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command.args(args).current_dir(repo_root());
    match cache {
        Some(dir) => command.env("OSKA_CACHE_DIR", dir),
        None => command.arg("--no-cache"),
    };
    command
        .env_remove("OSKA_CACHE")
        .env_remove("OSKA_CACHE_LIMIT");
    output_of(&mut command)
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The coverage summary a report ends with, from `coverage:` on.
fn summary(output: &Output) -> Result<String, String> {
    let text = stdout_of(output);
    let (_, rest) = text
        .split_once("\ncoverage:\n")
        .ok_or_else(|| format!("no coverage summary in {text:?}"))?;
    Ok(rest.to_string())
}

/// The summary of `oskac test <target> --coverage` under `extra`.
fn covered(target: &str, extra: &[&str]) -> Result<(Option<i32>, String), String> {
    let mut args = vec!["test", target, "--coverage"];
    args.extend_from_slice(extra);
    let output = oskac(&args, None);
    Ok((output.status.code(), summary(&output)?))
}

#[test]
fn the_native_summary_is_the_interpreters() -> Outcome {
    for target in [FILE, COUNTS, PACKAGE] {
        let native = covered(target, &[])?;
        let interpreted = covered(target, &["--interpret"])?;
        assert_eq!(native, interpreted, "{target}");
    }
    Ok(())
}

/// The `"coverage"` object of the JSON report of `oskac test <target>
/// --coverage --format=json`, which holds each line's hit count.
fn json_coverage(target: &str, extra: &[&str]) -> Result<String, String> {
    let mut args = vec!["test", target, "--coverage", "--format=json"];
    args.extend_from_slice(extra);
    let text = stdout_of(&oskac(&args, None));
    let (_, coverage) = text
        .split_once("\"coverage\":")
        .ok_or_else(|| format!("no coverage in {text:?}"))?;
    Ok(coverage.trim_end().to_string())
}

#[test]
fn the_native_hit_counts_are_the_interpreters() -> Outcome {
    for target in [FILE, COUNTS, PACKAGE] {
        let native = json_coverage(target, &[])?;
        assert!(native.contains("\"hits\":"), "{target}: {native}");
        assert_eq!(native, json_coverage(target, &["--interpret"])?, "{target}");
    }
    let counts = json_coverage(COUNTS, &[])?;
    assert!(
        counts.contains("{\"line\":27,\"hits\":2}"),
        "a closure that runs twice counts twice: {counts}"
    );
    Ok(())
}

#[test]
fn the_native_summary_is_the_golden_file() -> Outcome {
    let golden = repo_root().join("crates/oskac/tests/golden/coverage/file.txt");
    let text = std::fs::read_to_string(&golden).map_err(|e| format!("{golden:?}: {e}"))?;
    let (_, expected) = text
        .split_once("\ncoverage:\n")
        .ok_or("the golden file has a summary")?;
    let expected = expected
        .strip_suffix("--- stderr\n")
        .ok_or("the golden file ends with its stderr")?;
    let (code, native) = covered(FILE, &[])?;
    assert_eq!(code, Some(1));
    assert_eq!(native, expected);
    Ok(())
}

#[test]
fn a_panic_keeps_the_counts_of_the_lines_it_ran() -> Outcome {
    let (code, native) = covered(COUNTS, &[])?;
    assert_eq!(code, Some(1), "the panicking test fails the run");
    assert!(
        native.contains("fails (crates/oskac/tests/fixtures/coverage_counts.osk): 2/3 lines run"),
        "{native}"
    );
    assert!(native.contains("never ran: 40"), "{native}");
    Ok(())
}

#[test]
fn the_report_without_the_summary_is_the_plain_native_report() -> Outcome {
    let plain = stdout_of(&oskac(&["test", COUNTS], None));
    let counted = stdout_of(&oskac(&["test", COUNTS, "--coverage"], None));
    let (head, _) = counted
        .split_once("\ncoverage:\n")
        .ok_or("a summary ends the report")?;
    let mask = common::golden::mask_durations;
    assert_eq!(mask(head), mask(&plain));
    Ok(())
}

/// The `hits` and `misses` of the cache in `cache`.
fn counted(cache: &Path) -> Result<(u64, u64), String> {
    let output = oskac(&["cache", "info"], Some(cache));
    let text = stdout_of(&output);
    let field = |name: &str| -> Result<u64, String> {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|n| n.trim().parse().ok())
            .ok_or_else(|| format!("no {name} in {text:?}"))
    };
    Ok((field("hits:")?, field("misses:")?))
}

/// Whether `oskac <args>` was served from the cache: a hit and no miss.
fn served_from_cache(cache: &Path, args: &[&str]) -> Result<bool, String> {
    let (hits, misses) = counted(cache)?;
    oskac(args, Some(cache));
    let (hits_after, misses_after) = counted(cache)?;
    Ok(hits_after > hits && misses_after == misses)
}

#[test]
fn a_build_with_the_flag_never_reuses_a_build_without_it() -> Outcome {
    let scratch = Scratch::new("coverage_native", "cache");
    let cache = scratch.path();
    let plain = ["test", COUNTS];
    let with = ["test", COUNTS, "--coverage"];
    assert!(!served_from_cache(cache, &plain)?, "the first build misses");
    assert!(served_from_cache(cache, &plain)?, "a plain rerun hits");
    assert!(
        !served_from_cache(cache, &with)?,
        "the flag misses, though the plain build is cached"
    );
    assert!(served_from_cache(cache, &with)?, "a covered rerun hits");
    assert!(
        served_from_cache(cache, &plain)?,
        "the covered build did not replace the plain one"
    );
    // The cached covered build still counts.
    let again = oskac(&with, Some(cache));
    assert_eq!(summary(&again)?, covered(COUNTS, &["--interpret"])?.1);
    Ok(())
}

#[test]
fn a_program_without_the_flag_has_no_counters() -> Outcome {
    let output = oskac(&["test", COUNTS], None);
    let text = stdout_of(&output);
    assert!(!text.contains("coverage:"), "{text}");
    assert!(!text.contains(oska_native::COVERAGE_MARK), "{text}");
    Ok(())
}

#[test]
fn a_program_with_no_coverable_unit_still_hands_over_and_passes() -> Outcome {
    let scratch = Scratch::new("coverage_native", "zero");
    let file = scratch.path().join("zero.osk");
    std::fs::write(&file, "test \"empty\" {\n    t.assert(true)\n}\n")
        .map_err(|e| e.to_string())?;
    let path = file.to_string_lossy().into_owned();
    let output = oskac(&["test", &path, "--coverage"], None);
    assert_eq!(output.status.code(), Some(0), "{}", stdout_of(&output));
    assert_eq!(summary(&output)?, "  total: 0/0 lines run\n");
    Ok(())
}

#[test]
fn a_test_that_prints_and_snapshots_still_hands_over_its_counts() -> Outcome {
    let scratch = Scratch::new("coverage_native", "prints");
    let file = scratch.path().join("prints.osk");
    let source = "fn shout() -> String {\n    let word = \"hello\"\n    word\n}\n\n\
                  #[integration]\ntest \"prints\" {\n    let _ = t.stdout.println(shout())\n    \
                  t.assert_snapshot(shout())\n}\n";
    std::fs::write(&file, source).map_err(|e| e.to_string())?;
    let path = file.to_string_lossy().into_owned();
    let written = oskac(&["test", &path, "--integration", "--update"], None);
    assert_eq!(written.status.code(), Some(0), "{}", stdout_of(&written));
    let plain = oskac(&["test", &path, "--integration"], None);
    let counted = oskac(&["test", &path, "--integration", "--coverage"], None);
    assert_eq!(plain.status.code(), Some(0), "{}", stdout_of(&plain));
    assert_eq!(counted.status.code(), Some(0), "{}", stdout_of(&counted));
    let text = stdout_of(&counted);
    let (head, _) = text
        .split_once("\ncoverage:\n")
        .ok_or("a summary ends the report")?;
    let mask = common::golden::mask_durations;
    assert_eq!(
        mask(head),
        mask(&stdout_of(&plain)),
        "the output is unchanged"
    );
    assert!(
        summary(&counted)?.contains("shout") && summary(&counted)?.contains("2/2 lines run"),
        "{text}"
    );
    Ok(())
}

#[test]
fn the_native_lcov_tracefile_is_the_interpreters() -> Outcome {
    let scratch = Scratch::new("coverage_native", "lcov");
    let mut written = Vec::new();
    for (name, extra) in [("native", None), ("interpreted", Some("--interpret"))] {
        let path = scratch.path().join(format!("{name}.info"));
        let flag = format!("--coverage-lcov={}", path.to_string_lossy());
        let mut args = vec!["test", COUNTS, &flag];
        args.extend(extra);
        let output = oskac(&args, None);
        assert_eq!(output.status.code(), Some(1), "{}", stdout_of(&output));
        written.push(std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?);
    }
    assert!(
        written[0].contains("DA:27,2"),
        "hit counts are in it: {}",
        written[0]
    );
    assert_eq!(written[0], written[1]);
    Ok(())
}
