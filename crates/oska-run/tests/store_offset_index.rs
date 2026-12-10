// SPDX-License-Identifier: Apache-2.0
//! `std.store` reads its values on demand (#1096, spec #1045, ADR 0054): a
//! store opened with `open_large`, `open_large_unprotected`, `read_large` or
//! `read_large_protected` checks every record at open and keeps in memory
//! only where each live record is (its file, byte offset, length and
//! sequence number) and its label, then reads a value with a ranged read
//! when `get`, a scan, an index build or a snapshot needs it. These tests
//! show:
//!
//! - a store whose live records are over the interpreter's memory limit
//!   opens and serves reads under it, where the same store opened as before
//!   does not fit (`--max-memory`, as `store_streaming_replay.rs` does);
//! - what it gives is what the in-memory mode gives, for gets, scans, both
//!   kinds of index, pages, snapshots, segments, deletes and reopening;
//! - a value read on demand is checked by its hash, its sequence number,
//!   its seal and its label as a replayed one is: a byte flipped in the log
//!   after open is a typed error, never a value, whether it is the hash, the
//!   seal (with the hash made to match) or a record put in another's place;
//! - a snapshot line is checked the same way, and the labels of the records
//!   come from the index.
//!
//! Slow and crash-prone cases are built without a checkpoint
//! (`open_unprotected`, as `store_hardening.rs` does); the protected tests
//! are the ones that need one. A crash cannot be different: nothing on disk
//! changed, only what the process keeps. The programs that have no limit run
//! natively too (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::assert_refused;
use common::{run_differential, run_interpreted, run_interpreted_with_limits};
use oska_run::{FakeHost, Limits, RunOutcome};

const KEY: &str = "Secret.new(\"offset key\".to_bytes())";

fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
use std.sha2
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

