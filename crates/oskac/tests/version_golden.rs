// SPDX-License-Identifier: Apache-2.0
//! End-to-end tests of `oskac --version` (spec #70, ticket #82): plain text
//! by default and a JSON object with `--format=json`, which the agent guide
//! and the agent-setup prompt rely on.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use std::process::{Command, Output};

fn oskac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oskac"))
        .args(args)
        .output()
        .expect("oskac should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("output should be UTF-8")
}

#[test]
fn version_prints_plain_text_by_default() {
    let output = oskac(&["--version"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        format!(
            "oskac {}\nzone data {}\n",
            env!("CARGO_PKG_VERSION"),
            oska_check::zone_data_version()
        )
    );
}

#[test]
fn version_prints_json_with_format_json() {
    let output = oskac(&["--version", "--format=json"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stderr), "");
    assert_eq!(
        text(&output.stdout),
        format!(
            "{{\"name\":\"oskac\",\"version\":\"{}\",\"zone_data\":\"{}\"}}\n",
            env!("CARGO_PKG_VERSION"),
            oska_check::zone_data_version()
        )
    );
}

#[test]
fn short_version_flag_also_prints_json() {
    let output = oskac(&["-V", "--format=json"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stdout).starts_with("{\"name\":\"oskac\""));
}

#[test]
fn the_zone_data_version_is_the_release_time_zone_returns() {
    // `oskac --version` and `time.zone_data_version()` name one release.
    let dir = std::env::temp_dir().join(format!("oskac-zone-version-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let program = dir.join("main.osk");
    std::fs::write(
        &program,
        "use std.time\n\nfn main(io: Stdout) -> Result<(), IoError> {\n    let v = time.zone_data_version()\n    io.println(\"{v}\")?\n    Ok(())\n}\n",
    )
    .expect("the program is written");
    let run = oskac(&["run", program.to_str().expect("a UTF-8 path")]);
    let reported = text(&run.stdout);
    let version = oskac(&["--version"]);
    let line = text(&version.stdout);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(reported.trim(), oska_check::zone_data_version());
    assert!(
        line.lines()
            .any(|l| l == format!("zone data {}", reported.trim())),
        "{line}"
    );
}
