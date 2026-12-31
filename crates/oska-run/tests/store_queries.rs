// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s typed queries, scan budgets and narrowing (#852, spec #842,
//! ADR 0040). A query is built from a record's fields as functions, a scan
//! takes a row budget and stops with an error when the store holds more
//! live records than that, every row comes back with its label (the higher
//! of the record's and the capability's), and `read_only` narrows a writer
//! to a reader that cannot write. Each program runs on the interpreter and
//! natively (`common/mod.rs`); the check-time half (unknown field, wrong
//! type, no write methods) is `oska-check`'s `store_queries`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_differential};
use oska_run::{run, FakeHost};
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

fn show(io: Stdout, result: Result<List<store.Row<Item>>, store.StoreError>) -> Result<(), IoError> {{
    match result {{
        Ok(rows) => {{
            let n = rows.len()
            io.println("{{n}} rows")?
            for row in rows {{
                let trust = if row.label.is_trusted() {{ "trusted" }} else {{ "untrusted" }}
                let class = row.label.classification_name()
                io.println("{{row.key}} {{row.value.name}} {{row.value.qty}} {{class}} {{trust}}")?
            }}
        }}
        Err(e) => io.println(e.message())?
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
    let key = Secret.new("query key".to_bytes())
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

/// The program on the interpreter alone: Ed25519 is slow there, and a native
/// build of each distinct program is slower still, so only
/// `a_scan_with_no_condition_returns_the_live_records_in_order_with_labels`
/// also builds natively.
fn run_with(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree.
fn run_differential_with(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// Four records: three through the untrusted codec, then `d` through the
/// validating one; then `b` is deleted.
const WRITE: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3))
        let _ = st.put("b", Item(name: "ink", qty: 5))
        let _ = st.put("c", Item(name: "pad", qty: 9))
        let _ = st.delete("b")
        let _ = st.put("e", Item(name: "pin", qty: 1))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    let r2 = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("d", Item(name: "cap", qty: 7))
        "done"
    })
    match r2 {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;

/// The store of `WRITE`, signed once for the whole test file: each test
/// copies its files into a world of its own.
fn written() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    FILES
        .get_or_init(|| {
            let mut host = FakeHost::new().with_dir("data").with_dir("cp");
            assert_eq!(run_with(&mut host, WRITE), "done\ndone\n");
            ["data/log", "data/protected", "cp/checkpoint"]
                .into_iter()
                .filter_map(|name| Some((name, host.file(name)?.to_string())))
                .collect()
        })
        .iter()
        .fold(
            FakeHost::new().with_dir("data").with_dir("cp"),
            |host, (name, text)| host.with_file(name, text),
        )
}

/// Several scans of one read, `(query, budget)` each, as the output of each:
/// one program, so the store is read and verified once.
fn scans(host: &mut FakeHost, queries: &[(&str, &str)]) -> Vec<String> {
    let mut body = String::from(
        "    match store.read_protected(read, key, codec, cp) {\n        Ok(rd) => {\n",
    );
    for (n, (query, budget)) in queries.iter().enumerate() {
        body.push_str(&format!(
            "            let q{n}: store.Query<Item> = {query}\n            show(io, rd.scan(q{n}, {budget}))?\n            io.println(\"--\")?\n"
        ));
    }
    body.push_str("        }\n        Err(e) => io.println(e.message())?\n    }");
    let out = run_with(host, &body);
    let parts: Vec<String> = out.split("--\n").map(str::to_string).collect();
    assert_eq!(parts.len(), queries.len() + 1, "{out}");
    parts[..queries.len()].to_vec()
}

fn scan(query: &str, budget: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(rd) => {{
            let q: store.Query<Item> = {query}
            show(io, rd.scan(q, {budget}))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

#[test]
fn a_scan_with_no_condition_returns_the_live_records_in_order_with_labels() {
    let mut host = written();
    assert_eq!(
        run_differential_with(&mut host, &scan("store.Query.all()", "10")),
        "4 rows\n\
         a pen 3 public untrusted\n\
         c pad 9 public untrusted\n\
         e pin 1 public untrusted\n\
         d cap 7 public trusted\n"
    );
}

#[test]
fn a_query_filters_by_the_records_fields() {
    let mut host = written();
    let cases = [
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 3)",
            "a",
            "3 rows",
        ),
        (
            "store.Query.all().int_le(|i: Item| i.qty, 3)",
            "a",
            "2 rows",
        ),
        (
            "store.Query.all().text_eq(|i: Item| i.name, \"pad\")",
            "c",
            "1 rows",
        ),
        (
            "store.Query.all().text_starts_with(|i: Item| i.name, \"p\")",
            "a",
            "3 rows",
        ),
    ];
    // Conditions join with "and". A query that matches nothing is an empty
    // list, not an error.
    let joined =
        "store.Query.all().text_starts_with(|i: Item| i.name, \"p\").int_ge(|i: Item| i.qty, 3)";
    let none = "store.Query.all().int_ge(|i: Item| i.qty, 100)";
    let mut queries: Vec<(&str, &str)> = cases.iter().map(|(q, _, _)| (*q, "10")).collect();
    queries.push((joined, "10"));
    queries.push((none, "10"));
    let outs = scans(&mut host, &queries);
    for ((query, first, count), out) in cases.iter().zip(&outs) {
        assert!(
            out.starts_with(&format!("{count}\n{first} ")),
            "{query}: {out}"
        );
    }
    assert_eq!(
        outs[cases.len()],
        "2 rows\na pen 3 public untrusted\nc pad 9 public untrusted\n"
    );
    assert_eq!(outs[cases.len() + 1], "0 rows\n");
}

/// The keys that `query` scans, then `--`, then the keys of the oracle:
/// the same scan with a `List` filter over every row.
fn differential(query: &str, pred: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(rd) => {{
            let q: store.Query<Item> = {query}
            match rd.scan(store.Query.all(), 10) {{
                Ok(all) => {{
                    match rd.scan(q, 10) {{
                        Ok(got) => {{
                            for row in got {{
                                io.println("{{row.key}}")?
                            }}
                            io.println("--")?
                            let want = all.filter(|row: store.Row<Item>| {pred})
                            for row in want {{
                                io.println("{{row.key}}")?
                            }}
                        }}
                        Err(_) => io.println("scan failed")?
                    }}
                }}
                Err(_) => io.println("scan failed")?
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

#[test]
fn each_new_operator_matches_a_list_filter() {
    // Records: a pen 3, c pad 9, e pin 1, d cap 7.
    let mut host = written();
    let cases = [
        (
            "store.Query.all().int_lt(|i: Item| i.qty, 7)",
            "row.value.qty < 7",
        ),
        (
            "store.Query.all().int_gt(|i: Item| i.qty, 3)",
            "row.value.qty > 3",
        ),
        (
            "store.Query.all().int_ne(|i: Item| i.qty, 3)",
            "row.value.qty != 3",
        ),
        (
            "store.Query.all().text_contains(|i: Item| i.name, \"a\")",
            "row.value.name.contains(\"a\")",
        ),
        (
            "store.Query.all().text_contains(|i: Item| i.name, \"\")",
            "true",
        ),
        (
            "store.Query.all().text_contains(|i: Item| i.name, \"zzz\")",
            "false",
        ),
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 9).or(store.Query.all().text_eq(|i: Item| i.name, \"pen\"))",
            "row.value.qty >= 9 || row.value.name == \"pen\"",
        ),
        (
            "store.Query.all().or(store.Query.all().int_ge(|i: Item| i.qty, 100))",
            "true",
        ),
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 100).or(store.Query.all().int_ge(|i: Item| i.qty, 200))",
            "false",
        ),
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 5).not()",
            "!(row.value.qty >= 5)",
        ),
        (
            "store.Query.all().not()",
            "false",
        ),
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 3).text_contains(|i: Item| i.name, \"p\").not()",
            "!(row.value.qty >= 3 && row.value.name.contains(\"p\"))",
        ),
        (
            "store.Query.all().int_lt(|i: Item| i.qty, 2).or(store.Query.all().int_gt(|i: Item| i.qty, 8)).not()",
            "!(row.value.qty < 2 || row.value.qty > 8)",
        ),
        (
            "store.Query.all().int_ge(|i: Item| i.qty, 3).or(store.Query.all().int_le(|i: Item| i.qty, 1)).text_contains(|i: Item| i.name, \"p\")",
            "(row.value.qty >= 3 || row.value.qty <= 1) && row.value.name.contains(\"p\")",
        ),
    ];
    for (query, pred) in cases {
        let out = run_with(&mut host, &differential(query, pred));
        let (got, want) = out.split_once("--\n").expect("both lists");
        assert_eq!(got, want, "{query} vs {pred}: {out}");
        assert!(!out.contains("scan failed"), "{query}");
    }
    // Spot checks, so an oracle and a query that are both empty cannot pass.
    let out = run_with(
        &mut host,
        &differential(
            "store.Query.all().text_contains(|i: Item| i.name, \"a\")",
            "true",
        ),
    );
    assert!(out.starts_with("c\nd\n--\n"), "{out}");
    let out = run_with(
        &mut host,
        &scan("store.Query.all().int_ge(|i: Item| i.qty, 9).or(store.Query.all().int_le(|i: Item| i.qty, 1))", "10"),
    );
    assert!(out.starts_with("2 rows\nc pad 9 "), "{out}");
}

#[test]
fn a_query_with_the_new_operators_keeps_each_rows_label() {
    // `d` is trusted and the others untrusted (see `written`); `or`, `not`
    // and `text_contains` choose rows but never change a label (ADR 0029,
    // ADR 0040), and the text of a row stays untrusted.
    let mut host = written();
    let out = run_with(
        &mut host,
        &scan(
            "store.Query.all().text_contains(|i: Item| i.name, \"c\").or(store.Query.all().int_eq(|i: Item| i.qty, 1))",
            "10",
        ),
    );
    assert_eq!(
        out,
        "2 rows\ne pin 1 public untrusted\nd cap 7 public trusted\n"
    );
    let out = run_with(
        &mut host,
        &scan(
            "store.Query.all().text_contains(|i: Item| i.name, \"c\").not()",
            "10",
        ),
    );
    assert_eq!(
        out,
        "3 rows\na pen 3 public untrusted\nc pad 9 public untrusted\ne pin 1 public untrusted\n"
    );
}

#[test]
fn every_row_of_the_new_operators_has_exactly_the_label_the_store_holds() {
    // `store.Classification` has only `Public` until ADR 0029 is built, so a
    // `Confidential` or `Restricted` record cannot be written yet. What can
    // be pinned now: a row's label is the store's own label of that key
    // (`Reader.label`, the higher of the record's and the capability's), for
    // every query shape, so a classification added later survives `or`,
    // `not` and `text_contains`, which only choose rows.
    let mut host = written();
    let queries = [
        "store.Query.all().text_contains(|i: Item| i.name, \"p\")",
        "store.Query.all().int_ge(|i: Item| i.qty, 9).or(store.Query.all().int_le(|i: Item| i.qty, 1))",
        "store.Query.all().text_contains(|i: Item| i.name, \"a\").not()",
        "store.Query.all().int_lt(|i: Item| i.qty, 5).not().or(store.Query.all().text_eq(|i: Item| i.name, \"pen\")).not()",
    ];
    for query in queries {
        let body = format!(
            r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(rd) => {{
            let q: store.Query<Item> = {query}
            match rd.scan(q, 10) {{
                Ok(rows) => {{
                    for row in rows {{
                        let rc = row.label.classification_name()
                        let rt = if row.label.is_trusted() {{ "t" }} else {{ "u" }}
                        let got = "{{rc}} {{rt}}"
                        let held = match rd.label(row.key) {{
                            Some(l) => {{
                                let hc = l.classification_name()
                                let ht = if l.is_trusted() {{ "t" }} else {{ "u" }}
                                "{{hc}} {{ht}}"
                            }}
                            None => "none"
                        }}
                        let same = if held == got {{ "same" }} else {{ "differs" }}
                        io.println("{{row.key}} {{same}}")?
                    }}
                }}
                Err(_) => io.println("scan failed")?
            }}
        }}
        Err(e) => io.println(e.message())?
    }}"#
        );
        let out = run_with(&mut host, &body);
        assert!(!out.is_empty(), "{query} matched nothing");
        for line in out.lines() {
            assert!(line.ends_with(" same"), "{query}: {out}");
        }
    }
}

#[test]
fn text_from_a_row_of_an_or_query_stays_untrusted() {
    let src = program(
        "    match store.read_protected(read, key, codec, cp) {\n        Ok(rd) => {\n            \
         let q: store.Query<Item> = store.Query.all().or(store.Query.all().text_contains(|i: Item| i.name, \"a\"))\n            \
         match rd.scan(q, 10) {\n                Ok(rows) => {\n                    \
         for row in rows {\n                        let n: String = row.value.name\n                        \
         io.println(n)?\n                    }\n                }\n                Err(_) => {}\n            }\n        }\n        \
         Err(_) => {}\n    }",
    );
    assert_refused(&src, "E0300");
}

#[test]
fn a_scan_over_the_budget_stops_with_a_clear_error() {
    let mut host = written();
    let all = "store.Query.all()";
    let outs = scans(
        &mut host,
        &[
            (all, "3"),
            ("store.Query.all().int_ge(|i: Item| i.qty, 100)", "2"),
            (all, "4"),
            (all, "0"),
            (all, "-1"),
        ],
    );
    // Four live records (the deleted one does not count).
    assert_eq!(
        outs[0],
        "store: scan over budget: 4 live records, budget 3\n"
    );
    // The budget counts the rows examined, not the rows returned.
    assert_eq!(
        outs[1],
        "store: scan over budget: 4 live records, budget 2\n"
    );
    assert!(outs[2].starts_with("4 rows\n"), "{}", outs[2]);
    assert_eq!(
        outs[3],
        "store: scan over budget: 4 live records, budget 0\n"
    );
    // A negative budget admits nothing.
    assert_eq!(
        outs[4],
        "store: scan over budget: 4 live records, budget -1\n"
    );
}

#[test]
fn an_empty_store_scans_within_any_budget() {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    assert_eq!(
        run_with(&mut host, &scan("store.Query.all()", "0")),
        "0 rows\n"
    );
}

#[test]
fn a_writer_scans_what_it_has_written_and_a_delete_leaves_the_scan() {
    let mut host = written();
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("z", Item(name: "zip", qty: 2))
        let _ = st.delete("a")
        let q: store.Query<Item> = store.Query.all()
        match st.scan(q, 10) {
            Ok(rows) => {
                let n = rows.len()
                "{n}"
            }
            Err(e) => "error"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, body), "4\n");
}

