// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s snapshot written as many lines (#1088, spec #1045, ADR
//! 0040): a first line says how many lines there are, each other line holds
//! one live record and is sealed on its own, a damaged line is a typed
//! error that names it (`S0032`), its lines name format version 4, and a store made
//! before, with a one-line snapshot, still opens with the same records. The
//! programs are Oska programs; each also runs natively on Linux and must
//! print the same (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted};
use oska_run::{run, FakeHost};

/// A store made before the snapshot was many lines (format 2), under the key
/// "store key": `put k1`, `put k2`, `put k3`, `delete k2`, a snapshot at
/// record 4 of one sealed line, and `put k4`. The log holds records 4 and 5.
const OLD_LOG: [&str; 2] = [
    r#"2d01ce112644cd0e5ef27032dc0574c110bb29f54d8731f41a6e5e03c33f8dce {"format":2,"seq":4,"prev":"79e6a1ed20b77b0721835005e3b539233057eedc5a0f3dba470b2ff9199420d1","class":"public","trust":"untrusted"} a992517359bf706bc9bbb74fe7abc20ac60f2043a9fb7328db9a9703303c9861ad208ac40c171fb4f0568447f05c20dd7a20698cd087"#,
    r#"e33de0296aeb907e970be0b73d3b759c3c62c188c6e34302c864cf5f17da6834 {"format":2,"seq":5,"prev":"2d01ce112644cd0e5ef27032dc0574c110bb29f54d8731f41a6e5e03c33f8dce","class":"public","trust":"untrusted"} 509ca65a333cae458dff81b39a530d349d5de5a59193ccac639b081a3e58efb8258857655c2661abba4a65c738b4377369362195aac978a4aef919816586eadf340715b1ee7dfc0e0c01b0a89b2065419b"#,
];
const OLD_SNAPSHOT: &str = r#"149dc2b5e2120a131ea677383c85d9282ad222ab86999c4c385c5765438d3de3 {"seq":4,"prev":"2d01ce112644cd0e5ef27032dc0574c110bb29f54d8731f41a6e5e03c33f8dce","kind":"snapshot"} f80f56810feb8667b25f2738b8cde150a1a720e7ae2c512f213745d0a23e5ef8fdc15427beeceb388738a406db19c5d4cc0aa72afa0a5f874fa07a3515b8b9fa582a567d69184d83167a14cf79065eec4dba199bd8979988c7ee88ce373f6169895159e68c642df2f9256b8402e6c17456e0aece0a010c9c4276ca9278382b0b2a4cba308c9d8ded7be054bb8f0334f65a6ef31af1442310ee96c329cb733fe4f821d3a411e5e536c323a4ca8f0c3c8c7c1e5d49e22c35d73fe0b11dcd56838bf7eeec865bb38b4712"#;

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

/// How the store opened and its four keys, or the error as code, line and
/// message.
const SHOW: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
        }
        Err(e) => {
            let code = e.code()
            let line = e.line()
            let message = e.message()
            io.println("{code} {line} {message}")?
        }
    }"#;

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(e.message())?
    }"#;

const VERIFY: &str = r#"    match store.verify(read, key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing, `put` `k5`, and say "done" or the error.
const PUT_K5: &str = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("k5", Item(name: "k5", qty: 5))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing and take a snapshot.
const SNAPSHOT: &str = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        match st.snapshot() {
            Ok(_) => "done"
            Err(e) => e.code()
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

const FOUR_RECORDS: &str = "k1=1\nk2=-\nk3=3\nk4=4\n";

/// The program on the interpreter alone, its check kept for the next run of
/// the same text in the test.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too, where the two must agree: a native build of
/// each distinct program is slow, so one test uses it.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The store made before the change: a one-line snapshot and a log that
/// starts at record 4.
fn old_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &format!("{}\n", OLD_LOG.join("\n")))
        .with_file("data/snapshot", &format!("{OLD_SNAPSHOT}\n"))
}

/// A store with the same records, written by this version: the same
/// operations as the old one, so the snapshot is many lines. The log keeps
/// the record the snapshot ends at and the one after it.
fn new_world() -> FakeHost {
    static FILES: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    let (log, snapshot) = FILES.get_or_init(|| {
        let host = built_new_world();
        (
            host.file("data/log").expect("log").to_string(),
            snapshot_of(&host),
        )
    });
    FakeHost::new()
        .with_dir("data")
        .with_file("data/log", log)
        .with_file("data/snapshot", snapshot)
}

