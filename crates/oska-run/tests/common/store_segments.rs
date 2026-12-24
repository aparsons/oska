// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_segments` test files: the program they run, the worlds they build and the checks on files.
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
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

/// `main` with `io`, `read` and `dir` on `/data`, `key` and an untrusted
/// codec for `Item`; `body` runs inside it.
pub fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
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
    let key = {KEY}
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// What a read prints: how the store opened is not shown, only the keys
/// `k1` to `k5` and the live count, or the error's code and message.
pub fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in ["k1", "k2", "k3", "k4", "k5"] {{
                show(io, rd, name)?
            }}
            let n = rd.len()
            io.println("len {{n}}")?
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

pub fn read_old() -> String {
    show_all("store.read(read, key, codec)")
}

pub fn read_protected() -> String {
    show_all("store.read_protected(read, key, codec, cp)")
}

/// Open a store made before checkpoints for writing and run `ops`.
pub fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

/// `ops` for a protected store, which a new store needs.
pub fn writing_protected(ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

pub fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

/// Close the active segment before every record after the first.
pub const TINY: &str = "        st.segment_after(1)\n";
pub const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

pub const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("{code}")?
        }
    }"#;

pub const VERIFY: &str = r#"    match store.verify(read, key) {
        Ok(r) => {
            let code = r.code
            if r.ok {
                io.println("verify ok")?
            } else {
                io.println("verify {code}")?
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("verify {code}")?
        }
    }"#;

pub fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// A store made before checkpoints and before segments: five records of
/// format 1 in one `log` file. `k1` is 3 and `k3` is 4.
pub fn old_world() -> FakeHost {
    world().with_file("data/log", include_str!("../fixtures/store_v0_log/log"))
}

pub const OLD_STATE: &str = "k1=3\nk2=-\nk3=4\nk4=-\nk5=-\nlen 2\n";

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

pub fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

/// The names of the log's files in the store's directory.
pub fn segments(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("log"))
        .collect()
}

pub fn lines(host: &FakeHost, name: &str) -> Vec<String> {
    host.file(&format!("data/{name}"))
        .unwrap_or_else(|| panic!("data/{name} is missing"))
        .lines()
        .map(str::to_string)
        .collect()
}

pub const FIRST_SEGMENT: &str = "log";
pub const SEG_6: &str = "log.000000000006";
pub const SEG_7: &str = "log.000000000007";
pub const SEG_8: &str = "log.000000000008";

/// The old store, then three puts with a segment limit of one byte: each
/// record after the first goes to a new segment. The world is built once.
pub fn segmented() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!("{TINY}{}{}{}", put("k4", 10), put("k5", 11), put("k4", 12));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

pub const SEGMENTED_STATE: &str = "k1=3\nk2=-\nk3=4\nk4=12\nk5=11\nlen 4\n";

pub fn replaced(host: &FakeHost, name: &str, text: &str) -> FakeHost {
    copy(host).with_file(&format!("data/{name}"), text)
}

pub fn without(host: &FakeHost, name: &str) -> FakeHost {
    let mut out = world();
    for (file, text) in host.files_under("data") {
        if file != name {
            out = out.with_file(&format!("data/{file}"), &text);
        }
    }
    out
}

pub fn assert_chain_error(out: &str, what: &str) {
    assert!(
        out.starts_with("S0002 store: corrupt log: line "),
        "{what}: {out}"
    );
}