fn label_text(l: Option<store.Label>) -> String {{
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
fn tamper(read: DirRead, dir: DirWrite, name: String, at: Int, mode: String, from: Int) -> Result<(), IoError> {{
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
    let vcodec = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// Run `body` on `host` with no limit, on the interpreter, its check kept
/// for the next run of the same text in the test.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too: a native build of each distinct program is
/// slow, so only the test of the two modes' agreement uses it.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Run `body` on `host` under `--max-memory=limit`, on the interpreter.
fn under_limit(host: &mut FakeHost, body: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_interpreted_with_limits(host, &program(body), &[], limits)
}

fn fine(out: &RunOutcome) -> &str {
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    &out.stdout
}

/// Write `puts` records of `size` bytes over `keys` keys, with no automatic
/// snapshot, then a snapshot when `snapshot`, then `after` more, without a
/// checkpoint.
fn writer(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> String {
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

fn world_with(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> FakeHost {
    let mut host = world().with_file("data/log", "");
    let said = stdout(&mut host, &writer(puts, keys, size, snapshot, after));
    assert!(said.starts_with("done "), "{said}");
    host
}

/// What a reader says of some keys: the opening, the live count, the
/// quantity and size of each value, the label of one, and a scan.
fn show(open: &str) -> String {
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

const READ_EAGER: &str = "store.read(read, key, codec)";
const READ_LARGE: &str = "store.read_large(read, key, codec)";

/// The limit of the memory tests (raised from 300,000 by #1098): far below the
/// live records (20 records of 8,000 bytes is 160,000: the eager read of them
/// needs more than the limit, which the first test checks), above a few chunks and
/// the index. Measured to 10,000 bytes, the first test needs more than 280,000
/// and at most 300,000 on the spec branch, and more than 300,000 and at most
/// 310,000 with hint files: the store's code is larger, and the program's
/// values are what the meter counts. The history merged from #1073 (versions,
/// revisions, subjects, keyring events) raised it again, to 420,000: a reader
/// that held the 160,000 of the live records besides would need over 460,000.
const LIMIT: u64 = 420_000;

/// The live records of the memory tests: 20 of 8,000 bytes is 160,000.
const LIVE: usize = 20;

/// The bytes of the value of each.
const SIZE: usize = 8000;

#[test]
fn a_store_larger_than_the_memory_limit_opens_and_serves_reads() {
    // 20 live records of 8,000 bytes each, over 320,000 bytes of log.
    let mut host = world_with(LIVE, LIVE, SIZE, false, 2);
    let log = host.file("data/log").expect("a log").len();
    assert!(log > LIVE * 2 * SIZE, "{log}");
    // Opened as before, the live records do not fit.
    let eager = under_limit(&mut host, &show(READ_EAGER), LIMIT);
    assert!(
        eager.panic.is_some() || eager.exit_code != 0,
        "the live records fit the limit, so the test shows nothing: {eager:#?}"
    );
    // Opened on demand, the same store opens and reads under the same limit.
    let out = under_limit(&mut host, &show(READ_LARGE), LIMIT);
    let said = fine(&out);
    assert!(said.starts_with("opened: log, 22 records\n"), "{said}");
    assert!(said.contains("k0: qty 0, 8000 bytes\n"), "{said}");
    assert!(said.contains("k19: qty 19, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.contains("tail2: -\n"), "{said}");
    assert!(said.contains("nothing: -\n"), "{said}");
    assert!(said.contains("label k1: untrusted\n"), "{said}");
    // The scan read each of the 22 records, one at a time, and kept the one it matched.
    assert!(said.ends_with("scan: 1 rows\n"), "{said}");
}

#[test]
fn a_snapshot_larger_than_the_limit_opens_on_demand_and_a_record_is_read_from_its_line() {
    let mut host = world_with(LIVE, LIVE, SIZE, true, 2);
    let file = host.file("data/snapshot").expect("a snapshot").len();
    assert!(file > LIVE * 2 * SIZE, "{file}");
    let out = under_limit(&mut host, &show(READ_LARGE), LIMIT);
    let said = fine(&out);
    assert!(said.starts_with("opened: snapshot, 22 records\n"), "{said}");
    assert!(said.contains("k19: qty 19, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.ends_with("scan: 1 rows\n"), "{said}");
}

#[test]
fn a_writer_opened_on_demand_puts_deletes_snapshots_and_rolls_segments() {
    // A snapshot reads each record and writes it, a put replaces one, and a
    // small segment size rolls the log as it goes. (A put costs many times
    // the size of its value in the interpreter's meter, so this test runs
    // with no limit; the limit is shown by the read tests.)
    let mut host = world_with(30, 30, 2000, false, 0);
    let body = r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.segment_after(20000)
        st.snapshot_after(0, 0)
        for i in 0..10 {
            let _ = st.put("k{i}", Item(name: "y".repeat(2000), qty: 100 + i))
        }
        let _ = st.delete("k20")
        match st.snapshot() {
            Ok(_) => {}
            Err(e) => {
                let c = e.code()
                return "snapshot {c}"
            }
        }
        let _ = st.put("k5", Item(name: "z".repeat(2000), qty: 555))
        let _ = st.put("late", Item(name: "late", qty: 1))
        match st.try_get("k5") {
            Ok(Some(item)) => {
                let q = item.qty
                let n = st.len()
                "k5 {q}, {n} records"
            }
            _ => "k5 missing"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, body), "k5 555, 30 records\n");
    // The files are the ones the in-memory mode would have written: read
    // back as before, every value is there.
    let said = stdout(&mut host, &show(READ_EAGER));
    assert!(said.starts_with("opened: snapshot, 30 records\n"), "{said}");
    assert!(said.contains("k1: qty 101, 2000 bytes\n"), "{said}");
    assert!(said.contains("k19: qty 19, 2000 bytes\n"), "{said}");
    assert!(said.contains("k7: qty 107, 2000 bytes\n"), "{said}");
}

/// A program that does one thing to a store in both modes, and prints what
/// it saw, so that the two outputs can be compared.
fn behaviour(open: &str) -> String {
    format!(
        r#"    let r = store.{open}(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        st.snapshot_after(7, 0)
        st.segment_after(900)
        st.index_text("name", |i: Item| i.name)
        st.index_int("qty", |i: Item| i.qty)
        st.index_ordered_int("by_qty", |i: Item| i.qty)
        var seen = ""
        for i in 0..30 {{
            let a = i % 12
            let b = i % 5
            let _ = st.put("k{{a}}", Item(name: "n{{b}}", qty: i * 3 % 17))
            if i % 9 == 4 {{
                let d = i % 7
                let _ = st.delete("k{{d}}")
            }}
        }}
        let n = st.len()
        seen = "{{seen}}len {{n}}\n"
        for name in ["k0", "k3", "k11", "k12"] {{
            let v = match st.get(name) {{
                Some(item) => {{
                    let q = item.qty
                    "{{q}}"
                }}
                None => "-"
            }}
            let l = label_text(st.label(name))
            seen = "{{seen}}{{name}}={{v}} {{l}}\n"
        }}
        match st.scan_text("name", "n3", store.Query.all(), 100) {{
            Ok(rows) => {{
                for row in rows {{
                    let q = row.value.qty
                    seen = "{{seen}}text {{row.key}} {{q}}\n"
                }}
            }}
            Err(e) => {{
                let c = e.code()
                seen = "{{seen}}text {{c}}\n"
            }}
        }}
        match st.scan_int("qty", 6, store.Query.all(), 100) {{
            Ok(rows) => {{
                let c = rows.len()
                seen = "{{seen}}int {{c}}\n"
            }}
            Err(e) => {{
                let c = e.code()
                seen = "{{seen}}int {{c}}\n"
            }}
        }}
        match st.scan_range_int("by_qty", 3, 9, store.Query.all(), 100) {{
            Ok(rows) => {{
                for row in rows {{
                    let q = row.value.qty
                    seen = "{{seen}}range {{row.key}} {{q}}\n"
                }}
            }}
            Err(e) => {{
                let c = e.code()
                seen = "{{seen}}range {{c}}\n"
            }}
        }}
        match st.scan_ordered("by_qty", store.Query.all(), 100, 4, true, None) {{
            Ok(page) => {{
                for row in page.rows {{
                    let q = row.value.qty
                    seen = "{{seen}}page {{row.key}} {{q}}\n"
                }}
            }}
            Err(e) => {{
                let c = e.code()
                seen = "{{seen}}page {{c}}\n"
            }}
        }}
        match st.scan_page(store.Query.all().order_by_int(|i: Item| i.qty, false), 100, 5, None) {{
            Ok(page) => {{
                for row in page.rows {{
                    let q = row.value.qty
                    seen = "{{seen}}sorted {{row.key}} {{q}}\n"
                }}
            }}
            Err(e) => {{
                let c = e.code()
                seen = "{{seen}}sorted {{c}}\n"
            }}
        }}
        seen
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

#[test]
fn reading_on_demand_gives_what_the_in_memory_mode_gives() {
    let mut a = world().with_file("data/log", "");
    let mut b = world().with_file("data/log", "");
    let eager = stdout_differential(&mut a, &behaviour("open_unprotected"));
    let large = stdout_differential(&mut b, &behaviour("open_large_unprotected"));
    assert!(eager.starts_with("len "), "{eager}");
    assert!(eager.contains("range k"), "{eager}");
    assert_eq!(eager, large);
    // The files are the same bytes, and each mode reads the other's.
    for name in ["log", "snapshot"] {
        assert_eq!(
            a.file(&format!("data/{name}")),
            b.file(&format!("data/{name}")),
            "{name}"
        );
    }
    let again_eager = stdout(&mut a, &show(READ_EAGER));
    let again_large = stdout(&mut a, &show(READ_LARGE));
    let from_large = stdout(&mut b, &show(READ_EAGER));
    assert_eq!(again_eager, again_large);
    assert_eq!(again_eager, from_large);
}

#[test]
fn a_protected_store_opens_on_demand_writes_and_reopens_with_its_checkpoint() {
    let mut host = world();
    let write = r#"    let r = store.open_large(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        st.snapshot_after(4, 0)
        st.segment_after(500)
        for i in 0..11 {
            let m = i % 6
            let _ = st.put("k{m}", Item(name: "v{i}", qty: i))
        }
        let _ = st.delete("k2")
        st.len()
    })
    match r {
        Ok(n) => io.println("len {n}")?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, write), "len 5\n");
    let read = r#"    match store.read_large_protected(read, key, codec, cp) {
        Ok(rd) => {
            let n = rd.len()
            io.println("len {n}")?
            for name in ["k0", "k2", "k5"] {
                match rd.try_get(name) {
                    Ok(Some(item)) => {
                        let q = item.qty
                        io.println("{name}={q}")?
                    }
                    Ok(None) => io.println("{name}=-")?
                    Err(e) => {
                        let c = e.code()
                        io.println("{name} {c}")?
                    }
                }
            }
        }
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, read), "len 5\nk0=6\nk2=-\nk5=5\n");
    // The in-memory reader says the same, and the checkpoint still guards
    // the store: an older copy of the log is refused on demand as well.
    let eager = read.replace("read_large_protected", "read_protected");
    assert_eq!(stdout(&mut host, &eager), "len 5\nk0=6\nk2=-\nk5=5\n");
    let mut again = FakeHost::from_world(host.world());
    let reopen = r#"    let r = store.open_large(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("k0", Item(name: "w", qty: 99))
        st.len()
    })
    match r {
        Ok(n) => io.println("len {n}")?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut again, reopen), "len 5\n");
}

// ---- a value read on demand is checked as a replayed one is --------------------------

/// Write three records (`k0`, `k1`, `k2`, one line each, all the same
/// length) and, in one program, open on demand, change line `at` of `file`
/// by `mode`, and read each key, printing what each read said.
fn tampered(
    host: &mut FakeHost,
    open: &str,
    file: &str,
    at: usize,
    mode: &str,
    from: usize,
) -> String {
    let body = format!(
        r#"    let r = {open}
    match r {{
        Ok(rd) => {{
            tamper(read, dir, "{file}", {at}, "{mode}", {from})?
            for name in ["k0", "k1", "k2"] {{
                match rd.try_get(name) {{
                    Ok(Some(item)) => {{
                        let q = item.qty
                        io.println("{{name}}: {{q}}")?
                    }}
                    Ok(None) => io.println("{{name}}: -")?
                    Err(e) => {{
                        let c = e.code()
                        let m = e.message()
                        io.println("{{name}}: {{c}} {{m}}")?
                    }}
                }}
            }}
            let g = match rd.get("k1") {{
                Some(_) => "a value"
                None => "none"
            }}
            io.println("get k1: {{g}}")?
            match rd.scan(store.Query.all(), 100) {{
                Ok(rows) => {{
                    let c = rows.len()
                    io.println("scan: {{c}} rows")?
                }}
                Err(e) => {{
                    let c = e.code()
                    io.println("scan: {{c}}")?
                }}
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#
    );
    stdout(host, &body)
}

fn three() -> FakeHost {
    let mut host = world().with_file("data/log", "");
    let body = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.snapshot_after(0, 0)
        for i in 0..3 {
            let _ = st.put("k{i}", Item(name: "same", qty: i + 1))
        }
        st.len()
    })
    match r {
        Ok(n) => io.println("done {n}")?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, body), "done 3\n");
    host
}

const READER: &str = "store.read_large(read, key, codec)";

#[test]
fn a_flipped_hash_in_the_log_after_open_is_refused_on_that_read_only() {
    let mut host = three();
    let out = tampered(&mut host, READER, "log", 1, "hash", 0);
    assert!(out.contains("k0: 1\n"), "{out}");
    assert!(out.contains("k1: S0002 "), "{out}");
    assert!(out.contains("hash does not match"), "{out}");
    assert!(out.contains("k2: 3\n"), "{out}");
    // `get` has no error to give, so it gives nothing, never the value.
    assert!(out.contains("get k1: none\n"), "{out}");
    // A scan reads every record and so says it.
    assert!(out.contains("scan: S0002\n"), "{out}");
}

#[test]
fn a_changed_seal_with_the_hash_made_to_match_is_refused_by_its_tag() {
    let mut host = three();
    let out = tampered(&mut host, READER, "log", 2, "seal", 0);
    assert!(out.contains("k1: 2\n"), "{out}");
    assert!(out.contains("k2: S0003 "), "{out}");
    assert!(out.contains("scan: S0003\n"), "{out}");
}

#[test]
fn a_record_put_in_another_records_place_is_refused_by_its_sequence_number() {
    let mut host = three();
    // Line 2 (record 3, key k2) now holds line 0's record: a valid line,
    // sealed and hashed, of record 1.
    let out = tampered(&mut host, READER, "log", 2, "move", 0);
    assert!(out.contains("k2: S0002 "), "{out}");
    assert!(out.contains("sequence number"), "{out}");
    assert!(out.contains("k0: 1\n"), "{out}");
}

#[test]
fn a_log_cut_short_after_open_is_an_io_error_and_never_a_value() {
    let mut host = three();
    let body = r#"    match store.read_large(read, key, codec) {
        Ok(rd) => {
            dir.write(Path.new("log"), "")?
            match rd.try_get("k1") {
                Ok(_) => io.println("a value")?
                Err(e) => {
                    let c = e.code()
                    io.println(c)?
                }
            }
        }
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, body), "S0001\n");
}

#[test]
fn a_flip_in_a_closed_segment_and_in_a_snapshot_line_is_refused_too() {
    // Segments: one record to a segment, so `k0` is in `log` and the others
    // in `log.<seq>`.
    let mut host = world().with_file("data/log", "");
    let body = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.snapshot_after(0, 0)
        st.segment_after(1)
        for i in 0..3 {
            let _ = st.put("k{i}", Item(name: "same", qty: i + 1))
        }
        st.len()
    })
    match r {
        Ok(n) => io.println("done {n}")?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, body), "done 3\n");
    let out = tampered(&mut host, READER, "log.000000000002", 0, "seal", 0);
    assert!(out.contains("k0: 1\n"), "{out}");
    assert!(out.contains("k1: S0003 "), "{out}");
    assert!(out.contains("k2: 3\n"), "{out}");

    // A snapshot: line 3 of the file (index 2) is the second record.
    let mut host = three();
    let mut other = three();
    let snap = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        match st.snapshot() {
            Ok(_) => "snapshot"
            Err(e) => e.message()
        }
    })
    match r {
        Ok(t) => io.println(t)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, snap), "snapshot\n");
    let out = tampered(&mut host, READER, "snapshot", 2, "seal", 0);
    assert!(out.contains("k0: 1\n"), "{out}");
    assert!(out.contains("k1: S0032 "), "{out}");
    assert!(out.contains("k2: 3\n"), "{out}");
    assert_eq!(stdout(&mut other, snap), "snapshot\n");
    let out = tampered(&mut other, READER, "snapshot", 3, "move", 1);
    assert!(out.contains("k2: S0032 "), "{out}");
    assert!(out.contains("k0: 1\n"), "{out}");
}