/// `new_world`, built by running the operations (once for the file, and again
/// by the test that shows the same records make the same bytes).
fn built_new_world() -> FakeHost {
    let mut host = FakeHost::new().with_dir("data").with_file("data/log", "");
    let ops = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.snapshot_after(0, 0)
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let _ = st.put("k2", Item(name: "k2", qty: 2))
        let _ = st.put("k3", Item(name: "k3", qty: 3))
        let _ = st.delete("k2")
        let _ = st.snapshot()
        let _ = st.put("k4", Item(name: "k4", qty: 4))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, ops), "done\n");
    host
}

fn snapshot_of(host: &FakeHost) -> String {
    host.file("data/snapshot").expect("snapshot").to_string()
}

fn with_snapshot(host: &FakeHost, text: &str) -> FakeHost {
    FakeHost::from_world(host.world()).with_file("data/snapshot", text)
}

/// The snapshot's lines, without their line breaks.
fn snapshot_lines(host: &FakeHost) -> Vec<String> {
    snapshot_of(host).lines().map(str::to_string).collect()
}

fn joined(lines: &[String]) -> String {
    format!("{}\n", lines.join("\n"))
}

/// The hash of `text`, through the Oska program that computes it.
fn sha256_hex(text: &str) -> String {
    let src = format!(
        "use std.sha2\nfn main(io: Stdout) -> Result<(), IoError> {{\n    \
         io.println(sha2.sha256(\"{}\".to_bytes()).to_hex())?\n    Ok(())\n}}\n",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('{', "\\{")
            .replace('}', "\\}")
    );
    let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout.trim().to_string()
}

/// `line` with its last character changed: the hash no longer matches.
fn flipped(line: &str) -> String {
    let (head, last) = line.split_at(line.len() - 1);
    format!("{head}{}", if last == "0" { "1" } else { "0" })
}

/// `line` with its seal changed and its hash made to match: only the seal
/// can tell.
fn resealed(line: &str) -> String {
    let body = flipped(line.split_once(' ').expect("hash and body").1);
    format!("{} {body}", sha256_hex(&body))
}

// ---- an old store ---------------------------------------------------------------------

#[test]
fn a_store_made_before_the_change_opens_and_gives_the_same_records() {
    let mut old = old_world();
    assert_eq!(
        snapshot_of(&old).lines().count(),
        1,
        "the fixture is one line"
    );
    let from_old = stdout_differential(&mut old, SHOW);
    assert_eq!(from_old, format!("opened: snapshot\n{FOUR_RECORDS}"));
    // The same operations by this version give the same records.
    let mut new = new_world();
    assert_eq!(stdout(&mut new, SHOW), from_old);
    // The old store's format is 2, as it was written; it is not refused.
    assert_eq!(
        stdout(&mut old, DESCRIBE),
        "{\"format\":2,\"sequence\":5,\"records\":3,\"snapshot\":4,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"current\",\"held\":0}\n"
    );
    assert_eq!(
        stdout(&mut old, VERIFY),
        "{\"ok\":true,\"lines\":2,\"torn\":false,\"snapshot\":\"good\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":0}\n"
    );
}

#[test]
fn an_old_store_goes_on_to_write_the_new_shape_and_keeps_its_records() {
    let mut host = old_world();
    assert_eq!(stdout(&mut host, PUT_K5), "done\n");
    assert_eq!(stdout(&mut host, SNAPSHOT), "done\n");
    // The new snapshot is the new shape: a first line and a line for each
    // of the four live records.
    assert_eq!(snapshot_lines(&host).len(), 5);
    let shown = stdout(&mut host, SHOW);
    assert_eq!(shown, format!("opened: snapshot\n{FOUR_RECORDS}"));
    // The old snapshot's lines are not among them: a one-line snapshot put
    // back over it opens as it did, when the log can still prove it, and is
    // refused otherwise (the log now starts after record 4).
    let mut back = with_snapshot(&host, &format!("{OLD_SNAPSHOT}\n"));
    let out = stdout(&mut back, SHOW);
    assert!(
        out.starts_with("S0005 1 store: corrupt log: line 1:"),
        "{out}"
    );
}

#[test]
fn a_damaged_one_line_snapshot_is_still_the_old_error() {
    let host = old_world();
    let bad = flipped(OLD_SNAPSHOT);
    let mut host = with_snapshot(&host, &format!("{bad}\n"));
    let out = stdout(&mut host, SHOW);
    assert!(
        out.starts_with("S0005 1 store: corrupt log: line 1: the log starts at record 4 and the snapshot is damaged"),
        "{out}"
    );
}

// ---- the new shape ----------------------------------------------------------------------

