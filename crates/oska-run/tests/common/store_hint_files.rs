// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_hint_files` test files: the program they run, the worlds they build and the checks on files.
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

/// `main` with `io`, `read` and `dir` on `/data`, `key` and a codec for
/// `Item`; `body` runs inside it.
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
    match rd.try_get(key) {{
        Ok(Some(item)) => {{
            let n = item.qty
            let name = item.name
            io.println("{{key}}={{n}} {{name}}")?
        }}
        Ok(None) => io.println("{{key}}=-")?
        Err(e) => {{
            let code = e.code()
            io.println("{{key}}=ERR {{code}}")?
        }}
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

/// The keys every read prints.
pub const NAMES: &str =
    r#"["k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8", "k9", "customer-ledger-7"]"#;

/// What a read prints: each key's value or error, how many records are
/// live, and the keys in the order a scan gives them, or the error's code
/// and message.
pub fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in {NAMES} {{
                show(io, rd, name)?
            }}
            let n = rd.len()
            io.println("len {{n}}")?
            match rd.scan(store.Query.all(), 1000) {{
                Ok(rows) => {{
                    for row in rows {{
                        let k = row.key
                        io.println("row {{k}}")?
                    }}
                }}
                Err(e) => {{
                    let code = e.code()
                    io.println("scan {{code}}")?
                }}
            }}
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

pub fn read_large() -> String {
    show_all("store.read_large(read, key, codec)")
}

/// The same store read the old way, every value in memory: what a full
/// replay gives.
pub fn read_full() -> String {
    show_all("store.read(read, key, codec)")
}

pub fn read_large_protected() -> String {
    show_all("store.read_large_protected(read, key, codec, cp)")
}

/// Open a store made before checkpoints for writing, with reads on demand,
/// and run `ops`.
pub fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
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

/// As `writing`, with every value in memory (`open_unprotected`), which
/// reads every record and uses and makes no hint file.
pub fn writing_plain(ops: &str) -> String {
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
        r#"    let r = store.open_large(read, dir, key, codec, cp, |s: store.Store<Item>| {{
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

/// A record whose value names its key, so that a value in a hint file is
/// easy to find.
pub fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"SECRET-VALUE-{key}\", qty: {qty}))\n")
}

pub fn delete(key: &str) -> String {
    format!("        let _ = st.delete(\"{key}\")\n")
}

pub const NOTHING: &str = "";
pub const SNAPSHOT: &str = "        let _ = st.snapshot()\n";
pub const NO_POLICY: &str = "        st.snapshot_after(0, 0)\n";

pub fn limit(bytes: usize) -> String {
    format!("        st.segment_after({bytes})\n")
}

pub fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// A store made before checkpoints and before segments: five records of
/// format 1 in one `log` file. `k1` is 3 and `k3` is 4.
pub fn old_world() -> FakeHost {
    world().with_file("data/log", include_str!("../fixtures/store_v0_log/log"))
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

/// As `stdout`: the sweeps' name for it.
pub fn quick(host: &mut FakeHost, body: &str) -> String {
    stdout(host, body)
}

pub fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

pub fn from_files(files: &BTreeMap<String, String>) -> FakeHost {
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

pub fn without(host: &FakeHost, gone: impl Fn(&str) -> bool) -> FakeHost {
    let mut out = world();
    for (name, text) in host.files_under("data") {
        if !gone(&name) {
            out = out.with_file(&format!("data/{name}"), &text);
        }
    }
    out
}

pub fn replaced(host: &FakeHost, name: &str, text: &str) -> FakeHost {
    copy(host).with_file(&format!("data/{name}"), text)
}

pub fn hints(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("hint."))
        .collect()
}

pub fn segments(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("log"))
        .collect()
}

pub fn text(host: &FakeHost, name: &str) -> String {
    host.file(&format!("data/{name}"))
        .unwrap_or_else(|| panic!("data/{name} is missing"))
        .to_string()
}

/// A world with `text`'s character at byte `at` changed.
pub fn flipped(host: &FakeHost, name: &str, at: usize) -> FakeHost {
    let mut bytes = text(host, name).into_bytes();
    bytes[at] = if bytes[at] == b'0' { b'1' } else { b'0' };
    replaced(host, name, &String::from_utf8(bytes).expect("ascii"))
}

pub fn truncated(host: &FakeHost, name: &str, len: usize) -> FakeHost {
    let whole = text(host, name);
    replaced(host, name, &whole[..len.min(whole.len())])
}

/// The old store, then a session that closes a segment every few records,
/// puts and deletes, so that a segment holds records that a later one
/// overwrote or deleted. The writer notes the records of the segments it
/// closes, so most of the hint files come from it; the first opening after
/// it makes the rest (the file `log`, which the session found already
/// there). Built once.
pub fn multi() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{NO_POLICY}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}",
            limit(700),
            put("k4", 10),
            put("k5", 11),
            put("k4", 12),
            put("customer-ledger-7", 13),
            delete("k5"),
            put("k6", 14),
            put("k5", 15),
            put("k4", 16),
            put("k7", 17),
            put("k6", 18),
            put("k8", 19),
            delete("k7"),
            put("k4", 20),
            put("k9", 21),
            put("k7", 22),
            put("k8", 23),
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        // The next writer makes the hint of the file `log`.
        assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

/// What a full replay gives for `multi()`.
pub fn reference() -> String {
    static OUT: OnceLock<String> = OnceLock::new();
    OUT.get_or_init(|| {
        let mut host = multi();
        let out = stdout(&mut host, &read_full());
        assert!(out.contains("k4=20 SECRET-VALUE-k4"), "{out}");
        assert!(out.contains("customer-ledger-7=13"), "{out}");
        out
    })
    .clone()
}

pub fn lines(host: &FakeHost, name: &str) -> Vec<String> {
    text(host, name).lines().map(str::to_string).collect()
}

/// What a read of `host` through `read_large` prints, which must be the
/// reference whenever the hint is ignored.
pub fn through(host: &FakeHost) -> String {
    quick(&mut copy(host), &read_large())
}
