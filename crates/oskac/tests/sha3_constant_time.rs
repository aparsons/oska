// SPDX-License-Identifier: Apache-2.0
//! `std.sha3`'s machine code (ADR 0012, ticket #1377): on every shipped
//! native backend, no branch and no memory address depends on a secret, in
//! the `_secret` functions. The module makes nothing public.

mod constant_time_support;

use constant_time_support::{assert_constant_time, assert_public_results};

const PROGRAM: &str = include_str!("fixtures/constant_time/sha3.osk");
const MODULE: &str = include_str!("../../oska-check/src/std/sha3.osk");

#[test]
fn the_machine_code_of_std_sha3_is_constant_time() {
    assert_constant_time(
        PROGRAM,
        &[
            "pkg.std.sha3.sponge_secret",
            "pkg.std.sha3.absorb_secret_block",
            "pkg.std.sha3.secret_state_bytes",
            "pkg.std.sha3.keccak_f_secret",
        ],
    );
}

#[test]
fn std_sha3_makes_nothing_public() {
    assert_public_results(MODULE, &[]);
}
