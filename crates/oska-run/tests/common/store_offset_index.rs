// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_offset_*` test files: the program they run, the
//! worlds they build and the memory limit of the on-demand tests.
#![allow(
    dead_code,
    reason = "only some tests of a binary use each helper, so the rest read as dead code"
)]
#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "test code: a panic or a failed expect is a failed assertion"
)]

use crate::common::{run_differential, run_interpreted, run_interpreted_with_limits};
use oska_run::{FakeHost, Limits, RunOutcome};

pub const KEY: &str = "Secret.new(\"offset key\".to_bytes())";

pub fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
use std.sha2
use std.store

struct Item {{ name: Untrusted<String>, qty: Int }}

pub fn to_value(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
    ])
}}

pub fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    Some(Item(name: name, qty: qty))
}}

pub fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

pub fn label_text(l: Option<store.Label>) -> String {{
    match l {{
        Some(label) => {{
            if label.is_trusted() {{ "trusted" }} else {{ "untrusted" }}
        }}
        None => "none"
    }}
}}

// Change line `at` (from 0) of the file `name`: the hash of the record, or
// its seal with the hash made to match (what a person without the key can
// do), or its place (it takes line `from`'s text). The line keeps its length.
pub fn tamper(read: DirRead, dir: DirWrite, name: String, at: Int, mode: String, from: Int) -> Result<(), IoError> {{
    let text = read.read_to_string(Path.new(name))?
    let lines = text.split("\n")
    var out: Untrusted<String> = ""
    var i = 0
    while i < lines.len() {{
        var line = lines.at(i)
        if i == at && lines.at(i).len() > 0 {{
            let parts = line.split_once(" ").unwrap_or([line, ""])
            let body = parts.at(1)
            if mode == "hash" {{
                let head = parts.at(0)
                let rest = head.slice(1, head.len())
                let first = if head.slice(0, 1) == "0" {{ "1" }} else {{ "0" }}
                line = "{{first}}{{rest}} {{body}}"
            }} else if mode == "seal" {{
                let halves = body.split_once(" ").unwrap_or([body, ""])
                let sealed = halves.at(1)
                let rest = sealed.slice(1, sealed.len())
                let first = if sealed.slice(0, 1) == "0" {{ "1" }} else {{ "0" }}
                let header = halves.at(0)
                let changed = "{{header}} {{first}}{{rest}}"
                let h = sha2.sha256(changed.to_bytes()).to_hex()
                line = "{{h}} {{changed}}"
            }} else if mode == "label" {{
                // The class in the header, changed to a name of the same length.
                let changed = body.replace("\"class\":\"public\"", "\"class\":\"Public\"")
                let h = sha2.sha256(changed.to_bytes()).to_hex()
                line = "{{h}} {{changed}}"
            }} else if mode == "move" {{
                line = lines.at(from)
            }}
        }}
        out = if i + 1 < lines.len() {{ "{{out}}{{line}}\n" }} else {{ "{{out}}{{line}}" }}
        i = i + 1
    }}
    dir.write(Path.new(name), out)
}}

pub fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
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
    let vcodec = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

pub fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// Run `body` on `host` with no limit, on the interpreter, its check kept
/// for the next run of the same text in the test.
pub fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too: a native build of each distinct program is
/// slow, so only the test of the two modes' agreement uses it.
pub fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Run `body` on `host` under `--max-memory=limit`, on the interpreter.
pub fn under_limit(host: &mut FakeHost, body: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_interpreted_with_limits(host, &program(body), &[], limits)
}

pub fn fine(out: &RunOutcome) -> &str {
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    &out.stdout
}

/// Write `puts` records of `size` bytes over `keys` keys, with no automatic
/// snapshot, then a snapshot when `snapshot`, then `after` more, without a
/// checkpoint.
pub fn writer(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> String {
    let snap = if snapshot {
        "let _ = st.snapshot()"
    } else {
        ""
    };
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        st.snapshot_after(0, 0)
        for i in 0..{puts} {{
            let k = i % {keys}
            let _ = st.put("k{{k}}", Item(name: "x".repeat({size}), qty: i))
        }}
        {snap}
        for i in 0..{after} {{
            let _ = st.put("tail{{i}}", Item(name: "t", qty: i))
        }}
        st.len()
    }})
    match r {{
        Ok(n) => io.println("done {{n}}")?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

pub fn world_with(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> FakeHost {
    let mut host = world().with_file("data/log", "");
    let said = stdout(&mut host, &writer(puts, keys, size, snapshot, after));
    assert!(said.starts_with("done "), "{said}");
    host
}

/// What a reader says of some keys: the opening, the live count, the
/// quantity and size of each value, the label of one, and a scan.
pub fn show(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            let how = rd.opened()
            let n = rd.len()
            io.println("opened: {{how}}, {{n}} records")?
            for name in ["k0", "k1", "k19", "k7", "tail0", "tail2", "nothing"] {{
                match rd.try_get(name) {{
                    Ok(Some(item)) => {{
                        let qty = item.qty
                        let size = item.name.byte_len()
                        io.println("{{name}}: qty {{qty}}, {{size}} bytes")?
                    }}
                    Ok(None) => io.println("{{name}}: -")?
                    Err(e) => {{
                        let code = e.code()
                        io.println("{{name}}: {{code}}")?
                    }}
                }}
            }}
            let l = label_text(rd.label("k1"))
            io.println("label k1: {{l}}")?
            match rd.scan(store.Query.all().int_ge(|i: Item| i.qty, 19), 1000) {{
                Ok(rows) => {{
                    let c = rows.len()
                    io.println("scan: {{c}} rows")?
                }}
                Err(e) => {{
                    let code = e.code()
                    io.println("scan: {{code}}")?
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

pub const READ_EAGER: &str = "store.read(read, key, codec)";
pub const READ_LARGE: &str = "store.read_large(read, key, codec)";

/// The limit of the memory tests (raised from 300,000 by #1098): far below the
/// live records (20 records of 8,000 bytes is 160,000: the eager read of them
/// needs more than the limit, which the first test checks), above a few chunks and
/// the index. Measured to 10,000 bytes, the first test needs more than 280,000
/// and at most 300,000 on the spec branch, and more than 300,000 and at most
/// 310,000 with hint files: the store's code is larger, and the program's
/// values are what the meter counts. The history merged from #1073 (versions,
/// revisions, subjects, keyring events) raised it again, to 420,000: a reader
/// that held the 160,000 of the live records besides would need over 460,000.
pub const LIMIT: u64 = 420_000;

/// The live records of the memory tests: 20 of 8,000 bytes is 160,000.
pub const LIVE: usize = 20;

/// The bytes of the value of each.
pub const SIZE: usize = 8000;
