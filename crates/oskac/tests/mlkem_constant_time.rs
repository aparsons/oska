// SPDX-License-Identifier: Apache-2.0
//! `std.mlkem`'s machine code (ADR 0012, ticket #1364): on every shipped
//! native backend, no branch and no memory address depends on a secret, in
//! key generation, encapsulation and decapsulation of all three parameter
//! sets, called directly and as `std.kem` `Kem`s.
//!
//! `SampleNTT` and the matrix work on the public seed `rho`, so their
//! rejection loop is not on secret data. The API takes `d`, `z` and `m` and
//! gives the shared secret as `Array<U8, 32>`, public by type: the module
//! only copies those bytes until it wraps them in a `Secret` again.

mod constant_time_support;

use constant_time_support::{
    assert_a_branchy_select_is_seen, assert_constant_time, assert_public_results,
};

const PROGRAM: &str = include_str!("fixtures/constant_time/mlkem.osk");
const MODULE: &str = include_str!("../../oska-check/src/std/mlkem.osk");

#[test]
fn the_machine_code_of_std_mlkem_is_constant_time() {
    assert_constant_time(
        PROGRAM,
        &[
            "pkg.std.mlkem.decaps_internal",
            "pkg.std.mlkem.ntt",
            "pkg.std.mlkem.ntt_inverse",
            "pkg.std.mlkem.multiply_ntt",
            "pkg.std.mlkem.byte_encode",
            "pkg.std.mlkem.byte_decode",
            "pkg.std.mlkem.sample_cbd",
            "pkg.std.mlkem.bit_at",
            "pkg.std.mlkem.reduce",
            "pkg.std.mlkem.compress",
            "pkg.std.mlkem.decompress",
            "pkg.std.mlkem.divide_q",
            "pkg.std.sha3.keccak_f_secret",
            "pkg.std.sha3.absorb_secret_block",
            "pkg.std.sha3.secret_state_bytes",
        ],
    );
}

/// The inspection can fail on this program: with `ct_select`, which picks
/// the shared secret on implicit rejection, lowered to a branch, it does.
#[test]
fn a_branching_implicit_rejection_would_be_seen() {
    assert_a_branchy_select_is_seen(PROGRAM);
}

/// Each place the module makes a secret public, and why it may.
#[test]
fn std_mlkem_makes_public_only_what_it_says() {
    assert_public_results(MODULE, &[
        ("DecapsulationKey512.expose", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("decapsulate_512", 2, "the key's bytes as a `Secret`, and whether the hash inside a decapsulation key is wrong (FIPS 203, section 7.3), which is an error the caller sees"),
        ("DecapsulationKey768.expose", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("decapsulate_768", 2, "the key's bytes as a `Secret`, and whether the hash inside a decapsulation key is wrong (FIPS 203, section 7.3), which is an error the caller sees"),
        ("DecapsulationKey1024.expose", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("decapsulate_1024", 2, "the key's bytes as a `Secret`, and whether the hash inside a decapsulation key is wrong (FIPS 203, section 7.3), which is an error the caller sees"),
        ("kpke_keygen", 1, "`rho`, which is the end of the encapsulation key"),
        ("keygen_internal", 1, "the encapsulation key, which is public"),
        ("encaps_internal", 2, "the ciphertext, sent to the peer, and the shared secret as the API returns it"),
        ("decaps_internal", 2, "the encapsulation key stored in the decapsulation key, and the shared secret, after `ct_select` has chosen it without a branch"),
        ("MlKem512.keygen", 4, "the random `CryptoKey`'s bytes, `d` and `z` into the arrays `keygen` takes, and the new key's `Secret` to make its `CryptoKey`"),
        ("MlKem512.encapsulate", 2, "`m` out of its `CryptoKey`, into the array `encapsulate` takes"),
        ("MlKem512.decapsulate", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("MlKem768.keygen", 4, "the random `CryptoKey`'s bytes, `d` and `z` into the arrays `keygen` takes, and the new key's `Secret` to make its `CryptoKey`"),
        ("MlKem768.encapsulate", 2, "`m` out of its `CryptoKey`, into the array `encapsulate` takes"),
        ("MlKem768.decapsulate", 1, "the key's bytes as a `Secret`: nothing is made public"),
        ("MlKem1024.keygen", 4, "the random `CryptoKey`'s bytes, `d` and `z` into the arrays `keygen` takes, and the new key's `Secret` to make its `CryptoKey`"),
        ("MlKem1024.encapsulate", 2, "`m` out of its `CryptoKey`, into the array `encapsulate` takes"),
        ("MlKem1024.decapsulate", 1, "the key's bytes as a `Secret`: nothing is made public"),
    ]);
}
