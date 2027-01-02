// SPDX-License-Identifier: Apache-2.0
//! The hybrid post-quantum group X25519MLKEM768 of `std.tls` (RFC 10024,
//! ADR 0065): the key share path, a recorded handshake and the live interop
//! tests. The hybrid's loopback scenarios are in `native_tls.rs`.

#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(windows, target_arch = "x86_64")
))]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
mod differential;
mod tls_support;

use std::path::Path;
use std::process::Command;

use differential::{assert_same, build_native, Case};
use tls_support::{recording, replay, Server, CLIENT, OPEN, REPLAY, ROOT, SERVER, TLS_MODULE};

const FAKE_KEM: &str = include_str!("tls/fake_kem.osk");

#[test]
fn a_key_exchange_with_hqc_sized_shares_goes_through_the_key_share_path() {
    // No size of the hybrid is written in `std.tls`: the sizes are the
    // types' of `std.hybrid` (ADR 0065).
    for size in ["1216", "1120", "1184", "1088", "7245", "14485"] {
        assert!(
            !TLS_MODULE.contains(size),
            "std.tls should not hold the size {size}"
        );
    }
    let package = |name: &str, main: &str, modules: &[(&str, &str)]| {
        let mut files = vec![
            (
                "oska.toml",
                "[package]\nname = \"kem\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.osk", main),
            ("src/hybrid.osk", FAKE_KEM),
        ];
        files.extend_from_slice(modules);
        Case::package(name, &files)
    };
    // The copies of the server and of the client take `pkg.hybrid`, the fake,
    // where the real ones take `std.hybrid`.
    let server_main = SERVER.replace("use std.hybrid\n", "use pkg.hybrid\n");
    assert_ne!(server_main, SERVER);
    let (server_exe, _) = build_native(&package("tls_server_fake_kem", &server_main, &[]));
    let tls = TLS_MODULE.replace("use std.hybrid\n", "use pkg.hybrid\n");
    assert_ne!(tls, TLS_MODULE);
    let client_main = CLIENT.replace("use std.tls\n", "use pkg.tls\n");
    let (client_exe, client_dir) = build_native(&package(
        "tls_client_fake_kem",
        &client_main,
        &[("src/tls.osk", &tls)],
    ));
    let server = Server::start_with(&server_exe, "hybrid", 1);
    let port = server.port.to_string();
    let output = Command::new(client_exe)
        .current_dir(client_dir)
        .args([port.as_str(), "127.0.0.1", "hybrid", ROOT.trim()])
        .output()
        .expect("the client should run");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        OPEN,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(server.alerts(), vec!["no alert".to_string()]);
}

/// The recording of a handshake with openssl 3.5's server that chose
/// X25519MLKEM768 (RFC 10024), made by `scripts/tls-fixtures/record.py`. It
/// is kept apart from `RECORDINGS`: the mutation sweeps there flip the
/// fields of an x25519 ServerHello.
const HYBRID_RECORDING: &str = "hybrid_x25519mlkem768";

#[test]
fn a_recorded_handshake_with_the_hybrid_group_replays_on_both_backends() {
    let recorded = recording(HYBRID_RECORDING);
    // The server chose group 0x11ec with a 1120-byte share.
    assert!(
        recorded.contains("11ec0460"),
        "the recording should hold the hybrid"
    );
    let case = Case::file("tls_replay_hybrid", REPLAY)
        .with_args(&["exact"])
        .with_stdin(&recorded);
    let outcome = assert_same(&case);
    assert_eq!(outcome.stdout, "done\n", "{outcome:#?}");
    assert_eq!(outcome.exit_code, Some(0));
}

#[test]
fn a_damaged_hybrid_share_fails_the_handshake_with_an_encrypted_alert() {
    // The ServerHello record is the first server record; its share starts
    // after the group (2 bytes) and the length (2 bytes).
    let recorded = recording(HYBRID_RECORDING);
    let record = recorded
        .lines()
        .find_map(|l| l.strip_prefix("S "))
        .expect("a server record");
    let at = record.find("11ec0460").expect("the group") / 2 + 4;
    // A bit in the ML-KEM ciphertext, and one in the X25519 part: the
    // secret differs either way, so the server's records do not decrypt.
    for offset in [at + 10, at + 1088 + 5] {
        assert_eq!(
            replay(HYBRID_RECORDING, &["flip", "0", &offset.to_string(), "0"]),
            "failed protocol encrypted alert",
            "offset {offset}"
        );
    }
    assert_eq!(
        replay(HYBRID_RECORDING, &["drop", "0"]),
        "failed protocol alert 10"
    );
}

/// The live hybrid interop tests (`tls/hybrid_hosts.osk`, run by the
/// `tls-interop` workflow) compile, and a plain run skips every one of them.
#[test]
fn the_hybrid_host_tests_are_skipped_without_integration() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/tls/hybrid_hosts.osk");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("test")
        .arg(&file)
        .env_clear()
        .output()
        .expect("oskac should run");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{out}");
    assert!(
        out.contains("3 tests: 0 passed, 0 failed, 3 skipped"),
        "{out}"
    );
}
