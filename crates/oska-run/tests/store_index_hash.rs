// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s declared in-memory hash index (#1092, spec #1045, ADR
//! 0040). An indexed query returns the same records as a scan (a
//! differential test), an index never returns a record that a read would
//! hide or label differently, and an index is rebuilt on open and never
//! written, so a damaged file cannot make it lie. Each program runs on the
//! interpreter and natively (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted};
use oska_run::FakeHost;
use std::sync::OnceLock;

/// `main` with `io`, `read` and `dir` on `/data`, `key`, an untrusted
/// codec `codec` and a validating one `vcodec`; `body` runs inside it.
fn program(body: &str) -> String {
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

fn name_of(i: Item) -> Untrusted<String> {{ i.name }}

fn qty_of(i: Item) -> Int {{ i.qty }}

// The rows as one line: the keys and labels, each as `key:trust`, in the
// order given.
fn line(tag: String, result: Result<List<store.Row<Item>>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(rows) => {{
            var out: Untrusted<String> = "{{tag}}:"
            for row in rows {{
                let trust = if row.label.is_trusted() {{ "t" }} else {{ "u" }}
                out = "{{out}} {{row.key}}:{{trust}}"
            }}
            out
        }}
        Err(e) => {{
            let why = e.message()
            let text: Untrusted<String> = "{{tag}}: {{why}}"
            text
        }}
    }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("index key".to_bytes())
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

/// `body` on the interpreter, its check kept for the next run of the same text
/// in the test.
fn run_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too: a native build of each distinct program is
/// slow, so only the test of the index against the scan uses it.
fn run_differential_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Put four records through the untrusted codec, one more through the
/// validating one, then change `b` and delete `c`.
const WRITE: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3))
        let _ = st.put("b", Item(name: "pen", qty: 5))
        let _ = st.put("c", Item(name: "ink", qty: 3))
        let _ = st.put("d", Item(name: "pad", qty: 9))
        let _ = st.put("b", Item(name: "ink", qty: 5))
        let _ = st.delete("c")
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    let r2 = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("e", Item(name: "pen", qty: 3))
        "done"
    })
    match r2 {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

/// `body` for a store made before checkpoints, which a hand-made log is: no
/// marker and no checkpoint, so it opens without the capability.
fn unprotected(body: &str) -> String {
    body.replace(
        "store.open(read, dir, key, codec, cp, ",
        "store.open_unprotected(read, dir, key, codec, ",
    )
}

/// The store `WRITE` makes, built once for the file: every put of a
/// protected store signs, which the interpreter does slowly, and the tests
/// only read it or copy what it wrote.
fn written() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = FakeHost::new().with_dir("data").with_dir("cp");
        assert_eq!(run_with(&mut host, WRITE), "done\ndone\n");
        // The lock file stays where the first run left it, as in a store
        // that was opened before.
        [
            "data/log",
            "data/protected",
            "data/.oska-lock",
            "cp/checkpoint",
        ]
        .into_iter()
        .filter_map(|name| host.file(name).map(|text| (name, text.to_string())))
        .collect()
    });
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    for (name, text) in files {
        host = host.with_file(name, text);
    }
    host
}

