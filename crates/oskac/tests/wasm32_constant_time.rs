// SPDX-License-Identifier: Apache-2.0
//! The constant-time rule of `oskac build --target wasm32` (ADR 0047,
//! ticket #983): a program whose `main` can reach an operation on a secret
//! integer is refused with `E0438`, unless `--allow-variable-time` says
//! that the guarantee is not promised; with it the build writes the same
//! module and prints one note per function on standard error.
//!
//! The cases compare the exit code, stdout, stderr and the files the
//! build left with `tests/golden/wasm32_constant_time/<case>.txt`;
//! regenerate them after an intended change with
//! `UPDATE_GOLDEN=1 cargo test -p oskac --test wasm32_constant_time` and
//! review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Output};

use common::golden::assert_golden_file;
use common::portable::Scratch;

/// `mix` computes on a secret; `unused` does too but `main` never calls it.
const MIXES: &str = "fn mix(key: Secret<U32>, word: U32) -> Secret<U32> {\n    key ^ word\n}\n\n\
fn unused(key: Secret<U32>) -> Secret<U32> {\n    key ^ 1\n}\n\n\
fn main(io: Stdout) -> Result<(), IoError> {\n    let key: Secret<U32> = Secret.new(305419896)\n    let shown = mix(key, 7).expose().to_int()\n    io.println(\"{shown}\")\n}\n";

/// Only `unused` computes on a secret, and `main` never reaches it.
const UNREACHED: &str = "fn unused(key: Secret<U32>) -> Secret<U32> {\n    key ^ 1\n}\n\n\
fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n";

/// A read out of a `Secret<Bytes>` is a secret integer, through `std.rt`.
const READS_BYTES: &str = "fn first(key: Secret<Bytes>) -> Secret<U8> {\n    key.at(0)\n}\n\n\
fn main(io: Stdout) -> Result<(), IoError> {\n    let raw = Bytes.zeroed(4)\n    let key = Secret.new(raw)\n    let b = first(key).expose().to_int()\n    io.println(\"{b}\")\n}\n";

/// A secret operation behind two calls and a closure, and a second function.
const DEEP: &str = "fn inner(key: Secret<U32>) -> Secret<U32> {\n    key ^ 3\n}\n\n\
fn outer(key: Secret<U32>) -> Secret<U32> {\n    inner(key)\n}\n\n\
fn other(key: Secret<U64>) -> Secret<U64> {\n    key ^ 9\n}\n\n\
fn main(io: Stdout) -> Result<(), IoError> {\n    let key: Secret<U32> = Secret.new(1)\n    let wide: Secret<U64> = Secret.new(2)\n    let a = outer(key).expose().to_int()\n    let b = other(wide).expose().to_int()\n    io.println(\"{a} {b}\")\n}\n";

/// A secret operation behind a function value and a closure.
const THROUGH_VALUES: &str = "fn mix(key: Secret<U32>) -> Secret<U32> {\n    key ^ 5\n}\n\n\
fn apply(f: fn(Secret<U32>) -> Secret<U32>, key: Secret<U32>) -> Secret<U32> {\n    f(key)\n}\n\n\
fn main(io: Stdout) -> Result<(), IoError> {\n    let key: Secret<U32> = Secret.new(1)\n    let a = apply(mix, key).expose().to_int()\n    let add = |k: Secret<U32>| k ^ 7\n    let b = add(key).expose().to_int()\n    io.println(\"{a} {b}\")\n}\n";

/// A closure that is the only secret operation.
const CLOSURE_ONLY: &str = "fn main(io: Stdout) -> Result<(), IoError> {\n    let key: Secret<U32> = Secret.new(1)\n    let add = |k: Secret<U32>| k ^ 7\n    let b = add(key).expose().to_int()\n    io.println(\"{b}\")\n}\n";

