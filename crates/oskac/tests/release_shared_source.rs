// SPDX-License-Identifier: Apache-2.0
//! `scripts/release/verify.osk` and the update checker decide the same
//! things about a release's ML-DSA-65 signature. Oska has no include and a
//! single file cannot import a module, so each holds a copy of that code
//! between `// BEGIN shared` and `// END shared`. This fails when the two
//! copies differ (#1485).

#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::Path;

fn shared_block(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let source = std::fs::read_to_string(path)
        .expect("the source")
        .replace("\r\n", "\n");
    let parts: Vec<&str> = source.split("\n// BEGIN shared\n").collect();
    assert_eq!(parts.len(), 2, "one BEGIN shared mark");
    let parts: Vec<&str> = parts[1].split("\n// END shared\n").collect();
    assert_eq!(parts.len(), 2, "one END shared mark");
    parts[0].to_string()
}

#[test]
fn the_release_verifier_and_the_update_checker_share_one_text() {
    let verifier = shared_block("../../scripts/release/verify.osk");
    let checker = shared_block("update/checker.osk");
    // A block moved out of the marks must not leave two equal, empty ones.
    for name in [
        "mldsa_required_major",
        "mldsa_required_minor",
        "mldsa_required_patch",
        "tag_numbers",
        "mldsa_required",
        "decode_hex",
        "copied",
        "parse_mldsa_key",
        "verify_mldsa",
        "sums_lines",
        "is_hex",
        "is_digit",
        "hex_value",
    ] {
        assert!(
            verifier.contains(&format!("\nfn {name}(")),
            "`{name}` is not in the shared block"
        );
    }
    let differs = verifier.lines().zip(checker.lines()).find(|(a, b)| a != b);
    assert!(
        verifier == checker,
        "the shared blocks of verify.osk and checker.osk differ; first differing lines: {differs:?}"
    );
}