#[test]
fn a_writer_refuses_a_put_when_the_record_an_index_needs_does_not_read() {
    let mut host = three();
    let body = r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.index_int("qty", |i: Item| i.qty)
        let _ = tamper(read, dir, "log", 1, "seal", 0)
        let n = st.len()
        // The old k1 is needed to update the index and does not read: the
        // write is refused and nothing is appended.
        match st.put("k1", Item(name: "new", qty: 50)) {
            Ok(_) => "put ok"
            Err(e) => {
                let c = e.code()
                "put {c}, {n} records"
            }
        }
    })
    match r {
        Ok(t) => io.println(t)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, body), "put S0003, 3 records\n");
    let log = host.file("data/log").expect("a log").lines().count();
    assert_eq!(log, 3, "nothing was appended");
}

#[test]
fn an_index_declared_over_a_record_that_does_not_read_is_not_built_and_says_why() {
    let mut host = three();
    let body = r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = tamper(read, dir, "log", 1, "seal", 0)
        st.index_int("qty", |i: Item| i.qty)
        st.index_ordered_int("by_qty", |i: Item| i.qty)
        let a = match st.scan_int("qty", 1, store.Query.all(), 10) {
            Ok(_) => "rows"
            Err(e) => e.code()
        }
        let b = match st.scan_range_int("by_qty", 0, 9, store.Query.all(), 10) {
            Ok(_) => "rows"
            Err(e) => e.code()
        }
        "{a} {b}"
    })
    match r {
        Ok(t) => io.println(t)?
        Err(e) => io.println(e.message())?
    }"#;
    // The index is not built over a record that does not read, and a scan
    // through it says that, not that the index is missing.
    assert_eq!(stdout(&mut host, body), "S0003 S0003\n");
}

