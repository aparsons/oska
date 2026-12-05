// SPDX-License-Identifier: Apache-2.0
//! `std.store` reads its log and snapshot in chunks (#1089, spec #1045, ADR
//! 0054): open replays them as they come, so the memory it holds is about
//! one chunk plus the live records, never the log. These tests show that
//! under `--max-memory` (a log several times the limit opens, and a log
//! twice as long opens under the same limit), and that what open finds is
//! what it found when it read the whole text: records, a torn tail cut back,
//! a line longer than a chunk, a snapshot of many lines or of one, and the
//! typed errors of a damaged line. Each program that has no limit also runs
//! natively on Linux and must print the same (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, PROGRAM_PATH};
use oska_run::{run_with_limits, FakeHost, Limits, RunOutcome};

/// The bytes of a chunk, `CHUNK` in `store.osk`.
const CHUNK: usize = 32768;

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

/// Write `puts` records of `size` bytes each over `keys` keys, with no
/// automatic snapshot, then take a snapshot when `snapshot` says so, then
/// write `after` more.
fn writer(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> String {
    let snap = if snapshot {
        "let _ = st.snapshot()"
    } else {
        ""
    };
    format!(
        r#"    let r = store.open(read, dir, key, codec, |s: store.Store<Item>| {{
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
const SHOW: &str = r#"    match store.read(read, key, codec) {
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

/// Run `body` on `host` with no limit, and natively too.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Run `body` on `host` under `--max-memory=limit`, on the interpreter, the
/// one with the meter.
fn under_limit(host: &mut FakeHost, body: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_with_limits(&program(body), host, &[PROGRAM_PATH.to_string()], limits)
}

fn world(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> FakeHost {
    let mut host = FakeHost::new().with_dir("data");
    let said = stdout(&mut host, &writer(puts, keys, size, snapshot, after));
    assert!(said.starts_with("done "), "{said}");
    host
}

fn log_len(host: &FakeHost) -> usize {
    host.file("data/log").expect("a log").len()
}

/// The limit of the memory tests: about the live records and a few chunks,
/// a fifth of the smaller log.
const LIMIT: u64 = 350_000;

fn opened_fine(out: &RunOutcome) -> &str {
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    &out.stdout
}

#[test]
fn a_log_far_over_the_memory_limit_opens_and_a_longer_one_opens_under_the_same() {
    // 40 records of 8,000 bytes (sealed, in hex: twice that) over 4 keys:
    // 4 live records, a log of about 650,000 bytes, which read whole as
    // text, lines and kept lines takes several times the limit.
    let mut host = world(40, 4, 8000, false, 0);
    assert!(log_len(&host) > 600_000, "{}", log_len(&host));
    let out = under_limit(&mut host, SHOW, LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
    assert!(said.contains("k0: qty 36, 8000 bytes\n"), "{said}");
    assert!(said.contains("k1: qty 37, 8000 bytes\n"), "{said}");
    assert!(said.contains("k7: -\n"), "{said}");
    // Twice the log, the same live records, the same limit: the peak does
    // not follow the log.
    let mut longer = world(80, 4, 8000, false, 0);
    assert!(log_len(&longer) > 2 * 600_000 - 100_000);
    let out = under_limit(&mut longer, SHOW, LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
    assert!(said.contains("k0: qty 76, 8000 bytes\n"), "{said}");
}

#[test]
fn a_snapshot_over_the_limit_opens_with_the_live_records_and_a_chunk() {
    // 30 live records of 8,000 bytes, a snapshot of about 500,000 bytes, and
    // two records after it.
    let mut host = world(30, 30, 8000, true, 2);
    let out = under_limit(&mut host, SHOW, 500_000);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: snapshot, 32 records\n"), "{said}");
    assert!(said.contains("k7: qty 7, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.contains("tail2: -\n"), "{said}");
}

#[test]
fn a_log_of_many_chunks_and_a_record_longer_than_one_open_as_a_whole_text_did() {
    // Lines of about 80,000 bytes are over two chunks each.
    let mut host = world(12, 3, 40000, false, 0);
    assert!(log_len(&host) > 3 * CHUNK);
    let said = stdout(&mut host, SHOW);
    assert_eq!(
        said,
        "opened: log, 3 records\nk0: qty 9, 40000 bytes\nk1: qty 10, 40000 bytes\n\
         k7: -\ntail0: -\ntail2: -\nnothing: -\n"
    );
    // A log of lines shorter than a chunk, and a snapshot line longer.
    let mut small = world(100, 5, 300, true, 3);
    assert!(small_snapshot_lines(&small) > 5);
    let said = stdout(&mut small, SHOW);
    assert!(said.starts_with("opened: snapshot, 8 records\n"), "{said}");
    assert!(said.contains("k0: qty 95, 300 bytes\n"), "{said}");
    assert!(said.contains("tail2: qty 2, 1 bytes\n"), "{said}");
    let mut big = world(5, 5, 40000, true, 1);
    let said = stdout(&mut big, SHOW);
    assert!(said.starts_with("opened: snapshot, 6 records\n"), "{said}");
    assert!(said.contains("k1: qty 1, 40000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
}

fn small_snapshot_lines(host: &FakeHost) -> usize {
    host.file("data/snapshot")
        .expect("snapshot")
        .lines()
        .count()
}

#[test]
fn a_torn_tail_in_a_long_log_is_ignored_by_a_reader_and_cut_back_by_a_writer() {
    let host = world(6, 3, 3000, false, 0);
    let whole = host.file("data/log").expect("a log").to_string();
    assert!(whole.len() > CHUNK);
    let torn = format!("{whole}0123abcd {{\"seq\":7");
    let mut host = FakeHost::from_world(host.world()).with_file("data/log", &torn);
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("opened: log, 3 records\n"), "{said}");
    assert!(said.contains("k0: qty 3, 3000 bytes\n"), "{said}");
    assert_eq!(
        host.file("data/log").expect("a log"),
        torn,
        "a reader writes nothing"
    );
    let put = r#"    let r = store.open(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("k9", Item(name: "n", qty: 9))
        st.len()
    })
    match r {
        Ok(n) => io.println("records {n}")?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, put), "records 4\n");
    let after = host.file("data/log").expect("a log");
    assert!(after.starts_with(&whole), "the whole lines are kept");
    assert!(!after.contains("0123abcd"), "the torn tail is gone");
    assert_eq!(after.lines().count(), whole.lines().count() + 1);
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
}

#[test]
fn a_damaged_line_past_the_first_chunk_keeps_its_typed_error_and_line() {
    let host = world(12, 3, 3000, false, 0);
    let log = host.file("data/log").expect("a log").to_string();
    let mut lines: Vec<String> = log.lines().map(str::to_string).collect();
    assert!(lines[..7].iter().map(String::len).sum::<usize>() > CHUNK);
    // Line 10: the hash no longer matches.
    let bad = lines[9].replacen(' ', "0 ", 1);
    lines[9] = bad;
    let damaged = format!("{}\n", lines.join("\n"));
    let mut host = FakeHost::from_world(host.world()).with_file("data/log", &damaged);
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("S0002 10 "), "{said}");
}