#[test]
fn a_read_only_store_scans_and_reads_but_the_file_does_not_change() {
    let mut host = written();
    let before = host.file("data/log").expect("the log").to_string();
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        let ro = s.read_only()
        let q: store.Query<Item> = store.Query.all().int_ge(|i: Item| i.qty, 7)
        match ro.scan(q, 10) {
            Ok(rows) => {
                let n = rows.len()
                let total = ro.len()
                "{n} rows, {total} records"
            }
            Err(e) => "error"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, body), "2 rows, 4 records\n");
    assert_eq!(host.file("data/log").expect("the log"), before);
}

#[test]
fn rows_carry_the_higher_label_and_never_a_lower_one() {
    // `d` was written trusted and `a` untrusted; a scan through a reader
    // gives each its own label, and a record rewritten untrusted over a
    // trusted one comes back untrusted.
    let mut host = written();
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("d", Item(name: "cap", qty: 8))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, body), "done\n");
    let out = run_with(
        &mut host,
        &scan("store.Query.all().text_eq(|i: Item| i.name, \"cap\")", "10"),
    );
    assert_eq!(out, "1 rows\nd cap 8 public untrusted\n");
}

#[test]
fn a_scan_after_a_snapshot_and_a_restart_gives_the_same_rows() {
    let mut host = written();
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.snapshot()
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(run_with(&mut host, body), "done\n");
    let out = run_with(&mut host, &scan("store.Query.all()", "10"));
    assert!(out.starts_with("4 rows\n"), "{out}");
    assert!(out.contains("d cap 7 public trusted\n"), "{out}");
}

#[test]
fn text_from_a_scanned_row_stays_untrusted() {
    let src = program(
        "    match store.read_protected(read, key, codec, cp) {\n        Ok(rd) => {\n            \
         match rd.scan(store.Query.all(), 10) {\n                Ok(rows) => {\n                    \
         for row in rows {\n                        let n: String = row.value.name\n                        \
         io.println(n)?\n                    }\n                }\n                Err(_) => {}\n            }\n        }\n        \
         Err(_) => {}\n    }",
    );
    assert_refused(&src, "E0300");
}

#[test]
fn the_query_code_adds_no_audit_site() {
    let source = include_str!("../../oska-check/src/std/store.osk");
    // Two audit sites, neither in the query code: the approval summary of the
    // agent tools (#1074) and the ML-DSA checkpoint signature bytes (#1373).
    let audits = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//") && l.contains(".assume_trusted("))
        .count();
    assert_eq!(audits, 2);
    let exposures = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//") && l.contains(".expose("))
        .count();
    // `reveal`, and the ML-DSA-65 and -87 checkpoint keys out of their
    // `CryptoKey` (#1373, #1372).
    assert_eq!(exposures, 3);
}
