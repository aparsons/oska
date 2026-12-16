// SPDX-License-Identifier: Apache-2.0
//! A prefix-scoped store handle (#1131, spec #1074, ADR 0008, ADR 0081):
//! `within(prefix)` gives a handle that reads and writes only keys under the
//! prefix. A key outside it is refused (`S0014`, `Denied`) for a write and
//! for `try_get`, and is absent for `get` and `label`; `scan`, `scan_page`
//! and `changes_since` never list or read a record outside it; and a handle
//! scoped again can only narrow, never widen (attenuation). Each program
//! runs on the interpreter and natively (`common/mod.rs`).

mod common;

use common::{assert_refused, run_differential};
use oska_run::{run, FakeHost};

/// `main` with a store of `Item` open for writing on `/data`; `body` runs
/// inside the closure that holds the store `s`, and its last expression is
/// printed.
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

fn item(q: Int) -> Item {{
    Item(name: "n{{q}}", qty: q)
}}

fn tag<R>(r: Result<R, store.StoreError>) -> String {{
    match r {{
        Ok(_) => "ok"
        Err(e) => e.code()
    }}
}}

fn keys(rows: List<store.Row<Item>>) -> String {{
    var out = ""
    for row in rows {{
        out = "{{out}}{{row.key}} "
    }}
    out.assume_trusted()
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("prefix key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("a/1", item(1))
        let _ = st.put("a/2", item(2))
        let _ = st.put("b/1", item(3))
        let _ = st.put("ab", item(4))
{body}
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}
    Ok(())
}}
"#
    )
}

fn host() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn output(body: &str) -> String {
    let mut h = host();
    let out = run_differential(&mut h, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout
}

#[test]
fn a_prefix_handle_reads_and_writes_inside_its_prefix() {
    let text = output(
        r#"        var sc = st.within("a/")
        let w = tag(sc.put("a/3", item(30)))
        let g = match sc.get("a/1") { Some(i) => "{i.qty}"
            None => "none" }
        let g3 = match sc.get("a/3") { Some(i) => "{i.qty}"
            None => "none" }
        let d = tag(sc.delete("a/2"))
        let rev = sc.get_rev("a/1")
        "{w} {g} {g3} {d} {rev}""#,
    );
    assert_eq!(text, "ok 1 30 ok 1\n");
}

#[test]
fn attack_a_key_outside_the_prefix_is_refused() {
    let text = output(
        r#"        var sc = st.within("a/")
        let w1 = tag(sc.put("b/1", item(9)))
        let w2 = tag(sc.put("ab", item(9)))
        let w3 = tag(sc.put("", item(9)))
        let w4 = tag(sc.delete("b/1"))
        let w5 = tag(sc.put_if("b/1", item(9), 3))
        let w6 = tag(sc.delete_if("b/1", 3))
        let r1 = match sc.get("b/1") { Some(_) => "leak"
            None => "none" }
        let r2 = match sc.try_get("b/1") { Ok(_) => "leak"
            Err(e) => e.code() }
        let r3 = match sc.label("b/1") { Some(_) => "leak"
            None => "none" }
        let r4 = sc.get_rev("b/1")
        let untouched = match st.get("b/1") { Some(i) => "{i.qty}"
            None => "gone" }
        "{w1} {w2} {w3} {w4} {w5} {w6} {r1} {r2} {r3} {r4} {untouched}""#,
    );
    assert_eq!(
        text,
        "S0014 S0014 S0014 S0014 S0014 S0014 none S0014 none 0 3\n"
    );
}

#[test]
fn attack_scan_page_and_changes_stay_inside_the_prefix() {
    let text = output(
        r#"        var sc = st.within("a/")
        let q: store.Query<Item> = store.Query.all()
        let scanned = match sc.scan(q, 10) {
            Ok(rows) => keys(rows)
            Err(e) => e.code()
        }
        let paged = match sc.scan_page(q, 10, 1, None) {
            Ok(page) => {
                let ks = keys(page.rows)
                let more = if page.next.is_some() { "yes" } else { "no" }
                "{ks}more={more}"
            }
            Err(e) => e.code()
        }
        let changed = match sc.changes_since(0, 10) {
            Ok(c) => {
                var ks = ""
                for it in c.items {
                    ks = "{ks}{it.key} "
                }
                let more = if c.more { "yes" } else { "no" }
                "{ks}more={more}".assume_trusted()
            }
            Err(e) => e.code()
        }
        let none = match st.within("zz/").changes_since(0, 10) {
            Ok(c) => {
                let n = c.items.len()
                "{n}"
            }
            Err(e) => e.code()
        }
        "{scanned}| {paged}| {changed}| {none}""#,
    );
    assert_eq!(text, "a/1 a/2 | a/1 more=yes| a/1 a/2 more=no| 0\n");
}

#[test]
fn a_budget_counts_only_records_inside_the_prefix() {
    let text = output(
        r#"        let sc = st.within("b/")
        let q: store.Query<Item> = store.Query.all()
        match sc.scan(q, 1) { Ok(rows) => keys(rows)
            Err(e) => e.code() }"#,
    );
    assert_eq!(text, "b/1 \n");
}

#[test]
fn a_prefix_handle_of_a_prefix_handle_only_narrows() {
    let text = output(
        r#"        let outer = st.within("a/")
        let inner = match outer.within("a/1") { Ok(h) => Some(h)
            Err(_) => None }
        let wide = match outer.within("") { Ok(_) => "widened"
            Err(e) => e.code() }
        let other = match outer.within("b/") { Ok(_) => "widened"
            Err(e) => e.code() }
        let partial = match outer.within("a") { Ok(_) => "widened"
            Err(e) => e.code() }
        let same = match outer.within("a/") { Ok(_) => "same"
            Err(e) => e.code() }
        let narrowed = match inner {
            Some(h) => {
                var hh = h
                let ok = tag(hh.put("a/1", item(5)))
                let no = tag(hh.put("a/2", item(5)))
                "{ok} {no}"
            }
            None => "no inner"
        }
        "{wide} {other} {partial} {same} {narrowed}""#,
    );
    assert_eq!(text, "S0014 S0014 S0014 same ok S0014\n");
}

#[test]
fn a_prefix_handle_cannot_be_widened_or_forged() {
    // No method turns a prefix handle back into a store, and its fields are
    // private, so its parent and its prefix cannot be swapped.
    // Each is refused for its own reason: a private field (`E0360`), an
    // assignment to a field of a `let`-bound value (`E0101`), or no such
    // method on a scoped handle (`E0228`).
    for (call, code) in [
        ("sc.inner", "E0360"),
        ("sc.prefix = \"\"", "E0101"),
        ("sc.writer()", "E0228"),
        ("sc.read_only().put(\"b/1\", item(1))", "E0228"),
    ] {
        let body =
            format!("        var sc = st.within(\"a/\")\n        let _ = {call}\n        \"done\"");
        let out = run(&program(&body), &mut host(), &["prog.osk".to_string()]);
        let codes: Vec<&str> = out.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, [code], "{call} should be refused: {out:#?}");
        assert!(
            out.exit_code == 1 && out.stdout.is_empty(),
            "{call}: {out:#?}"
        );
    }
    let forge = program("        \"done\"").replace(
        "fn capability",
        "fn forge(s: store.Store<Item>) -> store.Scoped<Item> {\n    store.Scoped(inner: s, prefix: \"\")\n}\n\nfn capability",
    );
    let out = run(&forge, &mut host(), &["prog.osk".to_string()]);
    let codes: Vec<&str> = out.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(
        codes,
        ["E0360"],
        "a scoped handle cannot be built from its fields: {out:#?}"
    );
    assert_eq!(out.exit_code, 1);
}

