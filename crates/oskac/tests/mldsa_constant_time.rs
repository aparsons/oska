// SPDX-License-Identifier: Apache-2.0
//! `std.mldsa`'s machine code (ADR 0012, ticket #1368): on every shipped
//! native backend, no branch and no memory address depends on a secret, in
//! key generation and signing of all three parameter sets. (Verification
//! works on public values only.)
//!
//! FIPS 204 signs by rejection sampling, and its security argument lets
//! these be public, each an `expose()` the last test pins: whether a
//! sampled nibble is rejected, `w1`, whether a signing attempt is rejected,
//! the hint bits, and `z` once an attempt is accepted. Everything else
//! stays secret: the branches on those are on public values, and the loops
//! run a number of times that reveals only them.

mod constant_time_support;

use constant_time_support::{
    assert_a_branchy_select_is_seen, assert_constant_time, assert_public_results,
};

const PROGRAM: &str = include_str!("fixtures/constant_time/mldsa.osk");
const MODULE: &str = include_str!("../../oska-check/src/std/mldsa.osk");

#[test]
fn the_machine_code_of_std_mldsa_is_constant_time() {
    assert_constant_time(
        PROGRAM,
        &[
            "pkg.std.mldsa.sign_internal",
            "pkg.std.mldsa.keygen_internal",
            "pkg.std.mldsa.s_red",
            "pkg.std.mldsa.s_ntt",
            "pkg.std.mldsa.s_ntt_inverse",
            "pkg.std.mldsa.s_mat_vec",
            "pkg.std.mldsa.s_scale",
            "pkg.std.mldsa.s_poly_add",
            "pkg.std.mldsa.s_poly_sub",
            "pkg.std.mldsa.s_decompose",
            "pkg.std.mldsa.s_abs_centered",
            "pkg.std.mldsa.s_abs_signed",
            "pkg.std.mldsa.s_less",
            "pkg.std.mldsa.s_bit_pack",
            "pkg.std.mldsa.s_bit_unpack",
            "pkg.std.mldsa.s_rej_bounded_poly",
            "pkg.std.sha3.keccak_f_secret",
            "pkg.std.sha3.absorb_secret_block",
            "pkg.std.sha3.secret_state_bytes",
        ],
    );
}

/// The inspection can fail on this program: with `ct_select`, which
/// `Decompose` uses on the secret commitment, lowered to a branch, it does.
#[test]
fn a_branching_decompose_would_be_seen() {
    assert_a_branchy_select_is_seen(PROGRAM);
}

/// Each place the module makes a secret public, and why it may.
#[test]
fn std_mldsa_makes_public_only_what_it_says() {
    assert_public_results(MODULE, &[
        ("PrivateKey65.expose", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_65", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_65_deterministic", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_65_with_randomness", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("PrivateKey44.expose", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_44", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_44_deterministic", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_44_with_randomness", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("PrivateKey87.expose", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_87", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_87_deterministic", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("sign_87_with_randomness", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("s_rej_bounded_poly", 1, "whether a sampled nibble is rejected, which tells nothing of the accepted values (RejBoundedPoly, algorithm 31)"),
        ("s_expose_vector", 1, "`z` of the accepted attempt, part of the signature; `sign_internal` is its only caller"),
        ("keygen_internal", 2, "`rho` and `t1`, which are the public key"),
        ("sign_internal", 6, "`rho` and `tr`, which are public-key data; `w1`, the commitment the signature hashes; whether the norm bounds reject the attempt; the hint bits; and whether `ct0` or the number of hints rejects it"),
    ]);
}
