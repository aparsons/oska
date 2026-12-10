// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_snapshot_policy` test files: the program they run, the worlds they build and the checks on files.
#![allow(
    dead_code,
    reason = "only some tests of a binary use each helper, so the rest read as dead code"
)]
#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "test code: a panic or a failed expect is a failed assertion"
)]

use crate::common::{run_differential, run_interpreted};
use oska_run::FakeHost;

/// `main` with `io`, `read` and `dir` on `/data` and a codec; `body` runs
/// inside it.
pub fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.store

struct Item {{ name: Untrusted<String>, qty: Int }}

fn to_value(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
    ])
}}

fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    Some(Item(name: name, qty: qty))
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("policy key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Print how the store opened, then `k1` to `k5`, or the error.
pub const SHOW_ALL: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
            show(io, rd, "k5")?
        }
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing, set the policy to `records` and `bytes` (`None`: the
/// default), and run `ops`; print "done" or the error.
pub fn writing(policy: Option<(i64, i64)>, ops: &str) -> String {
    let set = match policy {
        Some((records, bytes)) => format!("        st.snapshot_after({records}, {bytes})\n"),
        None => String::new(),
    };
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{set}{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

pub fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

pub fn puts(count: i64) -> String {
    (1..=count).map(|i| put(&format!("k{i}"), i)).collect()
}

/// The program on the interpreter alone, its check kept for the next run of
/// the same text in this test: a native build of each distinct program is
/// slow, so only the test that proves the backends agree uses
/// [`stdout_differential`].
pub fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree.
pub fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

pub fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_file("data/log", "")
}

pub fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

pub fn log_lines(host: &FakeHost) -> usize {
    host.file("data/log").map_or(0, |t| t.lines().count())
}

pub const FIVE: &str = "k1=1\nk2=2\nk3=3\nk4=4\nk5=5\n";

/// What the store holds after the first `n` puts of the crash program.
pub fn state_after(n: usize) -> String {
    (1..=5)
        .map(|i| {
            if i <= n {
                format!("k{i}={i}\n")
            } else {
                format!("k{i}=-\n")
            }
        })
        .collect()
}

pub fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// Five puts, a snapshot after every two records (so after the second and
/// the fourth put), each put acknowledged by a printed line.
pub fn crash_program() -> String {
    let ops: String = (1..=5)
        .map(|i| {
            format!(
                "{}        let _ = io.println(\"ack {i}\")\n",
                put(&format!("k{i}"), i)
            )
        })
        .collect();
    program(&writing(Some((2, 0)), &ops))
}

/// Recover from `fs`: open for writing, then read. What the read printed,
/// without the `opened` line, and that line.
pub fn recovered(fs: FakeHost) -> (String, String) {
    let mut host = fs;
    // The open and the read are one program: it is checked once.
    let both = run_interpreted(
        &mut host,
        &program(&format!("{}\n{SHOW_ALL}", writing(Some((2, 0)), ""))),
        &[],
    );
    assert_eq!(both.exit_code, 0, "{both:#?}");
    let (open, shown_text) = both.stdout.split_once('\n').expect("the open's line");
    assert_eq!(open, "done", "recovery open: {both:#?}");
    let (opened, rest) = shown_text.split_once('\n').expect("opened line");
    (rest.to_string(), opened.to_string())
}
