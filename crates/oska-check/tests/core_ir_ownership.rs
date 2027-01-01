// SPDX-License-Identifier: Apache-2.0
//! Core IR version 8 carries the use-once marker of a type and the `ref`
//! of a parameter (ADR 0082, #1386). The golden `tests/core_ir/ownership.json`
//! pins the form; refresh it with `UPDATE_GOLDEN=1` for an intentional
//! change only.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

use std::path::PathBuf;

use oska_check::core_ir;

#[test]
fn use_once_types_and_ref_parameters_export_to_the_golden_form() {
    let src = "affine struct Token { n: Int }\n\
               linear struct Ticket { n: Int }\n\
               struct Holder { t: Token }\n\
               struct Plain { n: Int }\n\
               fn read(ref p: Plain) -> Int { p.n }\n\
               fn spend(t: Token) -> Int { t.n }\n";
    let report = oska_check::check_module(src);
    let program = report
        .program
        .unwrap_or_else(|| panic!("{src} should check: {:#?}", report.diagnostics));
    let actual = core_ir::export(&program)
        .unwrap_or_else(|refusal| panic!("{src} should export, refused: {refusal}"));
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("core_ir")
        .join("ownership.json");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}; refresh with UPDATE_GOLDEN=1", path.display()));
    assert_eq!(actual, expected, "core IR of the ownership program differs");
}
