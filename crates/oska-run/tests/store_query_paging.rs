// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `order_by_int`, `order_by_text` and `scan_page` (#1091, spec
//! #1045, ADR 0040): a query can be ordered, a page holds at most `limit`
//! rows and carries a cursor for the next, pages are stable while the store
//! does not change, and a query or a limit over its budget is a typed error
//! with no rows. Each program runs on the interpreter and natively
//! (`common/mod.rs`). `golden/store_query_paging.txt` holds the output of a
//! whole paged walk.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted};
use oska_run::FakeHost;
use std::sync::OnceLock;

/// `main` with `io`, `read` and `dir` on `/data`, `key` and `codec`; `body`
/// runs inside it.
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

fn keys(rows: List<store.Row<Item>>) -> Untrusted<String> {{
    var out: Untrusted<String> = ""
    for row in rows {{
        out = "{{out}} {{row.key}}"
    }}
    out
}}

// Every page of `q`, `limit` rows at a time, one line per page.
fn walk(io: Stdout, rd: store.Reader<Item>, q: store.Query<Item>, budget: Int, limit: Int) -> Result<(), IoError> {{
    var after: Option<store.Cursor> = None
    var go = true
    while go {{
        match rd.scan_page(q, budget, limit, after) {{
            Ok(page) => {{
                let n = page.rows.len()
                let ks = keys(page.rows)
                io.println("page {{n}}:{{ks}}")?
                match page.next {{
                    Some(c) => {{ after = Some(c) }}
                    None => {{ go = false }}
                }}
            }}
            Err(e) => {{
                io.println(e.message())?
                go = false
            }}
        }}
    }}
    Ok(())
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("paging key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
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
/// slow, so only the test of the order uses it.
fn run_differential_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Seven records written in the order `a` to `g`, with `d` deleted after:
/// `qty` ties for `b`/`e` (5) and `a`/`f` (3).
const WRITE: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3))
        let _ = st.put("b", Item(name: "ink", qty: 5))
        let _ = st.put("c", Item(name: "pad", qty: 9))
        let _ = st.put("d", Item(name: "tmp", qty: 2))
        let _ = st.put("e", Item(name: "cap", qty: 5))
        let _ = st.put("f", Item(name: "pin", qty: 3))
        let _ = st.put("g", Item(name: "gum", qty: 1))
        let _ = st.delete("d")
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

/// The store `WRITE` makes, built once for the file: every put of a
/// protected store signs, which the interpreter does slowly, and the tests
/// only read it.
fn written() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = FakeHost::new().with_dir("data").with_dir("cp");
        assert_eq!(run_with(&mut host, WRITE), "done\n");
        ["data/log", "data/protected", "cp/checkpoint"]
            .into_iter()
            .map(|name| (name, host.file(name).expect("a file").to_string()))
            .collect()
    });
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    for (name, text) in files {
        host = host.with_file(name, text);
    }
    host
}

/// Walk `query` on a reader with `budget` and `limit`.
fn walked(query: &str, budget: i64, limit: i64) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(rd) => {{
            let q: store.Query<Item> = {query}
            walk(io, rd, q, {budget}, {limit})?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

const BY_QTY: &str = "store.Query.all().order_by_int(|i: Item| i.qty, false)";

#[test]
fn rows_come_back_in_the_queries_order_and_ties_keep_write_order() {
    let mut host = written();
    let cases = [
        (BY_QTY, "page 6: g a f b e c\n"),
        (
            "store.Query.all().order_by_int(|i: Item| i.qty, true)",
            "page 6: c b e a f g\n",
        ),
        (
            "store.Query.all().order_by_text(|i: Item| i.name, false)",
            "page 6: e g b c a f\n",
        ),
        (
            "store.Query.all().order_by_text(|i: Item| i.name, true)",
            "page 6: f a c b g e\n",
        ),
        // Conditions and `or`/`not` keep the order; the last order wins.
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 3).order_by_int(|i: Item| i.qty, true)",
            "page 5: c b e a f\n",
        ),
        (
            "store.Query.all().order_by_int(|i: Item| i.qty, true).order_by_int(|i: Item| i.qty, false)",
            "page 6: g a f b e c\n",
        ),
        (
            "store.Query.all().int_eq(|i: Item| i.qty, 9).or(store.Query.all().int_eq(|i: Item| i.qty, 1)).order_by_int(|i: Item| i.qty, false)",
            "page 2: g c\n",
        ),
    ];
    for (n, (query, want)) in cases.into_iter().enumerate() {
        // The first query also runs natively: the others differ in a clause.
        let got = if n == 0 {
            run_differential_with(&mut host, &walked(query, 10, 10))
        } else {
            run_with(&mut host, &walked(query, 10, 10))
        };
        assert_eq!(got, want, "{query}");
    }
}