#[test]
fn a_prefix_handle_has_no_method_that_reaches_the_whole_store() {
    for call in [
        "sc.snapshot()",
        "sc.len()",
        "sc.merge()",
        "sc.set_actor(\"x\")",
    ] {
        let body =
            format!("        var sc = st.within(\"a/\")\n        let _ = {call}\n        \"done\"");
        assert_refused(&program(&body), "E0228");
    }
}

/// A receipt through a `Scoped` handle counts that handle's writes and shows
/// nothing of the log, so a write by anyone else does not change it (spec
/// #1074, ADR 0081). Before, `seq` and `head` were the whole log's.
#[test]
fn attack_writes_by_another_handle_do_not_change_a_scoped_handles_receipts() {
    let text = output(
        r#"        var one = st.within("a/")
        let first = match one.put("a/3", item(30)) { Ok(r) => r.writes
            Err(_) => -1 }
        // The log grows by three records from outside the handle.
        let _ = st.put("n/1", item(1))
        let _ = st.put("n/2", item(2))
        let _ = st.put("n/3", item(3))
        var two = st.within("b/")
        let other = match two.put("b/2", item(5)) { Ok(r) => r.writes
            Err(_) => -1 }
        let second = match one.put_if("a/3", item(31), 5) { Ok(r) => r.writes
            Err(_) => -1 }
        let third = match one.delete("a/3") { Ok(r) => r.writes
            Err(_) => -1 }
        // A delete that writes nothing and a refused write do not count.
        let nothing = match one.delete_if("a/none", 0) { Ok(r) => r.writes
            Err(_) => -1 }
        let denied = match one.put("b/9", item(9)) { Ok(r) => r.writes
            Err(_) => -1 }
        let last = match one.put("a/4", item(40)) { Ok(r) => r.writes
            Err(_) => -1 }
        "{first} {other} {second} {third} {nothing} {denied} {last}""#,
    );
    assert_eq!(text, "1 1 2 3 3 -1 4\n");
}

/// `changes_since` through a `Scoped` handle gives a cursor from the keys it
/// lists, never the log's sequence number, and the cursor still pages.
#[test]
fn a_scoped_changes_cursor_is_not_the_log_sequence_number() {
    let text = output(
        r#"        let sc = st.within("a/")
        let all = match sc.changes_since(0, 10) { Ok(c) => {
            let m = if c.more { "more" } else { "end" }
            "{c.next}/{m}"
        }
            Err(_) => "err" }
        let p1 = match sc.changes_since(0, 1) { Ok(c) => {
            let m = if c.more { "more" } else { "end" }
            "{c.next}/{m}"
        }
            Err(_) => "err" }
        let p2 = match sc.changes_since(1, 1) { Ok(c) => {
            let m = if c.more { "more" } else { "end" }
            "{c.next}/{m}"
        }
            Err(_) => "err" }
        let rest = match sc.changes_since(2, 10) { Ok(c) => {
                let n = c.items.len()
                let m = if c.more { "more" } else { "end" }
                "{c.next}/{m}/{n}"
            }
            Err(_) => "err" }
        let none = match st.within("zz/").changes_since(0, 10) { Ok(c) => {
            let m = if c.more { "more" } else { "end" }
            "{c.next}/{m}"
        }
            Err(_) => "err" }
        let zero = match sc.changes_since(0, 0) { Ok(c) => {
            let m = if c.more { "more" } else { "end" }
            "{c.next}/{m}"
        }
            Err(_) => "err" }
        "{all} {p1} {p2} {rest} {none} {zero}""#,
    );
    // The log holds 4 records; no cursor says so.
    assert_eq!(text, "2/end 1/more 2/end 2/end/0 0/end 0/more\n");
}