/// Print `line` for the indexed scan and for the scan with the same
/// condition, inside a body that runs where `io` is not visible: the
/// store's body is `cap fn`, so it collects lines in a list that it
/// returns.
fn collect(inner: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        st.index_text("name", name_of)
        st.index_int("qty", qty_of)
        var out: List<Untrusted<String>> = []
{inner}
        out
    }})
    match r {{
        Ok(lines) => {{
            for l in lines {{
                io.println(l)?
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn sorted(line: &str) -> String {
    let (tag, rest) = line.split_once(':').expect("tag");
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    words.sort_unstable();
    format!("{tag}: {}", words.join(" "))
}

#[test]
fn an_indexed_text_query_returns_the_same_records_as_a_scan() {
    let mut host = written();
    for (n, v) in ["pen", "ink", "pad", "nothing", ""].into_iter().enumerate() {
        let inner = format!(
            r#"        out.push(line("idx", st.scan_text("name", "{v}", store.Query.all(), 10)))
        out.push(line("scan", st.scan(store.Query.all().text_eq(name_of, "{v}"), 10)))"#
        );
        // The first value also runs natively: the others differ in a word.
        let out = if n == 0 {
            run_differential_with(&mut host, &collect(&inner))
        } else {
            run_with(&mut host, &collect(&inner))
        };
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{v}: {out}");
        assert_eq!(
            sorted(lines[0]).replacen("idx", "x", 1),
            sorted(lines[1]).replacen("scan", "x", 1),
            "{v}: {out}"
        );
    }
    // The records themselves, after a replaced name and a delete.
    let inner = r#"        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))
        out.push(line("ink", st.scan_text("name", "ink", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(sorted(out.lines().next().expect("a line")), "pen: a:u e:t");
    assert_eq!(out.lines().nth(1).expect("a line"), "ink: b:u");
}

#[test]
fn an_indexed_int_query_returns_the_same_records_as_a_scan() {
    let mut host = written();
    for n in [3, 5, 9, 4, -1] {
        let inner = format!(
            r#"        out.push(line("idx", st.scan_int("qty", {n}, store.Query.all(), 10)))
        out.push(line("scan", st.scan(store.Query.all().int_eq(qty_of, {n}), 10)))"#
        );
        let out = run_with(&mut host, &collect(&inner));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            sorted(lines[0]).replacen("idx", "x", 1),
            sorted(lines[1]).replacen("scan", "x", 1),
            "{n}: {out}"
        );
    }
}

#[test]
fn an_index_follows_a_put_a_replacement_and_a_delete_in_the_same_open() {
    let mut host = written();
    let inner = r#"        let _ = st.put("f", Item(name: "pen", qty: 1))
        let _ = st.put("a", Item(name: "cap", qty: 3))
        let _ = st.delete("e")
        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))
        out.push(line("cap", st.scan_text("name", "cap", store.Query.all(), 10)))
        out.push(line("q3", st.scan_int("qty", 3, store.Query.all(), 10)))
        let _ = st.delete("f")
        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(out, "pen: f:u\ncap: a:u\nq3: a:u\npen:\n", "{out}");
}

#[test]
fn an_indexed_query_applies_the_rest_of_the_query_and_the_budget() {
    let mut host = written();
    let inner = r#"        out.push(line("and", st.scan_text("name", "pen", store.Query.all().int_ge(qty_of, 4), 10)))
        out.push(line("none", st.scan_text("name", "pen", store.Query.all().int_ge(qty_of, 100), 10)))
        out.push(line("budget", st.scan_text("name", "pen", store.Query.all(), 1)))
        out.push(line("fits", st.scan_text("name", "ink", store.Query.all(), 1)))
        out.push(line("missing", st.scan_text("nope", "pen", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(
        out,
        "and:\nnone:\n\
         budget: store: scan over budget: 2 live records, budget 1\n\
         fits: b:u\n\
         missing: store: no index named nope\n"
    );
}

#[test]
fn an_indexed_row_has_the_label_a_scan_row_has() {
    // `e` was written through the validating codec, so it is trusted; the
    // others are not. The index gives each its stored label.
    let mut host = written();
    let inner = r#"        out.push(line("idx", st.scan_text("name", "pen", store.Query.all(), 10)))
        out.push(line("scan", st.scan(store.Query.all().text_eq(name_of, "pen"), 10)))
        let narrow = st.read_only()
        out.push(line("ro", narrow.scan_text("name", "pen", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    let lines: Vec<String> = out.lines().map(sorted).collect();
    assert_eq!(lines[0], "idx: a:u e:t");
    assert_eq!(lines[1], "scan: a:u e:t");
    assert_eq!(lines[2], "ro: a:u e:t");
}

#[test]
fn an_index_never_returns_a_deleted_or_replaced_record() {
    // The attack: a record that a read hides (deleted, or no longer under
    // that value) must not come back through a stale index entry, after a
    // restart too.
    let mut host = written();
    let inner = r#"        let _ = st.delete("a")
        let _ = st.put("e", Item(name: "gone", qty: 0))
        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))
        out.push(line("scan", st.scan(store.Query.all().text_eq(name_of, "pen"), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(out, "pen:\nscan:\n");
    let reopened = r#"        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))
        out.push(line("gone", st.scan_text("name", "gone", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(reopened));
    assert_eq!(out, "pen:\ngone: e:u\n");
}

#[test]
fn an_index_is_rebuilt_on_open_and_never_written() {
    let mut host = written();
    let before: Vec<String> = host
        .files_under("data")
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    let inner =
        r#"        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))"#;
    let first = run_with(&mut host, &collect(inner));
    // A second open that declares no index has none to ask.
    let bare = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        line("pen", st.scan_text("name", "pen", store.Query.all(), 10))
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        run_with(&mut host, bare),
        "pen: store: no index named name\n"
    );
    // A third open that declares it again gives the same rows as the first.
    assert_eq!(run_with(&mut host, &collect(inner)), first);
    let after: Vec<String> = host
        .files_under("data")
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    // Only the log and the lock live in the directory; no index file, and
    // the log is the one that was written.
    assert_eq!(before, after);
    assert!(
        host.files_under("data")
            .keys()
            .all(|k| k == "log" || k == "protected" || k == ".oska-lock"),
        "{after:?}"
    );
}

#[test]
fn a_damaged_file_cannot_make_an_index_lie() {
    // A record changed in the log fails the open, so no index is built
    // from it; a torn last line is dropped, and the index is built from the
    // records that remain.
    let host = written();
    let log = host.file("data/log").expect("log").to_string();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 7);

    let mut flipped = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    let tampered = flipped[0].replacen("1", "2", 1);
    assert_ne!(tampered, flipped[0]);
    flipped[0] = tampered;
    let mut damaged = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &format!("{}\n", flipped.join("\n")));
    let inner =
        r#"        out.push(line("pen", st.scan_text("name", "pen", store.Query.all(), 10)))"#;
    let out = run_with(&mut damaged, &unprotected(&collect(inner)));
    assert!(out.starts_with("store: corrupt log:"), "{out}");
    assert!(!out.contains(":u"), "{out}");

    // The last record, `put e`, is cut short: a torn write. The index is
    // built from the first six records and does not hold `e`.
    let cut = &lines[6][..lines[6].len() / 2];
    let torn_log = format!("{}\n{cut}", lines[..6].join("\n"));
    let mut torn = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &torn_log);
    let out = run_with(&mut torn, &unprotected(&collect(inner)));
    assert_eq!(sorted(out.lines().next().expect("a line")), "pen: a:u");
}
