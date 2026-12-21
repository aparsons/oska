// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `explain` (#1129, spec #1074): it says how a query would
//! run (the access, the index, the conditions, the estimate of records
//! read, the budget) without running it. It reads no record body (it works
//! from counts in memory, so a reader on demand reads no file), writes nothing (the
//! files are byte-equal after), has a bounded output (`golden/store_explain.txt`),
//! and reports a query over its budget as the error the scan would give.
//! Each program runs on the interpreter, and one natively (`common/mod.rs`).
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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("explain key".to_bytes())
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

/// `body` on the interpreter.
fn run_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same, and natively too.
fn run_differential_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Six live records (`d` deleted), `name` and `qty` indexed in the writer's open.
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

const FILES: [&str; 3] = ["data/log", "data/protected", "cp/checkpoint"];

/// The store `WRITE` makes, built once for the file.
fn written() -> FakeHost {
    static CONTENT: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    let files = CONTENT.get_or_init(|| {
        let mut host = FakeHost::new().with_dir("data").with_dir("cp");
        assert_eq!(run_with(&mut host, WRITE), "done\n");
        FILES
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

fn snapshot_of(host: &FakeHost) -> Vec<String> {
    FILES
        .into_iter()
        .map(|name| host.file(name).expect("a file").to_string())
        .collect()
}

/// Explain `query` on a reader, with `budget`.
fn explained(reader: &str, query: &str, budget: i64) -> String {
    format!(
        r#"    match {reader} {{
        Ok(rd) => {{
            let q: store.Query<Item> = {query}
            io.println(rd.explain(q, {budget}).line())?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Explain through an index in a writer's open.
fn explained_index(call: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        st.index_text("name", |i: Item| i.name)
        st.index_int("qty", |i: Item| i.qty)
        let q: store.Query<Item> = store.Query.all().int_ge(|i: Item| i.qty, 3)
        let out: Untrusted<String> = st.{call}.line()
        out
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

const READ: &str = "store.read_protected(read, key, codec, cp)";
const ON_DEMAND: &str = "store.read_large_protected(read, key, codec, cp)";

#[test]
fn explain_says_how_a_scan_would_run() {
    let mut host = written();
    let all = explained(READ, "store.Query.all()", 10);
    assert_eq!(
        run_differential_with(&mut host, &all),
        "plan: scan; index none; conditions 0; ordered no; estimate 6 of budget 10; ok\n"
    );
    let two = explained(
        READ,
        "store.Query.all().int_ge(|i: Item| i.qty, 3).order_by_int(|i: Item| i.qty, true)",
        6,
    );
    assert_eq!(
        run_differential_with(&mut host, &two),
        "plan: scan; index none; conditions 1; ordered yes; estimate 6 of budget 6; ok\n"
    );
}

#[test]
fn explain_writes_nothing_and_reads_no_body_on_demand() {
    let mut host = written();
    let before = snapshot_of(&host);
    // A reader that reads values on demand explains too, from the counts
    // it keeps in memory.
    let got = run_differential_with(&mut host, &explained(ON_DEMAND, "store.Query.all()", 10));
    assert_eq!(
        got,
        "plan: scan; index none; conditions 0; ordered no; estimate 6 of budget 10; ok\n"
    );
    assert_eq!(snapshot_of(&host), before, "explain wrote a file");
    // A writer's explain writes nothing either: the files are as an open
    // that explains nothing leaves them.
    let control = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| { "none" })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    run_differential_with(&mut host, control);
    let idle = snapshot_of(&host);
    let mut host = written();
    run_differential_with(
        &mut host,
        &explained_index("explain_text(\"name\", \"pen\", q, 10)"),
    );
    assert_eq!(snapshot_of(&host), idle, "a writer's explain wrote a file");
}

#[test]
fn an_indexed_explain_counts_the_candidates_of_the_index() {
    let mut host = written();
    let cases = [
        (
            "explain_text(\"name\", \"pen\", q, 10)",
            "plan: index; index name; conditions 1; ordered no; estimate 1 of budget 10; ok\n",
        ),
        (
            "explain_int(\"qty\", 5, q, 10)",
            "plan: index; index qty; conditions 1; ordered no; estimate 2 of budget 10; ok\n",
        ),
        (
            "explain_int(\"qty\", 5, q, 1)",
            "plan: index; index qty; conditions 1; ordered no; estimate 2 of budget 1; fails S0006\n",
        ),
        (
            "explain_text(\"name\", \"nobody\", q, 10)",
            "plan: index; index name; conditions 1; ordered no; estimate 0 of budget 10; ok\n",
        ),
        (
            "explain_text(\"nope\", \"pen\", q, 10)",
            "plan: index; index nope; conditions 1; ordered no; estimate 0 of budget 10; fails S0031\n",
        ),
    ];
    for (call, want) in cases {
        assert_eq!(
            run_differential_with(&mut host, &explained_index(call)),
            want,
            "{call}"
        );
    }
}

#[test]
fn a_query_over_its_budget_is_reported_as_the_scan_would_fail() {
    let mut host = written();
    let got = run_differential_with(&mut host, &explained(READ, "store.Query.all()", 5));
    assert_eq!(
        got,
        "plan: scan; index none; conditions 0; ordered no; estimate 6 of budget 5; fails S0006\n"
    );
    // The scan fails with the error the plan names, with the same counts.
    let body = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let plan = rd.explain(store.Query.all(), 5)
            let planned = match plan.would_fail {
                Some(e) => e.message()
                None => "ok"
            }
            let ran = match rd.scan(store.Query.all(), 5) {
                Ok(rows) => "ok"
                Err(e) => e.message()
            }
            let same = if planned == ran { "true" } else { "false" }
            io.println("{same} {planned}")?
        }
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        run_differential_with(&mut host, body),
        "true store: scan over budget: 6 live records, budget 5\n"
    );
}

#[test]
fn explain_has_a_bounded_json_form() {
    let mut host = written();
    let body = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let j = rd.explain(store.Query.all(), 5).to_json()
            io.println(json.encode(j))?
        }
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        run_differential_with(&mut host, body),
        "{\"access\":\"scan\",\"index\":\"none\",\"budget\":5,\"estimate\":6,\"conditions\":0,\"ordered\":false,\"would_fail\":\"S0006\"}\n"
    );
}

#[test]
fn explain_shows_a_long_index_name_as_its_length() {
    // The name is the caller's text, so a plan shows at most 64 bytes of it:
    // a longer name is shown as its length, and the plan stays small.
    let mut host = written();
    let body = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let q: store.Query<Item> = store.Query.all()
            let long = "x".repeat(5000)
            let edge = "y".repeat(64)
            let over = "z".repeat(65)
            let a = rd.explain_text(long, "pen", q, 10)
            io.println(a.line())?
            io.println(json.encode(a.to_json()))?
            io.println(rd.explain_int(edge, 1, q, 10).line())?
            io.println(rd.explain_int(over, 1, q, 10).line())?
        }
        Err(e) => io.println(e.message())?
    }"#;
    let got = run_differential_with(&mut host, body);
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(
        lines[0],
        "plan: index; index (a name of 5000 bytes); conditions 0; ordered no; estimate 0 of budget 10; fails S0031"
    );
    assert!(
        lines[1].contains("\"index\":\"(a name of 5000 bytes)\""),
        "{got}"
    );
    assert!(!got.contains("xxxxxxxx"), "{got}");
    assert!(
        lines[2].contains(&format!("index {};", "y".repeat(64))),
        "{got}"
    );
    assert!(lines[3].contains("index (a name of 65 bytes);"), "{got}");
    assert!(got.len() < 800, "{}", got.len());
}

#[test]
fn explain_output_matches_its_golden_file() {
    let mut host = written();
    let mut out = String::new();
    for (name, body) in [
        ("scan", explained(READ, "store.Query.all()", 10)),
        (
            "scan, filtered and ordered",
            explained(
                READ,
                "store.Query.all().int_ge(|i: Item| i.qty, 3).order_by_int(|i: Item| i.qty, false)",
                10,
            ),
        ),
        ("scan over budget", explained(READ, "store.Query.all()", 3)),
        ("index", explained_index("explain_int(\"qty\", 5, q, 10)")),
        (
            "index over budget",
            explained_index("explain_int(\"qty\", 5, q, 1)"),
        ),
        (
            "index not declared",
            explained_index("explain_text(\"nope\", \"pen\", q, 10)"),
        ),
    ] {
        out.push_str(&format!("== {name}\n"));
        out.push_str(&run_differential_with(&mut host, &body));
    }
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_explain.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &out).expect("write golden");
    }
    let want = std::fs::read_to_string(&path).expect("golden file");
    assert_eq!(out, want);
}
