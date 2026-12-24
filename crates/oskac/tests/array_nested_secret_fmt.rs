// SPDX-License-Identifier: Apache-2.0
//! `oskac fmt` on nested and secret arrays (spec #1255, ticket #1293):
//! `Array<Array<U8, 256>, 4>` and a secret array with a generic length are
//! spaced and kept as written.
//!
//! The golden file is in `tests/golden/array_nested_secret/`. To regenerate
//! it after an intended change, run `UPDATE_GOLDEN=1 cargo test -p oskac
//! --test array_nested_secret_fmt` and review the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::PathBuf;

use common::golden::assert_golden_file;
use common::portable::{output_with_input, Scratch};

#[test]
fn fmt_spaces_nested_and_generic_secret_array_types() {
    let dir = Scratch::new("array_nested_secret", "fmt");
    let src = "fn f(m: Array<Array<U8,256>,4>) {\n}\n\nfn g<const N: Int>(k: Array<Secret<U8>,N>, n: Array<Array<Secret<U8>,N>,2>) {\n}\n";
    let output = output_with_input(
        std::process::Command::new(env!("CARGO_BIN_EXE_oskac"))
            .args(["fmt", "-"])
            .current_dir(&dir),
        src.as_bytes(),
    );
    let out = format!(
        "--- input\n{src}--- output\n{}--- exit {:?}\n",
        String::from_utf8(output.stdout).expect("UTF-8"),
        output.status.code()
    );
    let golden =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/array_nested_secret/fmt.txt");
    assert_golden_file(&golden, &out);
}
