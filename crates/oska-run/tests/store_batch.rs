// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s batch (#1082, spec #1044, ADR 0053): several writes as one
//! record, one append and one sync, all or nothing. The programs are Oska
//! programs. The first test also runs natively on Linux and must print the
//! same (`common/mod.rs`); the crash and failure sweeps run on the interpreter
//! over `oska_run::CrashHost` (`formal/tla/store-log.md`, `NoHalfBatch`). The
//! sweeps use an unprotected store, because a protected one signs with
//! Ed25519, which is slow in the interpreter.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Host, Tears};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The record type and its codec, and `main` with `io`, `read` and `dir`
/// on `/data`; `body` runs inside it.
fn program(body: &str) -> String {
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

fn item(n: Int) -> Item {{
    Item(name: "i", qty: n)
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
    let key = Secret.new("store key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Print every key `k1` to `k5`, or the error.
const SHOW_ALL: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
            show(io, rd, "k5")?
        }
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing and run `ops`, then print "done" or the error.
fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// A log written before ADR 0053 (no `format` in the headers; a new store
/// needs a checkpoint capability, and a protected store signs with Ed25519,
/// which is slow in the interpreter): `put a`, `put b`, `delete a`, under the
/// key "store key".
const OLD_LOG: [&str; 3] = [
    r#"68c1e4f98f068b9abb7d8b66d6360bc8a6bd6ef6f55f6e3a826f32df5d6529c9 {"seq":1,"prev":"0000000000000000000000000000000000000000000000000000000000000000","class":"public","trust":"untrusted"} eb44a2de5138a594200213e6363320e33d690589fa2ed539ae3e37026e16b524b3db8d47110652e8cfe84b42011e7310ec40675bd904296b92267490096b552c28994f8655f5560495da010c32d306"#,
    r#"7133330b446b635e6b97ddfdff67793e20f4793fde09335c95a611c8c1f5d38d {"seq":2,"prev":"68c1e4f98f068b9abb7d8b66d6360bc8a6bd6ef6f55f6e3a826f32df5d6529c9","class":"public","trust":"untrusted"} 72ad7880ba12e6f7bf608a5405659fe2829be4f060ff77b67f35c38db021183eeb34307f7b76e76faa0c7f002166d63ee609740e8d578f8e2210179aec5d8eaeaa3d0af0d6436fe695d45b34b1ae10"#,
    r#"542d8c314bc6ad6f183882baaf48040a4d7f8f0de774bc5452e9876d82e8e283 {"seq":3,"prev":"7133330b446b635e6b97ddfdff67793e20f4793fde09335c95a611c8c1f5d38d","class":"public","trust":"untrusted"} 74e7fd93ac0bc753235bb753f81cf6021a432374d6e7c15a9785fa54dda04a8809eed9165124e0600d4f2c7ed6a424d6f428df9a10"#,
];

/// How many records the base store holds: the three of `OLD_LOG` and a
/// `delete b` that leaves it with no live record.
const BASE: usize = 4;

/// An unprotected store with no live record and `BASE` records in its log:
/// built once for the whole test file, each test copies its files.
fn world() -> FakeHost {
    static LOG: OnceLock<String> = OnceLock::new();
    let log = LOG.get_or_init(|| {
        let mut host = FakeHost::new()
            .with_dir("data")
            .with_file("data/log", &format!("{}\n", OLD_LOG.join("\n")));
        let out = run(
            &program(&writing("        let _ = st.delete(\"b\")\n")),
            &mut host,
            &["prog.osk".to_string()],
        );
        assert_eq!(out.stdout, "done\n", "{out:#?}");
        host.file("data/log").expect("the log").to_string()
    });
    FakeHost::new().with_dir("data").with_file("data/log", log)
}

fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

/// The program on the interpreter alone: a native build of each distinct
/// program is slow, so only the first test below also builds natively.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn log_lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// How many times the log file was synced so far.
fn log_syncs(host: &FakeHost) -> usize {
    host.syncs()
        .iter()
        // A path shows with the host's separator, a backslash on Windows.
        .filter(|s| s.starts_with("file ") && s.replace('\\', "/").ends_with("data/log"))
        .count()
}

/// A batch of puts and a delete, as the body of a `writing` program.
const BATCH: &str = r#"        let r = st.batch([
            store.Write.put("k1", item(1)),
            store.Write.put("k2", item(2)),
            store.Write.put("k3", item(3)),
            store.Write.delete("k1"),
            store.Write.put("k2", item(20)),
        ])
        if r.is_err() {
            return "batch failed"
        }"#;

#[test]
fn a_batch_applies_in_order_and_survives_a_restart() {
    let mut host = world();
    assert_eq!(stdout_differential(&mut host, &writing(BATCH)), "done\n");
    let shown = "k1=-\nk2=20\nk3=3\nk4=-\nk5=-\n";
    assert_eq!(stdout(&mut host, SHOW_ALL), shown);
    // One record, in format 3, whatever its size.
    let log = log_lines(&host);
    assert_eq!(log.len(), BASE + 1, "{log:#?}");
    assert!(log[BASE].contains(r#""format":3"#), "{}", log[BASE]);
    // A later write chains onto it, and the writer sees the batch.
    let more = "        let n = st.len()\n        let _ = st.put(\"k4\", item(n))\n";
    assert_eq!(stdout(&mut host, &writing(more)), "done\n");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "k1=-\nk2=20\nk3=3\nk4=2\nk5=-\n"
    );
    assert_eq!(log_lines(&host).len(), BASE + 2);
}

#[test]
fn describe_and_snapshot_see_a_batch() {
    let mut host = world();
    let ops = format!("{BATCH}\n        let _ = st.snapshot()\n");
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let describe = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(e.message())?
    }"#;
    let text = stdout(&mut host, describe);
    assert!(text.contains(r#""format":3"#), "{text}");
    assert!(text.contains(r#""sequence":5"#), "{text}");
    assert!(text.contains(r#""records":2"#), "{text}");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "k1=-\nk2=20\nk3=3\nk4=-\nk5=-\n"
    );
}

#[test]
fn a_store_that_never_batches_stays_in_format_two() {
    let mut host = world();
    let ops = "        let _ = st.put(\"k1\", item(1))\n";
    assert_eq!(stdout(&mut host, &writing(ops)), "done\n");
    assert!(log_lines(&host)[BASE].contains(r#""format":2"#));
}

#[test]
fn an_empty_batch_writes_nothing() {
    let mut host = world();
    let ops = "        let _ = st.put(\"k1\", item(1))\n        let _ = st.batch([])\n";
    assert_eq!(stdout(&mut host, &writing(ops)), "done\n");
    assert_eq!(log_lines(&host).len(), BASE + 1);
}

#[test]
fn a_batch_costs_one_sync_where_the_same_puts_cost_one_each() {
    let mut host = world();

    let mut single = copy(&host);
    let single_ops: String = (1..=4)
        .map(|i| format!("        let _ = st.put(\"k{i}\", item({i}))\n"))
        .collect();
    let before = log_syncs(&single);
    assert_eq!(stdout(&mut single, &writing(&single_ops)), "done\n");
    let singles = log_syncs(&single) - before;

    let batch_ops = r#"        let _ = st.batch([
            store.Write.put("k1", item(1)),
            store.Write.put("k2", item(2)),
            store.Write.put("k3", item(3)),
            store.Write.put("k4", item(4)),
        ])
"#;
    let before = log_syncs(&host);
    assert_eq!(stdout(&mut host, &writing(batch_ops)), "done\n");
    let batched = log_syncs(&host) - before;

    // The open of an existing store syncs the log once too (it is the same
    // for both), so the writes cost the rest.
    println!("four puts: {singles} log syncs; one batch of four: {batched} log syncs");
    assert_eq!(batched + 3, singles, "singles {singles}, batch {batched}");
    assert_eq!(log_lines(&host).len(), BASE + 1, "one record for the batch");
    assert_eq!(log_lines(&single).len(), BASE + 4);
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        stdout(&mut single, SHOW_ALL),
        "a batch and the same puts give the same records"
    );
}

#[test]
fn a_batch_of_too_many_writes_is_a_typed_error_and_writes_nothing() {
    let mut host = world();
    let ops = r#"        let _ = st.put("k1", item(1))
        var writes: List<store.Write<Item>> = []
        var i = 0
        while i < 10001 {
            writes.push(store.Write.put("k2", item(i)))
            i = i + 1
        }
        match st.batch(writes) {
            Ok(_) => {
                return "ok"
            }
            Err(e) => {
                let code = e.code()
                let message = e.message()
                return "{code} {message}"
            }
        }"#;
    let out = stdout(&mut host, &writing(ops));
    assert_eq!(
        out,
        "S0011 store: batch refused: 10001 writes: a batch holds at most 10000 writes\n"
    );
    assert_eq!(log_lines(&host).len(), BASE + 1, "only the put");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "k1=1\nk2=-\nk3=-\nk4=-\nk5=-\n"
    );
}

#[test]
fn a_batch_over_the_record_limit_is_s0008_and_writes_nothing() {
    let mut host = world();
    // Two values of about 5 MiB each: together over 8 MiB (`json.MAX_LENGTH`).
    let ops = r#"        let _ = st.put("k1", item(1))
        let big = "x".repeat(5000000)
        let r = st.batch([
            store.Write.put("k2", Item(name: big, qty: 2)),
            store.Write.put("k3", Item(name: big, qty: 3)),
        ])
        match r {
            Ok(_) => {
                return "ok"
            }
            Err(e) => {
                return e.code()
            }
        }"#;
    let mut host_one = copy(&host);
    let out = run(
        &program(&writing(ops)),
        &mut host_one,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "S0008\n", "{out:#?}");
    assert_eq!(log_lines(&host_one).len(), BASE + 1, "only the put");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "k1=-\nk2=-\nk3=-\nk4=-\nk5=-\n"
    );
}

/// What a store holds after the single put and then the batch of the crash
/// program: nothing, the put, or the put with the whole batch applied.
fn state_after(n: usize) -> String {
    [
        "k1=-\nk2=-\nk3=-\nk4=-\nk5=-\n",
        "k1=1\nk2=-\nk3=-\nk4=-\nk5=-\n",
        "k1=-\nk2=2\nk3=3\nk4=-\nk5=-\n",
    ][n]
        .to_string()
}

fn crash_program() -> String {
    let ops = r#"        let _ = st.put("k1", item(1))
        let _ = io.println("ack 1")
        let _ = st.batch([
            store.Write.put("k2", item(2)),
            store.Write.put("k3", item(3)),
            store.Write.delete("k1"),
        ])
        let _ = io.println("ack 2")"#;
    program(&writing(ops))
}

/// Recover from `fs`: open for writing, then read. The state it shows.
fn recovered(fs: FakeHost) -> String {
    let mut host = fs;
    // The open and the read are one program: it is checked once.
    let both = run(
        &program(&format!("{}\n{SHOW_ALL}", writing(""))),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(both.exit_code, 0, "{both:#?}");
    let (open, shown) = both.stdout.split_once('\n').expect("the open's line");
    assert_eq!(open, "done", "recovery open: {both:#?}");
    shown.to_string()
}

#[test]
fn a_crash_that_tears_a_batch_leaves_none_of_it_applied() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "ack 1\nack 2\ndone\n", "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut torn_batches = 0;
    let mut whole_batches = 0;
    // Recovery depends only on the files: crash points that leave the same
    // ones are recovered once.
    let mut recoveries = HashMap::new();
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let acked = crash
            .printed
            .iter()
            .filter(|l| l.starts_with("ack "))
            .count();
        let torn = crash
            .fs
            .file("data/log")
            .is_some_and(|t| !t.is_empty() && !t.ends_with('\n'));
        let state = recoveries
            .entry(crash.fs.files_under("data"))
            .or_insert_with(|| recovered(copy(&crash.fs)))
            .clone();
        // Only the states of the prefixes: the batch is whole or absent, and
        // an acknowledged write is never lost. Never `k2` without `k3`, or
        // `k1` deleted without them.
        let allowed: Vec<String> = (acked..=2).map(state_after).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {acked}, recovered\n{state}",
            crash.describe()
        );
        if torn
            && crash
                .fs
                .file("data/log")
                .is_some_and(|t| t.contains(r#""format":3"#))
        {
            torn_batches += 1;
            assert_eq!(
                state,
                state_after(1),
                "a torn batch leaves none of it: {}",
                crash.describe()
            );
        }
        if state == state_after(2) {
            whole_batches += 1;
        }
    });
    assert!(crashes > 5, "every step has crashes: {crashes}");
    assert!(torn_batches > 0, "some crash tears the batch's line");
    assert!(whole_batches > 0, "some crash keeps the whole batch");
}

#[test]
fn an_io_error_at_any_file_operation_leaves_the_batch_whole_or_absent() {
    let src = program(&writing(BATCH));
    let base = world();
    let mut count = CrashHost::new(copy(&base));
    let out = run(&src, &mut count, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    let operations = count.operations();
    assert!(operations > 3, "{operations}");
    let mut failed = 0;
    let mut states = HashMap::new();
    for n in 0..operations {
        let mut host = CrashHost::new(copy(&base)).failing_at(n);
        let out = run(&src, &mut host, &["prog.osk".to_string()]);
        let mut fs = copy(host.fs());
        let state = states
            .entry(fs.files_under("data"))
            .or_insert_with(|| recovered_state(&mut fs))
            .clone();
        let whole = "k1=-\nk2=20\nk3=3\nk4=-\nk5=-\n";
        let none = "k1=-\nk2=-\nk3=-\nk4=-\nk5=-\n";
        assert!(
            state == whole || state == none,
            "failing operation {n}: {state}\n{out:#?}"
        );
        if state == none {
            failed += 1;
            assert!(
                out.stdout.starts_with("store: ") || out.stdout == "batch failed\n",
                "a failed batch is an error, not an `ok`: {out:#?}"
            );
        }
    }
    assert!(failed > 0, "some failure stops the batch");
}

/// The state of a store opened by a reader, `none` for no store at all.
fn recovered_state(fs: &mut FakeHost) -> String {
    let shown = run(&program(SHOW_ALL), fs, &["prog.osk".to_string()]);
    if shown.stdout.starts_with("store: ") {
        return "k1=-\nk2=-\nk3=-\nk4=-\nk5=-\n".to_string();
    }
    shown.stdout
}

// ---- format version: the highest of any record held -----------------------------------------

/// Print the format that `describe` reports, from `store.describe`.
const FORMAT_NOW: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => {
            let f = d.format
            io.println("format {f}")?
        }
        Err(e) => io.println(e.message())?
    }"#;

#[test]
fn describe_reports_the_highest_format_of_any_record_held() {
    let mut host = world();
    assert_eq!(stdout(&mut host, FORMAT_NOW), "format 2\n");
    // A batch and then a put: the live writer reports 3 at once.
    let ops = format!(
        "{BATCH}\n        let live = st.describe().format\n        let _ = st.put(\"k4\", item(4))\n        let after = st.describe().format\n        let _ = st.put(\"k5\", item(live * 10 + after))\n"
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    // The last record is a put in format 2, and a reopen still says 3.
    assert_eq!(stdout(&mut host, FORMAT_NOW), "format 3\n");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "k1=-\nk2=20\nk3=3\nk4=4\nk5=33\n",
        "the writer saw 3 before and after the put"
    );
    // A snapshot after the batch keeps it: the log then holds only the put.
    let snap = "        let _ = st.snapshot()\n";
    assert_eq!(stdout(&mut host, &writing(snap)), "done\n");
    assert_eq!(log_lines(&host).len(), 1, "the log's front was dropped");
    assert_eq!(stdout(&mut host, FORMAT_NOW), "format 3\n");
    // And a later put, then a reopen from the snapshot and the log's tail.
    let more = "        let _ = st.put(\"k1\", item(1))\n";
    assert_eq!(stdout(&mut host, &writing(more)), "done\n");
    assert_eq!(stdout(&mut host, FORMAT_NOW), "format 3\n");
}

// ---- a batch record in a format that has none -----------------------------------------------

/// Writes `/data/log` with one record, sealed under "store key" as the store
/// does it, whose header says format 2 and whose content is a batch.
const FORGE: &str = r#"use std.chacha20poly1305
use std.hkdf
use std.json
use std.sha2

fn copied(data: Untrusted<Bytes>) -> Bytes {
    var out = Bytes.new()
    for i in 0..data.len() {
        out.push(data.at(i))
    }
    out
}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {
    let dir = fs.write_only().restrict_to("/data")
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("store key".to_bytes()))
    let enc = hkdf.expand(prk, "key 1".to_bytes(), 32)
    let nonce_key = hkdf.expand(prk, "nonce 1".to_bytes(), 32)
    match enc {
        Some(e) => match nonce_key {
            Some(n) => {
                let content = json.encode(json.Value.Object([
                    json.Member(key: "op", value: json.Value.Text("batch")),
                    json.Member(key: "entries", value: json.Value.List([])),
                ]))
                let plain = Secret.new(copied(content.to_bytes()))
                var material = n
                material.append(plain)
                let nonce = sha2.sha256_secret(material).slice(0, 12).expose()
                let header = json.encode(json.Value.Object([
                    json.Member(key: "format", value: json.Value.Number(json.Number.from_int(2))),
                    json.Member(key: "seq", value: json.Value.Number(json.Number.from_int(1))),
                    json.Member(key: "prev", value: json.Value.Text("0000000000000000000000000000000000000000000000000000000000000000")),
                    json.Member(key: "class", value: json.Value.Text("public")),
                    json.Member(key: "trust", value: json.Value.Text("untrusted")),
                ]))
                match chacha20poly1305.seal(e, nonce, copied(header.to_bytes()), plain) {
                    Some(sealed) => {
                        let nonce_hex = nonce.to_hex()
                        let sealed_hex = sealed.expose().to_hex()
                        let body = "{header} {nonce_hex}{sealed_hex}"
                        let id = sha2.sha256(body.to_bytes()).to_hex()
                        let _ = dir.write(Path.new("log"), "{id} {body}\n")
                        io.println("forged")?
                    }
                    None => io.println("no seal")?
                }
            }
            None => io.println("no key")?
        }
        None => io.println("no key")?
    }
    Ok(())
}
"#;

#[test]
fn a_batch_record_in_a_header_format_below_three_is_content_s0004() {
    let mut host = FakeHost::new().with_dir("data");
    let out = run(FORGE, &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "forged\n", "{out:#?}");
    let shown = stdout(&mut host, SHOW_ALL);
    assert_eq!(
        shown,
        "store: corrupt log: line 1: a batch in a format that has none\n"
    );
}

// ---- a protected store ----------------------------------------------------------------------

fn protected_program(body: &str) -> String {
    let base = program("");
    let head = base.split("fn main").next().expect("the program's head");
    format!(
        r#"use std.ed25519
{head}
fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("store key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
{body}
    Ok(())
}}
"#
    )
}

