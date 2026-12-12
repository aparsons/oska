// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_streaming_*` test files: the program they run,
//! the worlds they build (once for each file) and the memory limits.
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
use std::collections::BTreeMap;
use std::sync::Mutex;

/// The bytes of a chunk, `CHUNK` in `store.osk`.
pub const CHUNK: usize = 32768;

pub fn program(body: &str) -> String {
    format!(
        r#"use std.json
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

pub fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("store key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Write `puts` records of `size` bytes each over `keys` keys, with no
/// automatic snapshot, then take a snapshot when `snapshot` says so, then
/// write `after` more.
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

/// How the store opened, its live records, and the quantity and the size of
/// the text of a few keys.
pub const SHOW: &str = r#"    match store.read_large(read, key, codec) {
        Ok(rd) => {
            let how = rd.opened()
            let n = rd.len()
            io.println("opened: {how}, {n} records")?
            for name in ["k0", "k1", "k7", "tail0", "tail2", "nothing"] {
                match rd.get(name) {
                    Some(item) => {
                        let qty = item.qty
                        let size = item.name.byte_len()
                        io.println("{name}: qty {qty}, {size} bytes")?
                    }
                    None => io.println("{name}: -")?
                }
            }
        }
        Err(e) => {
            let code = e.code()
            let line = e.line()
            let message = e.message()
            io.println("{code} {line} {message}")?
        }
    }"#;

/// Run `body` on `host` with no limit, on the interpreter, its check kept for
/// the next run of the same text in the test.
pub fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too: a native build of each distinct program is
/// slow, so only the test of the chunks uses it.
pub fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Run `body` on `host` under `--max-memory=limit`, on the interpreter, the
/// one with the meter.
pub fn under_limit(host: &mut FakeHost, body: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_interpreted_with_limits(host, &program(body), &[], limits)
}

/// The store `writer` makes, built once for each set of arguments in the
/// file: the tests read it or copy what it wrote.
pub fn world(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> FakeHost {
    type Files = Vec<(&'static str, String)>;
    type Args = (usize, usize, usize, bool, usize);
    static BUILT: Mutex<BTreeMap<Args, Files>> = Mutex::new(BTreeMap::new());
    let at = (puts, keys, size, snapshot, after);
    let cached = BUILT.lock().expect("the cache").get(&at).cloned();
    let files = cached.unwrap_or_else(|| {
        let mut host = FakeHost::new().with_dir("data").with_file("data/log", "");
        let said = stdout(&mut host, &writer(puts, keys, size, snapshot, after));
        assert!(said.starts_with("done "), "{said}");
        let files: Files = ["data/log", "data/snapshot"]
            .into_iter()
            .filter_map(|name| host.file(name).map(|text| (name, text.to_string())))
            .collect();
        BUILT.lock().expect("the cache").insert(at, files.clone());
        files
    });
    let mut host = FakeHost::new().with_dir("data");
    for (name, text) in &files {
        host = host.with_file(name, text);
    }
    host
}

pub fn log_len(host: &FakeHost) -> usize {
    host.file("data/log").expect("a log").len()
}

/// The limit of the memory tests: the live records and a few chunks, about
/// half the smaller log.
pub const LIMIT: u64 = 350_000;

/// The snapshot test's: below the snapshot file's size, which the old open
/// held as text and again as lines.
pub const SNAPSHOT_LIMIT: u64 = 440_000;

pub fn opened_fine(out: &RunOutcome) -> &str {
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    &out.stdout
}
