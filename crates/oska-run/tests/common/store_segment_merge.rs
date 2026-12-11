// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_segment_merge` test files: the program they run, the worlds they build and the checks on files.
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
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

pub const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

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
    let trusted = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

pub fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in ["k1", "k2", "k3", "k4", "k5", "k6"] {{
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

pub fn read_large() -> String {
    show_all("store.read_large(read, key, codec)")
}

pub fn read_protected() -> String {
    show_all("store.read_protected(read, key, codec, cp)")
}

pub fn writing_with(codec: &str, ops: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, {codec}, |s: store.Store<Item>| {{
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

pub fn writing(ops: &str) -> String {
    writing_with("codec", ops)
}

pub fn writing_large(ops: &str) -> String {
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

pub fn delete(key: &str) -> String {
    format!("        let _ = st.delete(\"{key}\")\n")
}

pub const TINY: &str = "        st.segment_after(1)\n";
pub const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

/// Merge and print what the merge reports: its counts, then one line for
/// each block.
pub const MERGE: &str = r#"        match st.merge() {
            Ok(m) => {
                let s = m.segments
                let k = m.kept
                let d = m.dropped
                let _ = io.println("merged {s} {k} {d}")
                for b in m.blocks {
                    let f = b.first
                    let l = b.last
                    let t = if b.label.is_trusted() { "trusted" } else { "untrusted" }
                    let _ = io.println("block {f} {l} {t}")
                }
            }
            Err(e) => {
                let code = e.code()
                let _ = io.println("merge {code}")
            }
        }
"#;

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

/// Five records of format 1 in one `log` file: `k1` is 3 and `k3` is 4.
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

pub fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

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

pub fn without(host: &FakeHost, gone: &[&str]) -> FakeHost {
    let mut out = world();
    for dir in ["data", "cp"] {
        for (file, text) in host.files_under(dir) {
            if !gone
                .iter()
                .any(|g| format!("{dir}/{file}") == format!("data/{g}"))
            {
                out = out.with_file(&format!("{dir}/{file}"), &text);
            }
        }
    }
    out
}

pub fn without_lock(host: &FakeHost) -> BTreeMap<String, String> {
    let mut files = host.files_under("data");
    files.remove(".oska-lock");
    files
}

pub fn is_skip(line: &str) -> bool {
    line.contains("\"skip\":")
}

pub const FIRST_SEGMENT: &str = "log";
pub const SEG_6: &str = "log.000000000006";
pub const SEG_7: &str = "log.000000000007";
pub const SEG_8: &str = "log.000000000008";
pub const SEG_9: &str = "log.000000000009";
pub const SEG_10: &str = "log.000000000010";

/// The old store (`k1=3`, `k3=4`, five records), then with a segment limit of
/// one byte: `k4=10`, `k5=11`, `k4=12`, `k4=13`, `k2=14`. Each record after
/// the fifth is a segment of its own. Built once.
pub fn segmented() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{TINY}{}{}{}{}{}",
            put("k4", 10),
            put("k5", 11),
            put("k4", 12),
            put("k4", 13),
            put("k2", 14)
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

pub const SEGMENTED_STATE: &str = "k1=3\nk2=14\nk3=4\nk4=13\nk5=11\nk6=-\nlen 5\n";

/// `segmented()` after a merge, built once: the closed segments `log` and
/// `log.6` to `log.9` are one `log`, and the active one is `log.10`.
pub fn merged() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = segmented();
        let out = stdout(&mut host, &writing(MERGE));
        assert!(out.starts_with("merged 5 "), "{out}");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

/// The steps of a merge that the crashes of a sweep fell at, by name.
#[derive(Default)]
pub struct SweepSteps {
    pub tmp_written: bool,
    pub tmp_synced: bool,
    pub rename_not_durable: bool,
    pub rename_durable_unsynced: bool,
    pub dir_synced_after_rename: bool,
    pub removals: HashSet<String>,
    pub synced_after_removal: bool,
    pub removed_last: Option<String>,
}

impl SweepSteps {
    pub fn note(&mut self, crash: &oska_run::Crash) {
        let step = crash.last_step.clone().unwrap_or_default();
        if step.starts_with("append") && step.contains("merge.tmp") {
            self.tmp_written = true;
        }
        if step.starts_with("sync file") && step.contains("merge.tmp") {
            self.tmp_synced = true;
        }
        if step.starts_with("rename") && step.contains("merge.tmp") {
            if crash.unsynced_renames > 0 && crash.renames_kept == 0 {
                self.rename_not_durable = true;
            }
            if crash.unsynced_renames > 0 && crash.renames_kept == crash.unsynced_renames {
                self.rename_durable_unsynced = true;
            }
            self.removed_last = None;
        }
        if step.starts_with("sync dir") && self.removed_last.is_none() && self.tmp_synced {
            self.dir_synced_after_rename = true;
        }
        if step.starts_with("remove_file") && step.contains("log.0000") {
            self.removals.insert(step.clone());
            self.removed_last = Some(step);
        } else if step.starts_with("sync dir") && self.removed_last.is_some() {
            self.synced_after_removal = true;
        }
    }

    /// The sweep fell at a write of `merge.tmp`, at its sync, between the
    /// rename and the directory sync (with the rename lost and with it kept),
    /// after the directory sync, and after each removal of an input, with the
    /// directory sync after one.
    pub fn assert_named_steps(&self, removals: usize) {
        assert!(self.tmp_written, "no crash after writing merge.tmp");
        assert!(self.tmp_synced, "no crash after syncing merge.tmp");
        assert!(
            self.rename_not_durable,
            "no crash after the rename with it lost"
        );
        assert!(
            self.rename_durable_unsynced,
            "no crash after the rename with it kept"
        );
        assert!(
            self.dir_synced_after_rename,
            "no crash after the directory sync"
        );
        assert!(
            self.removals.len() >= removals,
            "crashes after removals: {:?}",
            self.removals
        );
        assert!(
            self.synced_after_removal,
            "no crash after a removal's directory sync"
        );
    }
}
