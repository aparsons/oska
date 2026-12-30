// SPDX-License-Identifier: Apache-2.0
//! A policy with a malformed field is refused by `policy sign`, `policy
//! verify` and every gated command, and the refusal names the field (spec
//! #1471, ticket #1472, ADR 0078).
//!
//! `policy sign` refuses such a policy, so the signatures of the verifier's
//! and the gate's cases are made with `ssh-keygen` directly, over the
//! canonical text written out here.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::portable::{keygen, set_home, Scratch};

/// Each field with a wrong shape, as compact JSON.
const MALFORMED: [(&str, &str); 15] = [
    ("project", "7"),
    ("version", "\"1\""),
    ("baseline", "[]"),
    ("approved", "{\"wire\":\"Net\"}"),
    ("grant", "{}"),
    ("ceilings", "{\"HostConnect\":\"public\"}"),
    ("protected", "[\"kept.txt\"]"),
    ("permit_weakening", "{}"),
    ("permit_weakening", "[\"test_removed\"]"),
    ("guard_base", "\"main\""),
    ("guard_base", "-1"),
    ("ceilings", "{\"HostConnect\":1.5}"),
    ("permit_weakening", "[{}]"),
    (
        "protected",
        "[{\"path\":\"../x\",\"sha256\":\"0000000000000000000000000000000000000000000000000000000000000000\"}]",
    ),
    ("protected", "[{\"path\":\"x\",\"sha256\":\"00\"}]"),
];

/// The canonical text of a policy whose `field` is `value`.
fn policy(field: &str, value: &str) -> String {
    let mut fields = vec![("project", "\"demo\""), ("version", "1")];
    fields.retain(|(name, _)| *name != field);
    fields.push((field, value));
    fields.sort_unstable();
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("\"{name}\":{value}"))
        .collect();
    format!("{{{}}}\n", fields.join(","))
}

/// A package `ws` named `demo`, and the person's key and Oska home outside
/// it; `None` without `ssh-keygen`.
fn workspace(case: &str) -> Option<Scratch> {
    let dir = Scratch::new("oskac-policy-fields", case);
    for part in ["ws/src", "home", "keys"] {
        std::fs::create_dir_all(dir.join(part)).expect("a directory");
    }
    if !keygen(&dir.join("keys"), "key") {
        return None;
    }
    std::fs::write(
        dir.join("ws/oska.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("a manifest");
    std::fs::write(
        dir.join("ws/src/main.osk"),
        "fn main(io: Stdout) -> Result<(), IoError> {\n    io.println(\"hello\")\n}\n",
    )
    .expect("a program");
    Some(dir)
}

fn oskac(dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oskac"));
    command
        .args(args)
        .current_dir(dir.join("ws"))
        .stdin(Stdio::null())
        .env("OSKA_CACHE_DIR", dir.join("cache"))
        .env_remove("OSKA_CACHE");
    set_home(&mut command, &dir.join("home"));
    command.env("OSKA_HOME", dir.join("home"));
    command.output().expect("oskac should run")
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn refused(output: &Output, exit: i32, field: &str) {
    let said = said(output);
    assert_eq!(output.status.code(), Some(exit), "{field}: {said}");
    assert!(said.contains("not a valid policy"), "{field}: {said}");
    assert!(said.contains(&format!("`{field}`")), "{field}: {said}");
}

#[test]
fn sign_refuses_a_malformed_field_and_writes_no_signature() {
    let Some(dir) = workspace("sign") else { return };
    let key = dir.join("keys/key");
    let key = key.to_str().expect("a UTF-8 path");
    for (field, value) in MALFORMED {
        std::fs::write(dir.join("ws/oska-policy.json"), policy(field, value)).expect("a policy");
        let out = oskac(&dir, &["policy", "sign", "--key", key]);
        refused(&out, 1, field);
        assert!(!dir.join("ws/oska-policy.json.sig").exists(), "{field}");
    }
}

#[test]
fn verify_and_gated_commands_refuse_a_signed_malformed_field() {
    let Some(dir) = workspace("signed") else {
        return;
    };
    std::fs::copy(dir.join("keys/key.pub"), dir.join("home/policy.pub")).expect("the key");
    for (field, value) in MALFORMED {
        std::fs::write(dir.join("ws/oska-policy.json"), policy(field, value)).expect("a policy");
        let _ = std::fs::remove_file(dir.join("ws/oska-policy.json.sig"));
        // Relative: Windows `ssh-keygen` does not open a `\\?\` path.
        let signed = Command::new("ssh-keygen")
            .args(["-q", "-Y", "sign", "-n", "oska-policy", "-f", "../keys/key"])
            .arg("oska-policy.json")
            .current_dir(dir.join("ws"))
            .stdin(Stdio::null())
            .status()
            .expect("ssh-keygen should run");
        assert!(signed.success());
        refused(&oskac(&dir, &["policy", "verify"]), 1, field);
        for command in ["check", "run"] {
            let out = oskac(&dir, &[command, "."]);
            refused(&out, 3, field);
            assert!(said(&out).contains("unauthorized"), "{}", said(&out));
        }
    }
}
