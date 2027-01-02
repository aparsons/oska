// SPDX-License-Identifier: Apache-2.0
//! Shared by the `std.tls` test programs: the loopback test server, the
//! recorded handshakes and the replay program. Each test file declares
//! `mod differential;` and `mod tls_support;`.

#![allow(
    dead_code,
    reason = "only some tests of this binary use each helper, so the rest read as dead code"
)]
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

use crate::differential::{build_native, Case};

pub const SERVER: &str = include_str!("../tls/server.osk");
pub const CLIENT: &str = include_str!("../tls/client.osk");
pub const REPLAY: &str = include_str!("../tls/replay.osk");
pub const ROOT: &str = include_str!("../tls/pki/root.hex");
pub const TLS_MODULE: &str = include_str!("../../../oska-check/src/std/tls.osk");

pub const OPEN: &str = "connected\nclosed after: echo:hello\n";

pub fn pki(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/tls/pki")
        .join(file)
}

/// The certificate chain file the server sends for a scenario.
pub fn chain_for(scenario: &str) -> PathBuf {
    pki(match scenario {
        "wrong_host" => "chain_wrong_host.hex",
        "expired" => "chain_expired.hex",
        "unknown_issuer" => "chain_unknown.hex",
        "no_intermediate" => "chain_no_intermediate.hex",
        _ => "chain_good.hex",
    })
}

pub fn recording(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/tls/recorded")
        .join(format!("{name}.txt"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The test server, built natively once for every test of this file.
pub fn server_exe() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| build_native(&Case::file("tls_server", SERVER)).0)
}

/// A running test server, killed when it is dropped.
pub struct Server {
    child: Child,
    pub port: u16,
    lines: BufReader<std::process::ChildStdout>,
}

impl Server {
    /// Start the server for `scenario` to serve `connections` connections,
    /// and read the port it prints.
    pub fn start(scenario: &str, connections: usize) -> Server {
        Server::start_with(server_exe(), scenario, connections)
    }

    /// The same, for the server program at `exe`.
    pub fn start_with(exe: &Path, scenario: &str, connections: usize) -> Server {
        let mut child = Command::new(exe)
            .arg(chain_for(scenario))
            .arg(pki("leaf.key.hex"))
            .arg(scenario)
            .arg(connections.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the test server should start");
        let mut lines = BufReader::new(child.stdout.take().expect("a piped stdout"));
        let mut line = String::new();
        lines
            .read_line(&mut line)
            .expect("the server prints its port");
        let port = line
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("the server printed {line:?}, not a port"));
        Server { child, port, lines }
    }

    /// Wait for the server to serve every connection and give what it said
    /// on stderr after each: `alert N` or `no alert`.
    pub fn alerts(mut self) -> Vec<String> {
        let mut text = String::new();
        self.child
            .stderr
            .take()
            .expect("a piped stderr")
            .read_to_string(&mut text)
            .expect("the server's stderr");
        let mut rest = String::new();
        let _ = self.lines.read_to_string(&mut rest);
        text.lines()
            .filter(|l| *l != "listening")
            .map(str::to_string)
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The replay program, built once, and what it prints for `mode` and the
/// recording `name`.
pub fn replay(name: &str, mode: &[&str]) -> String {
    static EXE: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    let (exe, dir) = EXE.get_or_init(|| build_native(&Case::file("tls_replay_mutations", REPLAY)));
    let mut child = Command::new(exe)
        .current_dir(dir)
        .args(mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the replay program should run");
    let text = recording(name);
    child
        .stdin
        .take()
        .expect("a piped stdin")
        .write_all(text.as_bytes())
        .expect("the recording goes to stdin");
    let output = child.wait_with_output().expect("the replay program ends");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}
