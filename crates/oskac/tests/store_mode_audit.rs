// SPDX-License-Identifier: Apache-2.0
//! The authority report names the mode a program asks a store for (ADR 0055,
//! #1102): `store_mode_sealed`, `store_mode_authenticated` and
//! `store_mode_plain` for a call of `store.open_with_mode` (or
//! `store.open_retaining_with_mode`) with a literal mode, and `store_mode_computed` when the mode is not a literal. A call of
//! `store.open` asks for nothing, is Sealed, and has no line.
//!
//! The expected output is in `tests/golden/store_mode_audit/`. To regenerate
//! it after an intended change, run `UPDATE_GOLDEN=1 cargo test -p oskac
//! --test store_mode_audit` and review the diff.

mod common;

use common::golden::assert_golden_file;
use common::run_limits::{oskac_in, program};
use std::path::Path;

const SRC: &str = r#"use std.json
use std.store

fn to_value(n: Int) -> json.Value {
    json.Value.Number(json.Number.from_int(n))
}

fn from_value(v: json.Value) -> Option<Int> {
    v.int("n")
}

fn default_mode(read: DirRead, dir: DirWrite, key: Secret<Bytes>, cp: store.CheckpointCapability) -> Result<Int, store.StoreError> {
    store.open(read, dir, key, store.Codec.new(to_value, from_value), cp, |s: store.Store<Int>| { s.len() })
}

fn sealed(read: DirRead, dir: DirWrite, key: Secret<Bytes>, cp: store.CheckpointCapability) -> Result<Int, store.StoreError> {
    store.open_with_mode(read, dir, key, store.Codec.new(to_value, from_value), cp, store.StoreMode.Sealed, |s: store.Store<Int>| { s.len() })
}

fn authenticated(read: DirRead, dir: DirWrite, key: Secret<Bytes>, cp: store.CheckpointCapability) -> Result<Int, store.StoreError> {
    store.open_with_mode(read, dir, key, store.Codec.new(to_value, from_value), cp, store.StoreMode.Authenticated, |s: store.Store<Int>| { s.len() })
}

fn plain(read: DirRead, dir: DirWrite, key: Secret<Bytes>, cp: store.CheckpointCapability) -> Result<Int, store.StoreError> {
    store.open_with_mode(read, dir, key, store.Codec.new(to_value, from_value), cp, store.StoreMode.Plain, |s: store.Store<Int>| { s.len() })
}

fn retaining(read: DirRead, dir: DirWrite, key: Secret<Bytes>, cp: store.CheckpointCapability) -> Result<Int, store.StoreError> {
    store.open_retaining_with_mode(read, dir, key, store.Codec.new(to_value, from_value), cp, store.Retention.current(), store.StoreMode.Plain, |s: store.Store<Int>| { s.len() })
}

fn chosen(read: DirRead, dir: DirWrite, key: Secret<Bytes>, cp: store.CheckpointCapability, mode: store.StoreMode) -> Result<Int, store.StoreError> {
    store.open_with_mode(read, dir, key, store.Codec.new(to_value, from_value), cp, mode, |s: store.Store<Int>| { s.len() })
}

fn main(io: Stdout) -> Result<(), IoError> {
    io.println("store modes")?
    Ok(())
}
"#;

fn report(name: &str, args: &[&str]) {
    let dir = program(&format!("store-mode-audit-{name}"), SRC);
    let out = oskac_in(&dir, args);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let golden = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/store_mode_audit")
        .join(name);
    assert_golden_file(&golden, &text);
}

#[test]
fn the_human_report_names_each_stores_mode() {
    report("check.txt", &["check", "main.osk"]);
}

#[test]
fn the_json_report_names_each_stores_mode() {
    report("check.json", &["check", "main.osk", "--format=json"]);
}
