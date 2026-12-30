// SPDX-License-Identifier: Apache-2.0
//! `std.mlkem` parameter sets (spec #1358, ticket #1363, ADR 0065): each
//! set owns the sizes of its keys and ciphertexts in its types, so a value
//! of one set is never accepted where another is expected. The vectors are
//! in `crates/oskac/tests/fixtures/mlkem*_vectors.osk`.

mod common;

use common::assert_refused;

/// A key of one set passed to the function of another is a type error
/// that names both types, not a run-time check.
#[test]
fn a_key_of_one_set_is_refused_where_another_is_expected() {
    let src = r#"use std.mlkem

fn main(io: Stdout) -> Result<(), IoError> {
    let key = mlkem.EncapsulationKey768.from_bytes(Bytes.zeroed(1184))
    match key {
        Ok(k) => {
            let m: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(Bytes.zeroed(32))
            match m {
                Ok(message) => {
                    let _ = mlkem.encapsulate_512(k, message)
                }
                Err(_) => {}
            }
        }
        Err(_) => {}
    }
    Ok(())
}
"#;
    assert_refused(src, "E0220");
}
