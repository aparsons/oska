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

use common::{run_differential, run_interpreted, run_interpreted_with_limits};
use oska_run::{FakeHost, Limits, RunOutcome};
use std::collections::BTreeMap;
use std::sync::Mutex;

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
const SHOW: &str = r#"    match store.read_large(read, key, codec) {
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
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too: a native build of each distinct program is
/// slow, so only the test of the chunks uses it.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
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
    run_interpreted_with_limits(host, &program(body), &[], limits)
}

/// The store `writer` makes, built once for each set of arguments in the
/// file: the tests read it or copy what it wrote.
fn world(puts: usize, keys: usize, size: usize, snapshot: bool, after: usize) -> FakeHost {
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

fn log_len(host: &FakeHost) -> usize {
    host.file("data/log").expect("a log").len()
}

/// The limit of the memory tests: the live records and a few chunks, about
/// half the smaller log.
const LIMIT: u64 = 350_000;

/// The snapshot test's: below the snapshot file's size, which the old open
/// held as text and again as lines.
const SNAPSHOT_LIMIT: u64 = 440_000;

fn opened_fine(out: &RunOutcome) -> &str {
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    &out.stdout
}

#[test]
fn a_log_far_over_the_memory_limit_opens_and_a_longer_one_opens_under_the_same() {
    // 16 records of 8,000 bytes (sealed, in hex: twice that) over 4 keys:
    // 4 live records, a log of about 260,000 bytes, which read whole as
    // text and lines takes over one and a half times the limit.
    // The log of the first 16 records is the first 16 lines of the log of 32.
    let mut longer = world(32, 4, 8000, false, 0);
    let log = longer.file("data/log").expect("a log").to_string();
    let first_16: String = log.lines().take(16).map(|l| format!("{l}\n")).collect();
    let mut host = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &first_16);
    assert!(log_len(&host) > 250_000, "{}", log_len(&host));
    let out = under_limit(&mut host, SHOW, LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
    assert!(said.contains("k0: qty 12, 8000 bytes\n"), "{said}");
    assert!(said.contains("k1: qty 13, 8000 bytes\n"), "{said}");
    assert!(said.contains("k7: -\n"), "{said}");
    // Twice the log, the same live records, the same limit: the peak does
    // not follow the log.
    assert!(log_len(&longer) > 2 * 250_000 - 40_000);
    let out = under_limit(&mut longer, SHOW, LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: log, 4 records\n"), "{said}");
    assert!(said.contains("k0: qty 28, 8000 bytes\n"), "{said}");
}

#[test]
fn a_snapshot_over_the_limit_opens_with_the_live_records_and_a_chunk() {
    // 30 live records of 8,000 bytes, a snapshot of about 490,000 bytes, and
    // two records after it.
    let mut host = world(30, 30, 8000, true, 2);
    let file = host.file("data/snapshot").expect("a snapshot").len();
    assert!(file > 450_000, "{file}");
    let out = under_limit(&mut host, SHOW, SNAPSHOT_LIMIT);
    let said = opened_fine(&out);
    assert!(said.starts_with("opened: snapshot, 32 records\n"), "{said}");
    assert!(said.contains("k7: qty 7, 8000 bytes\n"), "{said}");
    assert!(said.contains("tail0: qty 0, 1 bytes\n"), "{said}");
    assert!(said.contains("tail2: -\n"), "{said}");
}

#[test]
fn a_log_of_many_chunks_and_a_record_longer_than_one_open_as_a_whole_text_did() {
    // Lines of about 80,000 bytes are over two chunks each.
    let mut host = world(2, 2, 40000, false, 0);
    assert!(log_len(&host) > 3 * CHUNK);
    let said = stdout_differential(&mut host, SHOW);
    assert_eq!(
        said,
        "opened: log, 2 records\nk0: qty 0, 40000 bytes\nk1: qty 1, 40000 bytes\n\
         k7: -\ntail0: -\ntail2: -\nnothing: -\n"
    );
    // A log of lines shorter than a chunk, and a snapshot line longer.
    let mut small = world(100, 5, 300, true, 3);
    assert!(small_snapshot_lines(&small) > 5);
    let said = stdout(&mut small, SHOW);
    assert!(said.starts_with("opened: snapshot, 8 records\n"), "{said}");
    assert!(said.contains("k0: qty 95, 300 bytes\n"), "{said}");
    assert!(said.contains("tail2: qty 2, 1 bytes\n"), "{said}");
    let mut big = world(1, 1, 40000, true, 1);
    let said = stdout(&mut big, SHOW);
    assert!(said.starts_with("opened: snapshot, 2 records\n"), "{said}");
    assert!(said.contains("k0: qty 0, 40000 bytes\n"), "{said}");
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
    let put = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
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

// ---- edges of the chunk, of the text and of the files -------------------------------------

/// Put records of the given text sizes under keys `k0`, `k1`, ..., then
/// `after` small ones.
fn sized(sizes: &[usize], after: usize) -> String {
    let list = sizes
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let n = sizes.len();
    format!(
        r#"    let sizes = [{list}]
    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        st.snapshot_after(0, 0)
        for i in 0..{n} {{
            let _ = st.put("k{{i}}", Item(name: "x".repeat(sizes.at(i)), qty: i))
        }}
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

/// The index in the log of the `n`th line break (counted from 1).
fn break_at(log: &str, n: usize) -> usize {
    log.match_indices('\n').nth(n - 1).expect("a line break").0
}

/// A log of `lines` records, then three more, whose `lines`th line break
/// is at byte `target` (the chunk's last byte is `CHUNK - 1`), made by
/// sizing the last of the first records.
fn log_with_break_at(target: usize, lines: usize) -> FakeHost {
    let mut sizes = vec![1500; lines];
    let mut trial = FakeHost::new().with_dir("data").with_file("data/log", "");
    stdout(&mut trial, &sized(&sizes, 3));
    let now = break_at(trial.file("data/log").expect("a log"), lines);
    assert_eq!(
        (target + now) % 2,
        0,
        "{now} to {target} is a whole number of characters"
    );
    // Each character of text is two bytes of the sealed line.
    sizes[lines - 1] = (1500 + target / 2).checked_sub(now / 2).expect("a size");
    let mut host = FakeHost::new().with_dir("data").with_file("data/log", "");
    stdout(&mut host, &sized(&sizes, 3));
    assert_eq!(
        break_at(host.file("data/log").expect("a log"), lines),
        target
    );
    host
}

#[test]
fn a_line_that_ends_one_before_at_or_one_after_the_end_of_a_chunk_is_read_whole() {
    // The line breaks that parity allows: a line is an odd number of bytes, so
    // up to nine lines put a break at an odd byte, and the tenth, whose
    // sequence number has two digits, makes it even.
    for (target, lines) in [
        (CHUNK - 1, 8),
        (CHUNK + 1, 8),
        (CHUNK, 10),
        (CHUNK - 2, 10),
        (CHUNK + 2, 10),
    ] {
        let mut host = log_with_break_at(target, lines);
        let said = stdout(&mut host, SHOW);
        let n = lines + 3;
        assert!(
            said.starts_with(&format!("opened: log, {n} records\n")),
            "{target} {lines}: {said}"
        );
        assert!(said.contains("k0: qty 0, 1500 bytes\n"), "{said}");
        assert!(said.contains("tail2: qty 2, 1 bytes\n"), "{said}");
    }
}

#[test]
fn a_log_with_crlf_line_ends_is_a_chain_error_at_its_first_line() {
    let host = world(3, 3, 50, false, 0);
    let log = host.file("data/log").expect("a log").replace('\n', "\r\n");
    let mut host = FakeHost::from_world(host.world()).with_file("data/log", &log);
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("S0002 1 "), "{said}");
}

#[test]
fn an_empty_log_is_a_store_with_no_records_and_with_a_snapshot_it_is_a_disagreement() {
    let mut host = FakeHost::new().with_dir("data").with_file("data/log", "");
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("opened: log, 0 records\n"), "{said}");
    // The same store opened for writing takes records.
    let snapped = world(5, 5, 50, true, 1);
    let mut with = FakeHost::from_world(snapped.world()).with_file("data/log", "");
    let said = stdout(&mut with, SHOW);
    assert!(
        said.starts_with("S0005 1 ") && said.contains("the log has no records"),
        "{said}"
    );
}

#[test]
fn a_snapshot_that_the_log_does_not_reach_is_a_disagreement() {
    let snapped = world(30, 30, 50, true, 0);
    let short = world(5, 5, 50, false, 0);
    let mut host = FakeHost::from_world(snapped.world())
        .with_file("data/log", short.file("data/log").expect("a log"));
    let said = stdout(&mut host, SHOW);
    assert!(
        said.starts_with("S0005 1 ") && said.contains("which the log does not reach"),
        "{said}"
    );
}

#[test]
fn a_torn_tail_that_is_not_utf8_is_dropped_as_torn_but_a_whole_line_that_is_not_utf8_fails() {
    let host = world(3, 3, 50, false, 0);
    let whole = host.file("data/log").expect("a log").to_string();
    // Cut mid-character: a torn tail, with no line break after it.
    let mut torn = whole.clone().into_bytes();
    torn.extend_from_slice(&[0xe2, 0x82]);
    let mut host = FakeHost::from_world(host.world()).with_file_bytes("data/log", &torn);
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("opened: log, 3 records\n"), "{said}");
    // The same bytes with a line break after them are a line, and the file
    // is not text: the error of reading it whole.
    torn.push(b'\n');
    let mut host = FakeHost::from_world(host.world()).with_file_bytes("data/log", &torn);
    let said = stdout(&mut host, SHOW);
    assert!(said.starts_with("S0001 "), "{said}");
}