// ---- labels --------------------------------------------------------------------------

#[test]
fn the_labels_of_records_read_on_demand_are_the_labels_they_were_written_with() {
    let mut host = world().with_file("data/log", "");
    let write = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "u", qty: 1))
        st.len()
    })
    match r {
        Ok(_) => io.println("a")?
        Err(e) => io.println(e.message())?
    }
    let r2 = store.open_unprotected(read, dir, key, vcodec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("b", Item(name: "t", qty: 2))
        let _ = st.snapshot()
        let _ = st.put("c", Item(name: "t", qty: 3))
        st.len()
    })
    match r2 {
        Ok(_) => io.println("b")?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, write), "a\nb\n");
    let show = r#"    match store.read_large(read, key, codec) {
        Ok(rd) => {
            match rd.scan(store.Query.all(), 10) {
                Ok(rows) => {
                    for row in rows {
                        let l = label_text(Some(row.label))
                        let q = row.value.qty
                        io.println("{row.key} {q} {l}")?
                    }
                }
                Err(e) => io.println(e.message())?
            }
            let x = label_text(rd.label("a"))
            let y = label_text(rd.label("b"))
            io.println("{x} {y}")?
        }
        Err(e) => io.println(e.message())?
    }"#;
    let said = stdout(&mut host, show);
    assert_eq!(
        said,
        "a 1 untrusted\nb 2 trusted\nc 3 trusted\nuntrusted trusted\n"
    );
    // The in-memory reader says the same.
    let eager = show.replace("read_large", "read");
    assert_eq!(stdout(&mut host, &eager), said);
}

