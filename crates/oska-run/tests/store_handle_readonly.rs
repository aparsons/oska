// SPDX-License-Identifier: Apache-2.0
//! A read-only narrowed handle of a store (#1130, spec #1074, ADR 0008): the
//! handle reads and cannot write, it cannot be widened back into a writable
//! one, and every read through it carries the record's label. A write
//! through it is a typed refusal before the program starts (`E0228`, no such
//! method), so the log does not change. Each program runs on the
//! interpreter; the labels also run natively (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_differential};
use oska_run::{run, FakeHost};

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
    let key = Secret.new("readonly key".to_bytes())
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

/// Print the label of `a` to `d` through `ro`, a `Reader`.
const LABELS_OF: &str = r#"fn label_line(io: Stdout, ro: store.Reader<Item>, key: String) -> Result<(), IoError> {
    match ro.label(key) {
        Some(l) => {
            let c = l.classification_name()
            let t = if l.is_trusted() { "trusted" } else { "untrusted" }
            io.println("{key} {c} {t}")?
        }
        None => io.println("{key} none")?
    }
    Ok(())
}"#;

fn labelled(body: &str) -> String {
    // `LABELS_OF` goes before `main` by way of the body's own helper: the
    // program template has no slot, so splice it in after `show`.
    let mut src = program(body);
    let at = src.find("fn capability").expect("capability fn");
    src.insert_str(at, &format!("{LABELS_OF}\n\n"));
    src
}

const WRITE_FOUR: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "pen", qty: 3))
        let _ = st.put("c", Item(name: "pad", qty: 9))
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

fn written() -> FakeHost {
    let mut host = FakeHost::new().with_dir("data").with_dir("cp");
    let out = run(&labelled(WRITE_FOUR), &mut host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    assert_eq!(out.stdout, "done\ndone\n");
    host
}

/// Every read of a narrowed handle has the label the writer's read has: the
/// label of one key, and the label of each row of a scan and of a page.
#[test]
fn every_read_through_a_read_only_handle_carries_the_records_label() {
    let mut host = written();
    let body = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        let ro = s.read_only()
        let q: store.Query<Item> = store.Query.all()
        var lines = ""
        match ro.scan(q, 10) {
            Ok(rows) => {
                for row in rows {
                    let t = if row.label.is_trusted() { "trusted" } else { "untrusted" }
                    let c = row.label.classification_name()
                    lines = "{lines}scan {row.key} {c} {t}\n"
                }
            }
            Err(e) => { lines = "{lines}scan error\n" }
        }
        match ro.scan_page(q, 10, 2, None) {
            Ok(page) => {
                for row in page.rows {
                    let t = if row.label.is_trusted() { "trusted" } else { "untrusted" }
                    let c = row.label.classification_name()
                    lines = "{lines}page {row.key} {c} {t}\n"
                }
            }
            Err(e) => { lines = "{lines}page error\n" }
        }
        lines
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            label_line(io, rd, "a")?
            label_line(io, rd, "b")?
            label_line(io, rd, "c")?
            label_line(io, rd, "d")?
        }
        Err(e) => io.println(e.message())?
    }"#;
    let out = run_differential(&mut host, &labelled(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    assert_eq!(
        out.stdout,
        "scan a public untrusted\nscan c public untrusted\nscan d public trusted\n\
         page a public untrusted\npage c public untrusted\n\n\
         a public untrusted\nb none\nc public untrusted\nd public trusted\n"
    );
}

/// A narrowed handle opened over a store that the capability labels higher
/// than the records never reads a record below that label.
#[test]
fn a_read_only_handle_does_not_lower_a_label() {
    let mut host = written();
    let body = r#"    let r = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        let ro = s.read_only()
        let w = s.label("a")
        let n = ro.label("a")
        match w {
            Some(a) => match n {
                Some(b) => if a.is_trusted() == b.is_trusted() { "same" } else { "differ" }
                None => "narrow lost it"
            }
            None => "writer lost it"
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    let out = run(&labelled(body), &mut host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none(),
        "{out:#?}"
    );
    assert_eq!(out.stdout, "same\n");
}

/// A program that holds only a read capability and calls `call` on a reader.
fn reading(call: &str) -> String {
    program(&format!(
        "    match store.read_protected(read, key, codec, cp) {{\n        Ok(rd) => {{\n            let _ = {call}\n        }}\n        Err(e) => io.println(e.message())?\n    }}"
    ))
}

#[test]
fn attack_a_write_through_a_read_only_handle_is_refused() {
    for call in [
        "rd.put(\"k\", Item(name: \"x\", qty: 1))",
        "rd.delete(\"a\")",
        "rd.snapshot()",
        "rd.put_if(\"a\", Item(name: \"x\", qty: 1), 1)",
        "rd.delete_if(\"a\", 1)",
        "rd.batch([store.Write.delete(\"a\")])",
        "rd.snapshot_compressed()",
        "rd.merge()",
        "rd.set_actor(\"mallory\")",
    ] {
        assert_refused(&reading(call), "E0228");
    }
}

#[test]
fn attack_a_handle_narrowed_from_a_writer_cannot_write_either() {
    for call in [
        "ro.put(\"k\", Item(name: \"x\", qty: 1))",
        "ro.delete(\"a\")",
    ] {
        let body = format!(
            "    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{\n        let ro = s.read_only()\n        let _ = {call}\n        \"done\"\n    }})\n    match r {{\n        Ok(text) => io.println(text)?\n        Err(e) => io.println(e.message())?\n    }}"
        );
        assert_refused(&program(&body), "E0228");
    }
}

#[test]
fn attack_a_read_only_handle_cannot_be_widened() {
    // No method turns a reader into a store, a store cannot be built from
    // its fields (they are private), and a reader is not accepted where a
    // writer is wanted.
    for call in [
        "rd.read_only().put(\"k\", Item(name: \"x\", qty: 1))",
        "rd.writer()",
        "rd.state",
        "rd.dir",
        "rd.codec",
    ] {
        let out = run(
            &reading(call),
            &mut FakeHost::new(),
            &["prog.osk".to_string()],
        );
        assert!(
            !out.diagnostics.is_empty() && out.exit_code == 1 && out.stdout.is_empty(),
            "{call} should be refused: {out:#?}"
        );
    }
    let widen = r#"fn widen(r: store.Reader<Item>) -> store.Store<Item> {
    r
}
"#;
    let src = program("").replace("fn capability", &format!("{widen}\nfn capability"));
    let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert!(
        out.diagnostics
            .iter()
            .any(|d| d.code == "E0200" || d.code.starts_with("E02")),
        "a reader is not a store: {out:#?}"
    );
    let build = r#"fn forge(r: store.Reader<Item>, w: DirWrite, k: Secret<Bytes>, c: store.Codec<Item>) -> store.Store<Item> {
    store.Store(cp: None, read: w, dir: w, prk: k, codec: c, state: r.state, actor: "x", ring: None)
}
"#;
    let src = program("").replace("fn capability", &format!("{build}\nfn capability"));
    let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert!(
        !out.diagnostics.is_empty() && out.exit_code == 1,
        "a store cannot be forged from a reader: {out:#?}"
    );
}