#[test]
fn a_page_never_has_more_rows_than_the_limit_and_pages_join_to_the_whole() {
    let mut host = written();
    for limit in 1..=7 {
        let out = run_with(&mut host, &walked(BY_QTY, 10, limit));
        let mut joined = Vec::new();
        for line in out.lines() {
            let (head, keys) = line.split_once(':').expect(line);
            let n: i64 = head
                .strip_prefix("page ")
                .expect("page head")
                .parse()
                .expect("count");
            let ks: Vec<&str> = keys.split_whitespace().collect();
            assert_eq!(ks.len() as i64, n, "{out}");
            assert!(n >= 1 && n <= limit, "limit {limit}: {out}");
            joined.extend(ks.iter().map(|k| k.to_string()));
        }
        assert_eq!(joined, ["g", "a", "f", "b", "e", "c"], "limit {limit}");
        // Only the last page may be short.
        let counts: Vec<usize> = out
            .lines()
            .map(|l| l.split_whitespace().count() - 2)
            .collect();
        let short = counts.iter().rev().skip(1).any(|n| (*n as i64) < limit);
        assert!(!short, "limit {limit}: {out}");
    }
}

#[test]
fn pages_are_stable_while_the_store_does_not_change() {
    let mut host = written();
    let first = run_with(&mut host, &walked(BY_QTY, 10, 2));
    let second = run_with(&mut host, &walked(BY_QTY, 10, 2));
    assert_eq!(first, second);
    // A writer's scan pages the same as a reader's (and the first page is
    // the head of the ordered rows).
    let writer = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        let q: store.Query<Item> = store.Query.all().order_by_int(|i: Item| i.qty, false)
        match s.scan_page(q, 10, 2, None) {
            Ok(page) => {
                let ks = keys(page.rows)
                "{ks}"
            }
            Err(e) => "failed"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, writer), " g a\n");
}

#[test]
fn a_query_over_its_budget_is_a_typed_error_with_no_rows() {
    let mut host = written();
    // Six live records, a budget of five: the scan fails before any page.
    assert_eq!(
        run_with(&mut host, &walked(BY_QTY, 5, 2)),
        "store: scan over budget: 6 live records, budget 5\n"
    );
    // A limit of 0, a negative limit and a limit over the budget fail too.
    for (budget, limit) in [(10, 0), (10, -1), (4, 5)] {
        let out = run_with(&mut host, &walked(BY_QTY, budget, limit));
        assert_eq!(
            out,
            format!("store: scan over budget: {limit} live records, budget {budget}\n")
        );
    }
    // The error is a `StoreError.Budget`, so a program can match on it.
    let body = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            match rd.scan_page(store.Query.all(), 1, 1, None) {
                Ok(page) => io.println("rows")?
                Err(store.StoreError.Budget(_, _)) => io.println("budget")?
                Err(_) => io.println("other")?
            }
        }
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, body), "budget\n");
}

#[test]
fn a_paged_walk_matches_its_golden_file() {
    let mut host = written();
    let mut out = String::new();
    for (name, query) in [
        ("qty ascending", BY_QTY),
        (
            "name descending",
            "store.Query.all().order_by_text(|i: Item| i.name, true)",
        ),
        ("no order", "store.Query.all()"),
    ] {
        out.push_str(&format!("== {name}, limit 4\n"));
        out.push_str(&run_with(&mut host, &walked(query, 10, 4)));
    }
    out.push_str("== over budget\n");
    out.push_str(&run_with(&mut host, &walked(BY_QTY, 3, 2)));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/store_query_paging.txt");
    if std::env::var_os("OSKA_BLESS").is_some() {
        std::fs::write(&path, &out).expect("write golden");
    }
    let want = std::fs::read_to_string(&path).expect("golden file");
    assert_eq!(out, want);
}