#[test]
fn a_snapshot_is_many_lines_each_sealed_on_its_own() {
    let host = new_world();
    let lines = snapshot_lines(&host);
    // A first line, and a line for each of the two live records at record 4.
    assert_eq!(lines.len(), 3, "{lines:#?}");
    let text = snapshot_of(&host);
    assert!(!text.contains("k1") && !text.contains("qty"), "{text}");
    let mut previous =
        "0000000000000000000000000000000000000000000000000000000000000000".to_string();
    for (i, line) in lines.iter().enumerate() {
        let (hash, rest) = line.split_once(' ').expect("hash and rest");
        assert_eq!(hash, sha256_hex(rest), "line {}", i + 1);
        assert!(rest.contains("\"format\":4"), "{rest}");
        assert!(rest.contains(&format!("\"line\":{}", i + 1)), "{rest}");
        assert!(rest.contains("\"lines\":3"), "{rest}");
        assert!(rest.contains("\"seq\":4"), "{rest}");
        // Each line names the one before it.
        assert!(rest.contains(&format!("\"link\":\"{previous}\"")), "{rest}");
        previous = sha256_hex(line);
    }
    // The same records again make the same bytes.
    let again = built_new_world();
    assert_eq!(snapshot_of(&again), text);
}

#[test]
fn the_format_version_marks_the_new_shape() {
    let mut host = new_world();
    // The snapshot's lines are version 4; the records written now are version
    // 2, and `describe` shows the highest version of a record, not of a line.
    assert_eq!(
        stdout(&mut host, DESCRIBE),
        "{\"format\":2,\"sequence\":5,\"records\":3,\"snapshot\":4,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"current\",\"held\":0}\n"
    );
    let log = host.file("data/log").expect("log").to_string();
    assert!(log
        .lines()
        .last()
        .expect("a record")
        .contains("\"format\":2,"));
    // A snapshot that names a version above this one is refused at its line.
    let mut lines = snapshot_lines(&host);
    lines[0] = lines[0].replace("\"format\":4", "\"format\":9");
    let rehashed = {
        let (_, rest) = lines[0].split_once(' ').expect("hash and rest");
        format!("{} {rest}", sha256_hex(rest))
    };
    lines[0] = rehashed;
    let mut bad = with_snapshot(&host, &joined(&lines));
    let out = stdout(&mut bad, SHOW);
    assert!(
        out.starts_with("S0032 1 store: corrupt snapshot: line 1:"),
        "{out}"
    );
}

#[test]
fn a_damaged_snapshot_line_is_a_typed_error_that_names_the_line() {
    let host = new_world();
    let lines = snapshot_lines(&host);
    for (i, line) in lines.iter().enumerate() {
        for bad in [flipped(line), resealed(line)] {
            let mut changed = lines.clone();
            changed[i] = bad;
            let mut broken = with_snapshot(&host, &joined(&changed));
            let out = stdout(&mut broken, SHOW);
            let at = i + 1;
            assert!(
                out.starts_with(&format!("S0032 {at} store: corrupt snapshot: line {at}: ")),
                "line {at}: {out}"
            );
            assert!(!out.contains("k1="), "no partial data: {out}");
        }
    }
    // The problem document carries the line too.
    let mut changed = lines.clone();
    changed[2] = flipped(&lines[2]);
    let mut broken = with_snapshot(&host, &joined(&changed));
    let json = r#"    match store.read(read, key, codec) {
        Ok(_) => io.println("opened")?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;
    let out = stdout(&mut broken, json);
    assert!(
        out.starts_with(
            "{\"type\":\"urn:oska:store:S0032\",\"title\":\"A snapshot line is damaged\""
        ),
        "{out}"
    );
    assert!(out.contains("\"code\":\"S0032\",\"line\":3"), "{out}");
    // A writer refuses it too, and leaves the files alone.
    let before = (
        broken.file("data/log").map(str::to_string),
        snapshot_of(&broken),
    );
    let out = stdout(&mut broken, PUT_K5);
    assert!(out.starts_with("store: corrupt snapshot: line 3:"), "{out}");
    assert_eq!(
        before,
        (
            broken.file("data/log").map(str::to_string),
            snapshot_of(&broken)
        )
    );
}

#[test]
fn a_line_that_is_dropped_moved_repeated_or_cut_is_named() {
    let host = new_world();
    let lines = snapshot_lines(&host);
    let cases: Vec<(&str, String, usize)> = vec![
        // The last line is gone: the snapshot ends before it.
        ("dropped last", joined(&lines[..2]), 3),
        // The two record lines swapped.
        (
            "swapped",
            joined(&[lines[0].clone(), lines[2].clone(), lines[1].clone()]),
            2,
        ),
        // A line repeated in place of the next.
        (
            "repeated",
            joined(&[lines[0].clone(), lines[1].clone(), lines[1].clone()]),
            3,
        ),
        // A line after the last.
        (
            "extra",
            joined(&[
                lines[0].clone(),
                lines[1].clone(),
                lines[2].clone(),
                lines[2].clone(),
            ]),
            4,
        ),
        // The last line cut short, with no line break.
        (
            "cut",
            format!("{}\n{}\n{}", lines[0], lines[1], &lines[2][..40]),
            3,
        ),
    ];
    for (what, text, at) in cases {
        let mut broken = with_snapshot(&host, &text);
        let out = stdout(&mut broken, SHOW);
        assert!(
            out.starts_with(&format!("S0032 {at} store: corrupt snapshot: line {at}: ")),
            "{what}: {out}"
        );
    }
}

