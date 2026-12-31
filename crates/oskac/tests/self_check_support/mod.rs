// SPDX-License-Identifier: Apache-2.0
//! Shared by the `oskac self check` tests: one run of the command against a
//! fixture release site. Each test file declares `mod common;`,
//! `mod differential;`, `mod update_site;` and `mod self_check_support;`.

#![allow(
    dead_code,
    reason = "only some tests of this binary use each helper, so the rest read as dead code"
)]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::path::PathBuf;
use std::process::Command;

use crate::common::portable::{json_path, output_of, set_home, Scratch};
use crate::common::Json;
use crate::update_site::{here, test_oskac, Server};

/// One `oskac self check` run: a scratch home with a "running" executable
/// and, optionally, a receipt.
pub struct Run {
    pub home: Scratch,
    pub exe: PathBuf,
    pub port: u16,
    pub chain_root: String,
    pub version: &'static str,
    pub now: &'static str,
}

/// The digest of the fixture executable `exe/genuine`, from the fixture's
/// signed `SHA256SUMS`.
pub fn genuine_digest() -> String {
    let sums = std::fs::read_to_string(here(
        "tests/fixtures/update/site/ok/releases/v0.6.0/SHA256SUMS",
    ))
    .expect("the fixture SHA256SUMS");
    sums.lines()
        .nth(1)
        .and_then(|l| l.split_whitespace().next())
        .expect("a digest")
        .to_string()
}

pub const NOW: &str = "1800000000";

impl Run {
    pub fn new(name: &str, port: u16, exe: &str) -> Run {
        let home = Scratch::new("self-check", name);
        let target = home.path().join("oskac-fixture");
        std::fs::copy(here("tests/fixtures/update/exe").join(exe), &target).expect("the fixture");
        Run {
            exe: target,
            home,
            port,
            chain_root: std::fs::read_to_string(here("tests/tls/pki/root.hex"))
                .expect("the test root")
                .trim()
                .to_string(),
            version: "0.6.0",
            now: NOW,
        }
    }

    pub fn receipt_path(&self) -> PathBuf {
        self.home.path().join(".oska").join("receipt.json")
    }

    /// An installer-style receipt that records the fixture executable.
    pub fn receipt(&self, serial: u64) -> &Run {
        let dir = self.home.path().join(".oska");
        std::fs::create_dir_all(&dir).expect("the Oska home");
        let text = format!(
            "{{\n  \"schema\": 1,\n  \"version\": \"{}\",\n  \"sha256\": \"{}\",\n  \"index_serial\": {serial},\n  \"files\": [\n    {{\"path\": {}, \"kind\": \"binary\", \"sha256\": \"{}\"}}\n  ]\n}}\n",
            self.version,
            genuine_digest(),
            json_path(&self.exe),
            genuine_digest()
        );
        std::fs::write(self.receipt_path(), text).expect("the receipt");
        self
    }

    pub fn oskac(&self, args: &[&str]) -> (i32, String, String) {
        let key = std::fs::read_to_string(here("tests/fixtures/update/test_key.pub"))
            .expect("the test key");
        let mut command = Command::new(test_oskac());
        set_home(&mut command, self.home.path())
            .env("OSKA_HOME", self.home.path().join(".oska"))
            .env("OSKAC_TEST_SITE_PORT", self.port.to_string())
            .env("OSKAC_TEST_SITE_ROOT", &self.chain_root)
            .env("OSKAC_TEST_SITE_KEY", key.trim())
            .env(
                "OSKAC_TEST_SITE_MLDSA_KEY",
                std::fs::read_to_string(here("tests/fixtures/update/test_mldsa_key.pub"))
                    .expect("the ML-DSA test key")
                    .trim(),
            )
            .env("OSKAC_TEST_NOW", self.now)
            .env("OSKAC_TEST_VERSION", self.version)
            .env("OSKAC_TEST_EXE", &self.exe)
            .env("OSKAC_TEST_ASSETS", "oskac-fixture")
            .arg("self")
            .args(args);
        let out = output_of(&mut command);
        (
            out.status.code().expect("an exit code"),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    pub fn serial_in_receipt(&self) -> String {
        let text = std::fs::read_to_string(self.receipt_path()).expect("the receipt");
        Json::parse(&text)
            .get("index_serial")
            .map(|v| format!("{v:?}"))
            .unwrap_or_default()
    }
}

pub fn identity(value: &Json) -> &Json {
    value.get("identity").expect("an identity")
}

/// A check against the fixture site `site` that expects `requests`
/// requests, with a receipt of serial `serial` when it is given.
pub fn check(
    name: &str,
    site: &str,
    exe: &str,
    serial: Option<u64>,
    requests: usize,
    args: &[&str],
    tweak: impl FnOnce(&mut Run),
) -> (Run, (i32, String, String)) {
    let server = Server::start("site", "chain_good.hex", site, requests);
    let mut run = Run::new(name, server.port, exe);
    if let Some(serial) = serial {
        run.receipt(serial);
    }
    tweak(&mut run);
    let answer = run.oskac(args);
    assert_eq!(server.served(), requests, "the number of requests");
    (run, answer)
}