/// Open a protected store and write its first `records` records: a put, a
/// batch of two puts, and a batch of a put and a delete.
fn protected_write(records: usize) -> String {
    let ops = [
        "        let _ = st.put(\"k1\", Item(name: \"k1\", qty: 1))\n",
        "        let _ = st.batch([store.Write.put(\"k2\", item(2)), store.Write.put(\"k3\", item(3))])\n",
        "        let _ = st.batch([store.Write.put(\"k4\", item(4)), store.Write.delete(\"k1\")])\n",
    ];
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{}        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#,
        ops[..records].concat()
    )
}

const PROTECTED_SHOW: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
            show(io, rd, "k5")?
        }
        Err(e) => {
            let code = e.code()
            io.println(code)?
        }
    }"#;

fn protected_world(log: &[String], like: &FakeHost) -> FakeHost {
    let mut out = FakeHost::new().with_dir("data").with_dir("cp");
    for name in ["data/protected", "cp/checkpoint"] {
        out = out.with_file(name, like.file(name).expect(name));
    }
    out.with_file("data/log", &format!("{}\n", log.join("\n")))
}

#[test]
fn a_batch_on_a_protected_store_signs_one_checkpoint_and_a_cut_log_is_refused() {
    // One signed run writes the three records. The checkpoints at records 1
    // and 2, which the stale-checkpoint cases need, are read off the crash
    // states of that same run, so no second world is built and signed.
    let mut recorded = CrashHost::new(FakeHost::new().with_dir("data").with_dir("cp"));
    let out = run(
        &protected_program(&protected_write(3)),
        &mut recorded,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    let mut host = FakeHost::from_world(recorded.fs().world());
    let mut checkpoint_at = [None, None];
    recorded
        .into_recording()
        .for_each_crash(Tears::None, |crash| {
            if let Some(text) = crash.fs.file("cp/checkpoint") {
                for (slot, seq) in checkpoint_at.iter_mut().zip([1, 2]) {
                    if text.contains(&format!(r#""seq":{seq},"#)) {
                        *slot = Some(text.to_string());
                    }
                }
            }
        });
    let [at_one, at_two] = checkpoint_at.map(|c| c.expect("a checkpoint at that record"));
    let log = log_lines(&host);
    assert_eq!(log.len(), 3, "a put and two batches: {log:#?}");
    // The checkpoint is at the last record, whose hash is the line's first word.
    let checkpoint = host.file("cp/checkpoint").expect("the checkpoint");
    let head = log[2].split(' ').next().expect("hash");
    assert!(checkpoint.contains(r#""seq":3"#), "{checkpoint}");
    assert!(
        checkpoint.contains(&format!(r#""head":"{head}""#)),
        "{checkpoint}"
    );
    let whole = "k1=-\nk2=2\nk3=3\nk4=4\nk5=-\n";
    let interpreted = |h: &mut FakeHost| {
        run(
            &protected_program(PROTECTED_SHOW),
            h,
            &["prog.osk".to_string()],
        )
        .stdout
    };
    assert_eq!(interpreted(&mut host), whole);
    // A log cut back, even by one record, is refused: the checkpoint is ahead.
    for kept in [2, 1] {
        let mut cut = protected_world(&log[..kept], &host);
        assert_eq!(interpreted(&mut cut), "S0010\n", "{kept} records kept");
    }
    // A checkpoint one record behind the log is how a crash between the
    // log's sync and the checkpoint's write looks, and it opens.
    let mut lagging = protected_world(&log, &host).with_file("cp/checkpoint", &at_two);
    assert_eq!(interpreted(&mut lagging), whole);
    // Two records behind is refused.
    let mut stale = protected_world(&log, &host).with_file("cp/checkpoint", &at_one);
    assert_eq!(interpreted(&mut stale), "S0010\n");
}