#[test]
fn a_label_changed_in_the_log_after_open_is_refused_by_the_seal_not_believed() {
    // The label is in the authenticated header: a person without the key who
    // edits it (and makes the hash match) breaks the seal, so the read is
    // refused (`S0003`). The read also compares the label with the one
    // indexed at open, so a label the seal accepted but the index did not
    // know would be refused too.
    let mut host = three();
    let out = tampered(&mut host, READER, "log", 1, "label", 0);
    assert!(out.contains("k0: 1\n"), "{out}");
    assert!(out.contains("k1: S0003 "), "{out}");
    assert!(out.contains("k2: 3\n"), "{out}");
}

/// A text as the body of an Oska string literal.
fn literal(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace('\n', "\\n")
}

fn put_one(host: &mut FakeHost, key: &str, qty: i64) {
    let body = format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        st.snapshot_after(0, 0)
        let _ = st.put("{key}", Item(name: "same", qty: {qty}))
        st.len()
    }})
    match r {{
        Ok(n) => io.println("done {{n}}")?
        Err(e) => io.println(e.message())?
    }}"#
    );
    assert!(stdout(host, &body).starts_with("done "));
}

#[test]
fn a_valid_sealed_line_from_a_fork_of_the_history_is_refused_by_its_hash() {
    // Two histories share records 1 and 2 and then differ in record 3: the
    // same key, the same label and the same sequence number, a different
    // value, each validly sealed and chained. A reader opened on one must
    // not accept the other's line, which only the line's hash tells apart.
    let mut base = world().with_file("data/log", "");
    put_one(&mut base, "k0", 1);
    put_one(&mut base, "k1", 2);
    let mut x = FakeHost::from_world(base.world());
    let mut y = FakeHost::from_world(base.world());
    put_one(&mut x, "k2", 7);
    put_one(&mut y, "k2", 9);
    let log_x = x.file("data/log").expect("a log");
    let log_y = y.file("data/log").expect("a log");
    let lines_x: Vec<&str> = log_x.lines().collect();
    let lines_y: Vec<&str> = log_y.lines().collect();
    assert_eq!(lines_x[..2], lines_y[..2]);
    assert_ne!(lines_x[2], lines_y[2]);
    assert_eq!(lines_x[2].len(), lines_y[2].len());
    let forged = format!("{}\n{}\n{}\n", lines_x[0], lines_x[1], lines_y[2]);
    let body = format!(
        r#"    match store.read_large(read, key, codec) {{
        Ok(rd) => {{
            dir.write(Path.new("log"), "{}")?
            for name in ["k0", "k1", "k2"] {{
                match rd.try_get(name) {{
                    Ok(Some(item)) => {{
                        let q = item.qty
                        io.println("{{name}}: {{q}}")?
                    }}
                    Ok(None) => io.println("{{name}}: -")?
                    Err(e) => {{
                        let c = e.code()
                        let m = e.message()
                        io.println("{{name}}: {{c}} {{m}}")?
                    }}
                }}
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#,
        literal(&forged)
    );
    let out = stdout(&mut x, &body);
    assert!(out.contains("k0: 1\n"), "{out}");
    assert!(out.contains("k1: 2\n"), "{out}");
    assert!(out.contains("k2: S0002 "), "{out}");
    assert!(out.contains("not the one the open checked"), "{out}");
    // The forged log is a valid store of the other history: opened afresh
    // it reads, so the refusal above is the index's and not the line's.
    let said = stdout(&mut x, &show(READ_LARGE));
    assert!(said.starts_with("opened: log, 3 records\n"), "{said}");
}

#[test]
fn a_reader_must_be_declared_cap_to_be_held_in_a_plain_struct() {
    // `Reader` is a `cap struct` now: it may hold the directory capability.
    let src = "use std.json\nuse std.store\n\nstruct Item { qty: Int }\n\n\
               struct Holder { r: store.Reader<Item> }\n\n\
               fn main(io: Stdout) -> Result<(), IoError> {\n    Ok(())\n}\n";
    assert_refused(src, "E0210");
}
