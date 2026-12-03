// SPDX-License-Identifier: Apache-2.0
//! `oskac run` on a broken postcondition (#107, spec #105): `P0007` is an
//! ordinary panic, reported in the JSON shape of every panic, with exit
//! code 101, and `--release` evaluates contracts too.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::portable::json_escape;
use std::path::Path;
use std::process::Command;

const SRC: &str = "fn absolute(x: Int) -> Int
    ensures |r| r >= 0
{
    x
}

fn main() {
    let y = absolute(-1)
}
";

#[test]
fn a_broken_postcondition_under_release_is_a_json_panic_exiting_101() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("postcondition.osk");
    std::fs::write(&path, SRC).expect("should write the source file");
    let output = Command::new(env!("CARGO_BIN_EXE_oskac"))
        .arg("run")
        .arg(&path)
        .args(["--release", "--format=json"])
        .output()
        .expect("oskac should run");
    let start = SRC.find("ensures").expect("the clause");
    let end = start + "ensures |r| r >= 0".len();
    // The call of `absolute` in `main`, the frame below the panic's.
    let call = SRC.find("absolute(-1)").expect("the call");
    let call_end = call + "absolute(-1)".len();
    assert_eq!(output.status.code(), Some(101));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!(
            "{{\"code\":\"P0007\",\"message\":\"postcondition violated: `absolute` ensures \
             `r >= 0`, broken by the return at line 4, column 5\",\
             \"path\":\"{}\",\"span\":{{\"start\":{start},\"end\":{end}}},\
             \"line\":2,\"column\":5,\"end_line\":2,\"end_column\":23,\"severity\":\"error\",\
             \"url\":\"https://oskalang.dev/codes/P0007\",\"related\":[],\"suggestions\":[],\
             \"frames\":[{{\"function\":\"absolute\",\"path\":\"{path}\",\
             \"span\":{{\"start\":{start},\"end\":{end}}},\"line\":2,\"column\":5}},\
             {{\"function\":\"main\",\"path\":\"{path}\",\
             \"span\":{{\"start\":{call},\"end\":{call_end}}},\"line\":8,\"column\":13}}],\
             \"frames_omitted\":0}}\n",
            json_escape(&path.to_string_lossy()),
            path = json_escape(&path.to_string_lossy()),
        )
    );
}