/// A constant-time comparison of `std.rt`, reached through a call.
const COMPARES: &str = "fn same(a: Secret<Bytes>, b: Secret<Bytes>) -> Bool {\n    a.constant_time_eq_secret(b)\n}\n\n\
fn main(io: Stdout) -> Result<(), IoError> {\n    let a = Secret.new(Bytes.zeroed(4))\n    let b = Secret.new(Bytes.zeroed(4))\n    if same(a, b) {\n        io.println(\"same\")\n    } else {\n        io.println(\"differ\")\n    }\n}\n";

/// A refused capability and a secret operation together.
const BOTH: &str = "use std.proc.{Spawn}\n\nfn mix(key: Secret<U32>) -> Secret<U32> {\n    key ^ 5\n}\n\n\
fn main(spawn: Spawn, io: Stdout) -> Result<(), IoError> {\n    let key: Secret<U32> = Secret.new(1)\n    let shown = mix(key).expose().to_int()\n    io.println(\"{shown}\")\n}\n";

fn workspace(case: &str, source: &str) -> Scratch {
    let dir = Scratch::new("wasm32-constant-time", case);
    std::fs::write(dir.join("app.osk"), source).expect("should write the file");
    dir
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("oskac should run")
}

fn written(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .expect("should list the directory")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// Run `oskac args` on `source` in a fresh directory and compare with the
/// golden file `case`. The directory, for a closer look.
fn assert_golden(case: &str, source: &str, args: &[&str]) -> Scratch {
    let dir = workspace(case, source);
    let before = written(&dir);
    let output = oskac(&dir, args);
    let after = written(&dir);
    let actual = format!(
        "$ oskac {}\nexit: {}\n--- stdout\n{}--- stderr\n{}--- written\n{}",
        args.join(" "),
        output
            .status
            .code()
            .map_or("signal".to_string(), |c| c.to_string()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        after
            .difference(&before)
            .map(|w| format!("{w}\n"))
            .collect::<String>(),
    );
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/wasm32_constant_time")
        .join(format!("{case}.txt"));
    assert_golden_file(&golden, &actual);
    dir
}

const BUILD: [&str; 4] = ["build", "app.osk", "--target", "wasm32"];

fn with_flag(extra: &[&'static str]) -> Vec<&'static str> {
    let mut args = BUILD.to_vec();
    args.push("--allow-variable-time");
    args.extend_from_slice(extra);
    args
}

/// The attack: a secret operation must not build for the target silently.
#[test]
fn a_secret_operation_that_main_reaches_is_refused_and_writes_no_module() {
    let dir = assert_golden("refused", MIXES, &BUILD);
    assert!(!dir.join("app.wasm").exists());
    let out = oskac(&dir, &BUILD);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("E0438"));
}

#[test]
fn the_refusal_names_each_function_that_computes_on_a_secret() {
    assert_golden("refused_deep", DEEP, &BUILD);
}

#[test]
fn a_secret_read_out_of_secret_bytes_is_refused() {
    assert_golden("refused_bytes", READS_BYTES, &BUILD);
}

#[test]
fn the_refusal_has_a_json_form() {
    let mut args = BUILD.to_vec();
    args.push("--format=json");
    assert_golden("refused_json", MIXES, &args);
}

#[test]
fn the_flag_builds_the_program_and_notes_each_function() {
    let dir = assert_golden("allowed", MIXES, &with_flag(&[]));
    let bytes = std::fs::read(dir.join("app.wasm")).expect("a module");
    assert_eq!(&bytes[..4], b"\0asm");
    // The module is the same on every build: the flag only lifts the refusal.
    let again = workspace("allowed_again", MIXES);
    let out = oskac(&again, &with_flag(&[]));
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        std::fs::read(again.join("app.wasm")).expect("a module"),
        bytes
    );
}

#[test]
fn the_flag_prints_one_note_per_function_even_with_json() {
    assert_golden("allowed_deep", DEEP, &with_flag(&[]));
    assert_golden("allowed_json", MIXES, &with_flag(&["--format=json"]));
}

/// Only functions that `main` reaches count, and a program with no secret
/// operation builds without the flag and with no note.
#[test]
fn a_secret_function_that_main_never_reaches_does_not_count() {
    let dir = assert_golden("unreached", UNREACHED, &BUILD);
    assert!(dir.join("app.wasm").exists());
    assert_golden("unreached_flag", UNREACHED, &with_flag(&[]));
}

/// The flag lifts the constant-time refusal and nothing else.
#[test]
fn the_flag_does_not_lift_a_refused_capability() {
    let dir = assert_golden("both_flag", BOTH, &with_flag(&[]));
    assert!(!dir.join("app.wasm").exists());
    assert_golden("both", BOTH, &BUILD);
}

/// The flag exists only for `--target wasm32`.
#[test]
fn the_flag_belongs_to_the_wasm32_target_alone() {
    for args in [
        vec!["build", "app.osk", "--allow-variable-time"],
        vec![
            "build",
            "app.osk",
            "--target",
            "linux-x86_64",
            "--allow-variable-time",
        ],
        vec!["check", "app.osk", "--allow-variable-time"],
    ] {
        let dir = workspace("flag_elsewhere", MIXES);
        let out = oskac(&dir, &args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(
                "does not take --allow-variable-time, which is taken by \
                 `oskac build --target wasm32`"
            ),
            "{args:?}"
        );
        assert_eq!(written(&dir), BTreeSet::from(["app.osk".to_string()]));
    }
}

/// Printing programs no longer meet `E0390` on the target (#979): the
/// constant-time answer is the only one, and with the flag the build works.
#[test]
fn a_program_that_prints_never_gets_the_unsupported_error() {
    for (case, source) in [("print_secret", MIXES), ("print_plain", UNREACHED)] {
        let dir = workspace(case, source);
        for args in [BUILD.to_vec(), with_flag(&[])] {
            let out = oskac(&dir, &args);
            assert!(
                !String::from_utf8_lossy(&out.stderr).contains("E0390"),
                "{case} {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
    let dir = workspace("print_flag", MIXES);
    assert_eq!(oskac(&dir, &with_flag(&[])).status.code(), Some(0));
    assert!(dir.join("app.wasm").exists());
}

/// Secret operations reached through a closure, a function value, or a
/// `std.rt` comparison are refused as well, and the flag builds them.
#[test]
fn secrets_reached_through_values_closures_and_the_runtime_are_refused() {
    for (case, source) in [
        ("through_values", THROUGH_VALUES),
        ("closure_only", CLOSURE_ONLY),
        ("compares", COMPARES),
    ] {
        let dir = assert_golden(case, source, &BUILD);
        assert!(!dir.join("app.wasm").exists(), "{case}");
        let flagged = workspace(&format!("{case}_flag"), source);
        let out = oskac(&flagged, &with_flag(&[]));
        assert_eq!(out.status.code(), Some(0), "{case}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("note:"),
            "{case}"
        );
    }
}

/// A panic in a wasm32 module is placed as the interpreter places it, with
/// the file in the report (`wasmtime/differential.sh` compares stderr): the
/// build gives the lowering the file's places, not none.
#[test]
fn a_wasm32_module_carries_the_places_of_its_panic_sites() {
    let program = "fn half(n: Int) -> Int {\n    100 / n\n}\n\nfn main(io: Stdout) -> Result<(), IoError> {\n    let r = half(0)\n    io.println(\"{r}\")\n}\n";
    let dir = workspace("places", program);
    assert_eq!(oskac(&dir, &BUILD).status.code(), Some(0));
    let bytes = std::fs::read(dir.join("app.wasm")).expect("a module");
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"app.osk"), "the module should name its source file");
    assert!(!has(b"bytes 0.."), "no unplaced span text");
}
