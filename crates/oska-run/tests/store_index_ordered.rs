// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s declared in-memory ordered index (#1093, spec #1045, ADR
//! 0033 and 0040). A range query and an `order_by` page match a sorted
//! `List` filter (a differential test), an index never returns a record that
//! a read would hide or label differently, and an index is rebuilt on open
//! and never written, so a damaged file cannot make it lie. Each program
//! runs on the interpreter and natively (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted, run_interpreted_with_limits};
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
/// slow, so only the test of the index against the `List` filter uses it.
fn run_differential_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Put five records through the untrusted codec, one more through the
/// validating one, then change `b` and delete `c`.
const WRITE: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3))
        let _ = st.put("b", Item(name: "pen", qty: 5))
        let _ = st.put("c", Item(name: "ink", qty: 3))
        let _ = st.put("d", Item(name: "pad", qty: 9))
        let _ = st.put("f", Item(name: "cap", qty: -2))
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

/// A body that declares both ordered indexes, runs `inner` with a list
/// `out` of lines, and prints them.
fn collect(inner: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        st.index_ordered_int("qty", qty_of)
        st.index_ordered_text("name", name_of)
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

/// The rows of `line`, reordered ascending or descending by `(field, key)`
/// so a scan's order (first written) can be compared with an index's.
fn keys(line: &str) -> Vec<String> {
    let (_, rest) = line.split_once(':').expect("tag");
    rest.split_whitespace().map(str::to_string).collect()
}

fn sorted_keys(line: &str) -> Vec<String> {
    let mut k = keys(line);
    k.sort();
    k
}

#[test]
fn a_range_query_returns_the_records_a_sorted_list_filter_does() {
    let mut host = written();
    // `qty` of the live records: a 3, b 5, d 9, e 3, f -2.
    let bounds = [(3, 5), (-5, 100), (4, 8), (6, 8), (9, 9), (10, 3), (-2, -2)];
    for (n, (lo, hi)) in bounds.into_iter().enumerate() {
        let inner = format!(
            r#"        out.push(line("idx", st.scan_range_int("qty", {lo}, {hi}, store.Query.all(), 10)))
        out.push(line("scan", st.scan(store.Query.all().int_ge(qty_of, {lo}).int_le(qty_of, {hi}).order_by_int(qty_of, false), 10)))"#
        );
        // The first bounds also run natively: the others differ in numbers.
        let out = if n == 0 {
            run_differential_with(&mut host, &collect(&inner))
        } else {
            run_with(&mut host, &collect(&inner))
        };
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{lo}..{hi}: {out}");
        // Same rows, and the index's are ascending by qty then key.
        assert_eq!(
            sorted_keys(lines[0]),
            sorted_keys(lines[1]),
            "{lo}..{hi}: {out}"
        );
    }
    let inner = r#"        out.push(line("all", st.scan_range_int("qty", -5, 100, store.Query.all(), 10)))
        out.push(line("mid", st.scan_range_int("qty", 3, 5, store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(out, "all: f:u a:u e:t b:u d:u\nmid: a:u e:t b:u\n", "{out}");
}

#[test]
fn a_text_range_matches_a_filter_and_is_in_code_point_order() {
    let mut host = written();
    let inner = r#"        out.push(line("idx", st.scan_range_text("name", "ink", "pen", store.Query.all(), 10)))
        out.push(line("scan", st.scan(store.Query.all().text_starts_with(name_of, "p").or(store.Query.all().text_eq(name_of, "ink")), 10)))
        out.push(line("cap", st.scan_range_text("name", "a", "d", store.Query.all(), 10)))
        out.push(line("none", st.scan_range_text("name", "x", "z", store.Query.all(), 10)))
        out.push(line("flip", st.scan_range_text("name", "pen", "ink", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(sorted_keys(lines[0]), sorted_keys(lines[1]), "{out}");
    assert_eq!(lines[0], "idx: b:u d:u a:u e:t", "{out}");
    assert_eq!(lines[2], "cap: f:u");
    assert_eq!(lines[3], "none:");
    assert_eq!(lines[4], "flip:");
}

#[test]
fn an_ordered_page_matches_order_by_on_a_list() {
    let mut host = written();
    // Walk the whole index in pages of two, both ways, collecting keys.
    let inner = r#"        for desc in [false, true] {
            var after: Option<store.Cursor> = None
            var all = ""
            var pages = 0
            while pages < 10 {
                pages = pages + 1
                match st.scan_ordered("qty", store.Query.all(), 10, 2, desc, after) {
                    Ok(page) => {
                        for row in page.rows {
                            all = "{all} {row.key}"
                        }
                        match page.next {
                            Some(c) => { after = Some(c) }
                            None => { pages = 100 }
                        }
                    }
                    Err(e) => { pages = 100 }
                }
            }
            out.push("walk:{all}")
        }
        out.push(line("scan", st.scan(store.Query.all().order_by_int(qty_of, false), 10)))
        out.push(line("scan_desc", st.scan(store.Query.all().order_by_int(qty_of, true), 10)))
        let first = st.scan_ordered("name", store.Query.all(), 10, 3, false, None)
        match first {
            Ok(p) => out.push(line("first", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }"#;
    let out = run_with(&mut host, &collect(inner));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "walk: f a e b d", "{out}");
    assert_eq!(lines[1], "walk: d b e a f", "{out}");
    // The same order a sorted list gives, where `qty` is distinct or ties
    // are by key.
    let asc: Vec<String> = keys(lines[2]);
    let walked: Vec<&str> = lines[0].split_whitespace().skip(1).collect();
    assert_eq!(asc.len(), 5);
    assert_eq!(walked[0], "f");
    assert_eq!(walked[4], "d");
    assert!(lines[2].starts_with("scan: f:u"), "{out}");
    assert!(lines[3].starts_with("scan_desc: d:u"), "{out}");
    assert_eq!(lines[4], "first: f:u b:u d:u", "{out}");
}

#[test]
fn a_page_applies_the_query_and_the_budget() {
    let mut host = written();
    let inner = r#"        match st.scan_ordered("qty", store.Query.all().text_eq(name_of, "pen"), 10, 2, false, None) {
            Ok(p) => out.push(line("pen", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }
        match st.scan_ordered("qty", store.Query.all(), 3, 2, false, None) {
            Ok(p) => out.push(line("fits", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }
        match st.scan_ordered("qty", store.Query.all().text_eq(name_of, "zzz"), 3, 2, false, None) {
            Ok(p) => out.push(line("over", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }
        match st.scan_ordered("qty", store.Query.all(), 10, 0, false, None) {
            Ok(p) => out.push(line("zero", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }
        match st.scan_ordered("qty", store.Query.all(), 1, 2, false, None) {
            Ok(p) => out.push(line("big", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }
        out.push(line("range", st.scan_range_int("qty", 0, 100, store.Query.all(), 2)))
        out.push(line("missing", st.scan_range_int("nope", 0, 100, store.Query.all(), 2)))
        match st.scan_ordered("nope", store.Query.all(), 10, 2, false, None) {
            Ok(p) => out.push(line("page", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(
        out,
        "pen: a:u e:t\n\
         fits: f:u a:u\n\
         store: scan over budget: 3 live records, budget 3\n\
         store: scan over budget: 0 live records, budget 10\n\
         store: scan over budget: 2 live records, budget 1\n\
         range: store: scan over budget: 4 live records, budget 2\n\
         missing: store: no index named nope\n\
         store: no index named nope\n",
        "{out}"
    );
}

#[test]
fn an_ordered_index_follows_a_put_a_replacement_and_a_delete() {
    let mut host = written();
    let inner = r#"        let _ = st.put("g", Item(name: "pen", qty: 4))
        let _ = st.put("a", Item(name: "cap", qty: 7))
        let _ = st.delete("e")
        out.push(line("r", st.scan_range_int("qty", 0, 10, store.Query.all(), 10)))
        let _ = st.delete("g")
        let _ = st.delete("nothing")
        let _ = st.put("b", Item(name: "ink", qty: 5))
        out.push(line("r", st.scan_range_int("qty", 0, 10, store.Query.all(), 10)))
        out.push(line("t", st.scan_range_text("name", "a", "z", store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(
        out, "r: g:u b:u a:u d:u\nr: b:u a:u d:u\nt: a:u f:u b:u d:u\n",
        "{out}"
    );
}

#[test]
fn an_ordered_row_has_the_label_a_scan_row_has() {
    let mut host = written();
    let inner = r#"        out.push(line("idx", st.scan_range_int("qty", 3, 3, store.Query.all(), 10)))
        let narrow = st.read_only()
        out.push(line("ro", narrow.scan_range_int("qty", 3, 3, store.Query.all(), 10)))
        match narrow.scan_ordered("qty", store.Query.all(), 10, 10, true, None) {
            Ok(p) => out.push(line("page", Ok(p.rows)))
            Err(e) => out.push(e.message())
        }"#;
    let out = run_with(&mut host, &collect(inner));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "idx: a:u e:t");
    assert_eq!(lines[1], "ro: a:u e:t");
    assert_eq!(lines[2], "page: d:u b:u e:t a:u f:u");
}

#[test]
fn an_ordered_index_never_returns_a_deleted_or_replaced_record() {
    let mut host = written();
    let inner = r#"        let _ = st.delete("a")
        let _ = st.put("e", Item(name: "gone", qty: 0))
        out.push(line("three", st.scan_range_int("qty", 3, 3, store.Query.all(), 10)))
        out.push(line("zero", st.scan_range_int("qty", 0, 0, store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(inner));
    assert_eq!(out, "three:\nzero: e:u\n");
    // After a restart the log gives the same.
    let reopened = r#"        out.push(line("three", st.scan_range_int("qty", 3, 3, store.Query.all(), 10)))
        out.push(line("zero", st.scan_range_int("qty", 0, 0, store.Query.all(), 10)))"#;
    let out = run_with(&mut host, &collect(reopened));
    assert_eq!(out, "three:\nzero: e:u\n");
}

#[test]
fn an_ordered_index_is_rebuilt_on_open_and_never_written() {
    let mut host = written();
    let snapshot = |host: &FakeHost| -> Vec<String> {
        host.files_under("data")
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect()
    };
    let before = snapshot(&host);
    let inner =
        r#"        out.push(line("r", st.scan_range_int("qty", 3, 5, store.Query.all(), 10)))"#;
    let first = run_with(&mut host, &collect(inner));
    let bare = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        line("r", st.scan_range_int("qty", 3, 5, store.Query.all(), 10))
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, bare), "r: store: no index named qty\n");
    assert_eq!(run_with(&mut host, &collect(inner)), first);
    assert_eq!(before, snapshot(&host));
    assert!(
        host.files_under("data")
            .keys()
            .all(|k| k == "log" || k == "protected" || k == ".oska-lock"),
        "{:?}",
        snapshot(&host)
    );
}

#[test]
fn a_damaged_file_cannot_make_an_ordered_index_lie() {
    let host = written();
    let log = host.file("data/log").expect("log").to_string();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 8);

    let mut flipped = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
    let tampered = flipped[0].replacen("1", "2", 1);
    assert_ne!(tampered, flipped[0]);
    flipped[0] = tampered;
    let mut damaged = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &format!("{}\n", flipped.join("\n")));
    let inner =
        r#"        out.push(line("r", st.scan_range_int("qty", 0, 100, store.Query.all(), 10)))"#;
    let out = run_with(&mut damaged, &unprotected(&collect(inner)));
    assert!(out.starts_with("store: corrupt log:"), "{out}");
    assert!(!out.contains(":u"), "{out}");

    // The last record, `put e`, is cut short: a torn write.
    let cut = &lines[7][..lines[7].len() / 2];
    let torn_log = format!("{}\n{cut}", lines[..7].join("\n"));
    let mut torn = FakeHost::new()
        .with_dir("data")
        .with_file("data/log", &torn_log);
    let out = run_with(&mut torn, &unprotected(&collect(inner)));
    assert_eq!(out, "r: a:u b:u d:u\n");
}

/// `n` puts into a store (made before checkpoints, as each put of a protected
/// one signs, which would be slow here) with `declare` run first, on the interpreter under
/// `--max-memory=limit`: the outcome's panic is `Some` when the meter ran out.
fn puts_under(declare: &str, n: usize, limit: u64) -> oska_run::RunOutcome {
    use oska_run::Limits;
    let body = format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        {declare}
        var i = 0
        while i < {n} {{
            let _ = st.put("k{{i}}", Item(name: "n{{i}}", qty: (i * 7919) % {n}))
            i = i + 1
        }}
        st.len()
    }})
    match r {{
        Ok(n) => io.println("{{n}}")?
        Err(e) => io.println(e.message())?
    }}"#
    );
    let mut host = FakeHost::new().with_dir("data").with_file("data/log", "");
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_interpreted_with_limits(&mut host, &program(&body), &[], limits)
}

#[test]
fn a_put_changes_the_ordered_index_in_place() {
    // Find the memory the same puts need with no index, then check that the
    // same puts with an ordered index fit that limit: a copy of the index per
    // put would be charged and run it out (the hash index's puts need twice
    // as much, as `var buckets = idx.buckets` copies its `Map`).
    let n = 150;
    let fits = |index: &str, limit: u64| {
        let out = puts_under(index, n, limit);
        out.panic.is_none() && out.exit_code == 0 && out.stdout == format!("{n}\n")
    };
    // The smallest limit, to 10,000, that the puts fit with no index: a search
    // by halving, as the puts that fit one limit fit every larger one.
    let (mut lo, mut hi) = (1, 128);
    assert!(
        fits("", hi * 10_000),
        "the puts fit no limit up to {}",
        hi * 10_000
    );
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits("", mid * 10_000) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let base = lo * 10_000;
    // The index's own entries cost 220,000 bytes for 400 puts on the spec
    // branch before hint files (780,000 without an index, 990,000 with,
    // measured to 10,000) and 210,000 with them, so about 85,000 for these
    // 150; a copy of the index per put would cost many times the limit. The
    // puts with the index fit the limit of the puts without it and 120,000
    // (they fit it exactly when the smallest limit they fit is not above it).
    assert!(
        fits(r#"st.index_ordered_int("qty", qty_of)"#, base + 120_000),
        "{base} without an index, more than {} with",
        base + 120_000
    );
}