#[test]
fn a_line_from_another_snapshot_does_not_fit() {
    let host = new_world();
    // A second snapshot of other records, at a later record.
    let mut other = new_world();
    assert_eq!(stdout(&mut other, PUT_K5), "done\n");
    assert_eq!(stdout(&mut other, SNAPSHOT), "done\n");
    let theirs = snapshot_lines(&other);
    let mut lines = snapshot_lines(&host);
    lines[1] = theirs[1].clone();
    let mut mixed = with_snapshot(&host, &joined(&lines));
    let out = stdout(&mut mixed, SHOW);
    assert!(
        out.starts_with("S0032 2 store: corrupt snapshot: line 2: "),
        "{out}"
    );
}

#[test]
fn a_damaged_snapshot_falls_back_to_a_whole_log_and_names_the_line() {
    // A log that was never trimmed: the snapshot can be given up.
    let host = new_world();
    let all = {
        let mut full = FakeHost::new().with_dir("data").with_file("data/log", "");
        let ops = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.snapshot_after(0, 0)
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let _ = st.put("k2", Item(name: "k2", qty: 2))
        let _ = st.put("k3", Item(name: "k3", qty: 3))
        let _ = st.delete("k2")
        let _ = st.put("k4", Item(name: "k4", qty: 4))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
        assert_eq!(stdout(&mut full, ops), "done\n");
        full.file("data/log").expect("log").to_string()
    };
    let mut lines = snapshot_lines(&host);
    lines[1] = flipped(&lines[1]);
    let mut untrimmed = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &all)
        .with_file("data/snapshot", &joined(&lines));
    let out = stdout(&mut untrimmed, SHOW);
    assert!(
        out.starts_with("opened: log (the snapshot is damaged: line 2: "),
        "{out}"
    );
    assert!(out.ends_with(FOUR_RECORDS), "{out}");
}

#[test]
fn verify_names_the_damaged_snapshot_line() {
    let host = new_world();
    let mut lines = snapshot_lines(&host);
    lines[2] = flipped(&lines[2]);
    let mut broken = with_snapshot(&host, &joined(&lines));
    let out = stdout(&mut broken, VERIFY);
    assert!(out.contains("\"ok\":false"), "{out}");
    assert!(out.contains("\"snapshot\":\"damaged: line 3: "), "{out}");
    assert!(out.contains("\"code\":\"S0032\""), "{out}");
}

#[test]
fn a_store_with_no_live_record_takes_a_snapshot_of_one_line() {
    let mut host = FakeHost::new().with_dir("data").with_file("data/log", "");
    let ops = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let _ = st.delete("k1")
        let _ = st.snapshot()
        let _ = st.put("k4", Item(name: "k4", qty: 4))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, ops), "done\n");
    assert_eq!(snapshot_lines(&host).len(), 1);
    assert_eq!(
        stdout(&mut host, SHOW),
        "opened: snapshot\nk1=-\nk2=-\nk3=-\nk4=4\n"
    );
}

#[test]
fn a_snapshot_written_under_another_key_does_not_open() {
    // The same operations under a different store key: a snapshot that is
    // whole and consistent in itself, and that the store key cannot open.
    let mut other = FakeHost::new().with_dir("data").with_file("data/log", "");
    let ops = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        st.snapshot_after(0, 0)
        let _ = st.put("k1", Item(name: "k1", qty: 1))
        let _ = st.put("k2", Item(name: "k2", qty: 2))
        let _ = st.put("k3", Item(name: "k3", qty: 3))
        let _ = st.delete("k2")
        let _ = st.snapshot()
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    let src = program(ops).replace("\"store key\"", "\"another key\"");
    let out = run_interpreted(&mut other, &src, &[]);
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    let foreign = snapshot_of(&other);
    assert_eq!(foreign.lines().count(), 3);
    let host = new_world();
    let mut replayed = with_snapshot(&host, &foreign);
    let out = stdout(&mut replayed, SHOW);
    assert!(
        out.starts_with("S0032 1 store: corrupt snapshot: line 1: it does not open"),
        "{out}"
    );
    assert!(!out.contains("k1="), "no partial data: {out}");
}
