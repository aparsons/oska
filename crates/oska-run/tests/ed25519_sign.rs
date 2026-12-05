// SPDX-License-Identifier: Apache-2.0
//! `std.ed25519` key generation and signing (#1075, spec #1044, ADR 0012):
//! RFC 8032's test vectors (section 7.1) signed from their seeds, a
//! sign-then-verify round trip, and a changed message refused. The
//! programs are Oska programs; each also runs natively where native
//! executables run and must print the same (`common/mod.rs`), so the
//! interpreter and every native backend give one signature.

mod common;

use common::run_differential;
use oska_run::FakeHost;

/// RFC 8032 section 7.1: seed, public key, message and signature, in
/// hexadecimal.
const VECTORS: [(&str, &str, &str, &str); 3] = [
    (
        "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
        "",
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    ),
    (
        "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
        "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
        "72",
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
    ),
    (
        "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
        "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
        "af82",
        "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
    ),
];

/// With `seed` and `message` in hexadecimal, print the public key, the signature, whether the
/// existing verifier accepts it, and whether it accepts it for a changed
/// message.
fn sign(seed: &str, message: &str) -> String {
    format!(
        r#"use std.ed25519

fn hex(text: String) -> Bytes {{
    Bytes.from_hex(text).unwrap_or(Bytes.new())
}}

fn main(io: Stdout) -> Result<(), IoError> {{
    let seed = Secret.new(hex("{seed}"))
    let message = hex("{message}")
    match ed25519.SigningKey.from_seed(seed) {{
        Some(key) => {{
            let signature = key.sign(message)
            io.println(key.public_key().to_bytes().to_hex())?
            io.println(signature.to_hex())?
            io.println(if ed25519.verify(key.public_key(), message, signature) {{ "valid" }} else {{ "invalid" }})?
            var changed = message
            changed.push(0)
            io.println(if ed25519.verify(key.public_key(), changed, signature) {{ "valid" }} else {{ "invalid" }})
        }}
        None => io.println("no key")
    }}
}}
"#
    )
}

#[test]
fn rfc_8032_vectors_are_signed_the_same_on_every_backend() {
    for (seed, public, message, signature) in VECTORS {
        let out = run_differential(&mut FakeHost::new(), &sign(seed, message), &[]);
        assert!(
            out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
            "{out:#?}"
        );
        assert_eq!(
            out.stdout,
            format!("{public}\n{signature}\nvalid\ninvalid\n"),
            "seed {seed}"
        );
    }
}

#[test]
fn a_seed_that_is_not_32_bytes_gives_no_key() {
    for seed in ["", "00", &"00".repeat(31), &"00".repeat(33)] {
        let out = run_differential(&mut FakeHost::new(), &sign(seed, "00"), &[]);
        assert!(out.panic.is_none() && out.exit_code == 0, "{out:#?}");
        assert_eq!(out.stdout, "no key\n", "seed {seed:?}");
    }
}
