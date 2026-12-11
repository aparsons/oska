// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `changes_since` (spec #1073, ticket #1112, ADR 0056): the
//! keys that changed after a sequence number, a bounded page at a time, in
//! the order of their last change, with the cursor to ask for the next page.
//! A sequence number older than what the store retains (the sequence number
//! its snapshot ends at: the deletes before it are gone) is the typed
//! `TooOld` (`S0013`). Every result carries the label a read gives. Each
//! program runs on the interpreter and natively (`common/mod.rs`) and must
//! print the same. The printed error is the golden file
//! `tests/golden/store_changes.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_changes`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, without_checkpoint};
use oska_run::FakeHost;
use std::path::Path;

/// The record type, its codec, and `main` with `io`, `read` and `dir` on
/// `/data`; `body` runs inside it, and `open` runs `steps` in a writer and
/// prints what the steps return.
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

fn item(qty: Int) -> Item {{
    Item(name: "item", qty: qty)
}}

fn show(name: String, n: Int) -> Untrusted<String> {{
    "{{name}} {{n}}"
}}

fn label_text(label: store.Label) -> String {{
    let c = label.classification_name()
    if label.is_trusted() {{ "{{c}} trusted" }} else {{ "{{c}} untrusted" }}
}}

/// One line per page: its items as `key@rev`, `key@rev deleted`, the label,
/// then `more` and the cursor; or the error's code and message.
fn page(result: Result<store.Changes, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(c) => {{
            var out: List<Untrusted<String>> = []
            for item in c.items {{
                let l = label_text(item.label)
                if item.deleted {{
                    out.push("{{item.key}}@{{item.rev}} deleted {{l}}")
                }} else {{
                    out.push("{{item.key}}@{{item.rev}} {{l}}")
                }}
            }}
            let items = ", ".join(out)
            let more = if c.more {{ "true" }} else {{ "false" }}
            "[{{items}}] more={{more}} next={{c.next}}"
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{code}} {{message}}"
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
    let key = Secret.new("revision key".to_bytes())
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

/// Run `steps` in a writer on `/data`; each `lines.push(...)` is printed.
fn writer(steps: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        var lines: List<Untrusted<String>> = []
{steps}
        "\n".join(lines)
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Run `steps` in a reader on `/data`.
fn reader(steps: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
{steps}
            io.println("\n".join(lines))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Runs `body` on a store with no checkpoint (see `without_checkpoint`).
fn run_on(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false)
}

/// Runs `body` as written, on a store under a checkpoint.
fn run_protected(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true)
}

fn run_program(host: &mut FakeHost, body: &str, protected: bool) -> String {
    let source = program(body);
    let source = if protected {
        source
    } else {
        without_checkpoint(&source)
    };
    let out = run_differential(host, &source, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// An empty store with no checkpoint. Every open and every commit of a
/// protected store signs, which the interpreter does in some 0.3 s each, and
/// what most of these tests check does not depend on the checkpoint; an
/// empty log is what `open_unprotected` takes for an existing store. The
/// `protected_*` tests run the same on a store under a checkpoint.
fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// Five keys written once each: `a` to `e` at sequence numbers 1 to 5.
const FIVE: &str = r#"        let _ = st.put("a", item(1))
        let _ = st.put("b", item(2))
        let _ = st.put("c", item(3))
        let _ = st.put("d", item(4))
        let _ = st.put("e", item(5))"#;

#[test]
fn a_page_never_holds_more_than_its_limit_and_the_cursor_gives_the_next_page() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        let first = st.changes_since(0, 2)
        lines.push(page(first))
        lines.push(page(st.changes_since(2, 2)))
        lines.push(page(st.changes_since(4, 2)))
        lines.push(page(st.changes_since(5, 2)))
        lines.push(page(st.changes_since(0, 5)))
        lines.push(page(st.changes_since(0, 100)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
[a@1 public untrusted, b@2 public untrusted] more=true next=2
[c@3 public untrusted, d@4 public untrusted] more=true next=4
[e@5 public untrusted] more=false next=5
[] more=false next=5
[a@1 public untrusted, b@2 public untrusted, c@3 public untrusted, d@4 public untrusted, e@5 public untrusted] more=false next=5
[a@1 public untrusted, b@2 public untrusted, c@3 public untrusted, d@4 public untrusted, e@5 public untrusted] more=false next=5
"
    );
}

#[test]
fn following_the_cursor_visits_every_changed_key_once() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        var since = 0
        var more = true
        var pages = 0
        var seen: List<Untrusted<String>> = []
        while more {
            match st.changes_since(since, 2) {
                Ok(c) => {
                    for item in c.items {
                        seen.push(item.key)
                    }
                    since = c.next
                    more = c.more
                    pages = pages + 1
                }
                Err(_) => {
                    more = false
                }
            }
        }
        lines.push(", ".join(seen))
        lines.push(show("pages", pages))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "a, b, c, d, e\npages 3\n"
    );
}

#[test]
fn a_key_is_listed_once_at_its_last_change_and_a_delete_is_a_change() {
    let mut host = world();
    // a@1, b@2, a@3, b deleted @4, c@5, d@6 then deleted @7, `ghost` deleted @8.
    let steps = r#"        let _ = st.put("a", item(1))
        let _ = st.put("b", item(2))
        let _ = st.put("a", item(3))
        let _ = st.delete("b")
        let _ = st.put("c", item(4))
        let _ = st.put("d", item(5))
        let _ = st.delete("d")
        let _ = st.delete("ghost")
        lines.push(page(st.changes_since(0, 10)))
        lines.push(page(st.changes_since(3, 10)))
        let _ = st.put("b", item(6))
        lines.push(page(st.changes_since(7, 10)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
[a@3 public untrusted, b@4 deleted public untrusted, c@5 public untrusted, d@7 deleted public untrusted, ghost@8 deleted public untrusted] more=false next=8
[b@4 deleted public untrusted, c@5 public untrusted, d@7 deleted public untrusted, ghost@8 deleted public untrusted] more=false next=8
[ghost@8 deleted public untrusted, b@9 public untrusted] more=false next=9
"
    );
}

/// The same listing on a store under a checkpoint, through a reopen.
#[test]
fn a_protected_store_lists_its_changes_the_same() {
    let mut host = protected_world();
    run_protected(&mut host, &writer(FIVE));
    let steps = r#"        let _ = st.delete("b")
        lines.push(page(st.changes_since(0, 10)))
        lines.push(page(st.changes_since(3, 1)))"#;
    let expected = "[a@1 public untrusted, c@3 public untrusted, d@4 public untrusted, e@5 public untrusted, b@6 deleted public untrusted] more=false next=6\n[d@4 public untrusted] more=true next=4\n";
    assert_eq!(run_protected(&mut host, &writer(steps)), expected);
    let reader_steps = r#"            lines.push(page(st.changes_since(3, 1)))"#;
    assert_eq!(
        run_protected(&mut host, &reader(reader_steps)),
        "[d@4 public untrusted] more=true next=4\n"
    );
}

#[test]
fn a_limit_of_zero_or_less_is_an_empty_page_never_more_than_was_asked_for() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        lines.push(page(st.changes_since(0, 0)))
        lines.push(page(st.changes_since(3, -3)))
        lines.push(page(st.changes_since(5, 0)))
        lines.push(page(st.changes_since(0, -9223372036854775807)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "[] more=true next=0\n[] more=true next=3\n[] more=false next=5\n[] more=true next=0\n"
    );
}

#[test]
fn a_huge_limit_is_capped_and_a_page_holds_at_most_a_thousand() {
    let mut host = world();
    // No snapshot by policy (every 1,000 records): the history this test reads starts at the first write.
    let steps = r#"        st.snapshot_after(0, 0)
        var n = 0
        while n < 1005 {
            let _ = st.put("k{n}", item(n))
            n = n + 1
        }
        match st.changes_since(0, 9223372036854775807) {
            Ok(c) => {
                lines.push(show("items", c.items.len()))
                lines.push(show("next", c.next))
                lines.push(page_more(c.more))
                match st.changes_since(c.next, 9223372036854775807) {
                    Ok(d) => {
                        lines.push(show("items", d.items.len()))
                        lines.push(show("next", d.next))
                        lines.push(page_more(d.more))
                    }
                    Err(e) => lines.push(e.message())
                }
            }
            Err(e) => lines.push(e.message())
        }
        match st.changes_since(0, 1000) {
            Ok(c) => lines.push(show("exact", c.items.len()))
            Err(e) => lines.push(e.message())
        }"#;
    let body = writer(steps);
    let source = without_checkpoint(&program(&body).replace(
        "fn show(",
        "fn page_more(more: Bool) -> Untrusted<String> {\n    if more { \"more\" } else { \"done\" }\n}\n\nfn show(",
    ));
    let out = run_differential(&mut host, &source, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    assert_eq!(
        out.stdout,
        "items 1000\nnext 1000\nmore\nitems 5\nnext 1005\ndone\nexact 1000\n"
    );
}

#[test]
fn a_negative_sequence_is_older_than_any_history_and_a_typed_error() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        lines.push(page(st.changes_since(-1, 2)))
        lines.push(page(st.changes_since(-9223372036854775807, 100)))
        let _ = st.snapshot()
        lines.push(page(st.changes_since(-1, 100)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
S0013 store: history too old: asked after -1, the store keeps changes after 0
S0013 store: history too old: asked after -9223372036854775807, the store keeps changes after 0
S0013 store: history too old: asked after -1, the store keeps changes after 5
"
    );
}

#[test]
fn a_sequence_after_the_last_one_is_an_empty_page_at_the_last_sequence_number() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        lines.push(page(st.changes_since(9, 2)))"#
    );
    assert_eq!(run_on(&mut host, &writer(&steps)), "[] more=false next=5\n");
}

#[test]
fn a_sequence_older_than_the_snapshot_is_a_typed_error_and_the_snapshots_own_is_not() {
    let mut host = world();
    // Five records, a delete of `b` at 6, a snapshot at 6 (the delete of `b`
    // is not kept), then a write at 7.
    let steps = format!(
        "{FIVE}\n{}",
        r#"        lines.push(page(st.changes_since(0, 10)))
        let _ = st.delete("b")
        let _ = st.snapshot()
        let _ = st.put("f", item(6))
        lines.push(page(st.changes_since(0, 10)))
        lines.push(page(st.changes_since(5, 10)))
        lines.push(page(st.changes_since(6, 10)))
        match st.changes_since(2, 10) {
            Ok(_) => lines.push("no error")
            Err(e) => lines.push(json.encode(e.to_json()))
        }"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
[a@1 public untrusted, b@2 public untrusted, c@3 public untrusted, d@4 public untrusted, e@5 public untrusted] more=false next=5
S0013 store: history too old: asked after 0, the store keeps changes after 6
S0013 store: history too old: asked after 5, the store keeps changes after 6
[f@7 public untrusted] more=false next=7
{\"type\":\"urn:oska:store:S0013\",\"title\":\"The sequence is older than the retained history\",\"detail\":\"store: history too old: asked after 2, the store keeps changes after 6\",\"code\":\"S0013\",\"requested\":2,\"retained\":6}
"
    );
}

#[test]
fn what_a_store_retains_is_the_same_after_a_reopen_through_its_snapshot() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        let _ = st.delete("b")
        let _ = st.snapshot()
        let _ = st.put("f", item(6))
        let _ = st.delete("a")"#
    );
    run_on(&mut host, &writer(&steps));
    // Reopened, the snapshot is the oldest point: the delete of `b` before
    // it is not in the store, so asking from before it is the error, and the
    // writes after it (a put and a delete) are changes.
    let steps = r#"            lines.push(st.opened())
            lines.push(page(st.changes_since(0, 10)))
            lines.push(page(st.changes_since(6, 10)))
            lines.push(page(st.changes_since(7, 1)))"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "\
snapshot
S0013 store: history too old: asked after 0, the store keeps changes after 6
[f@7 public untrusted, a@8 deleted public untrusted] more=false next=8
[a@8 deleted public untrusted] more=false next=8
"
    );
    // A writer reopening it agrees, and a snapshot taken there moves the
    // oldest point forward.
    let steps = r#"        lines.push(page(st.changes_since(5, 10)))
        let _ = st.snapshot()
        lines.push(page(st.changes_since(6, 10)))
        lines.push(page(st.changes_since(8, 10)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
S0013 store: history too old: asked after 5, the store keeps changes after 6
S0013 store: history too old: asked after 6, the store keeps changes after 8
[] more=false next=8
"
    );
}

#[test]
fn a_store_with_no_snapshot_keeps_every_change_from_the_start() {
    let mut host = world();
    run_on(
        &mut host,
        &writer(&format!("{FIVE}\n        let _ = st.delete(\"c\")")),
    );
    let steps = r#"            lines.push(st.opened())
            lines.push(page(st.changes_since(0, 10)))"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "\
log
[a@1 public untrusted, b@2 public untrusted, d@4 public untrusted, e@5 public untrusted, c@6 deleted public untrusted] more=false next=6
"
    );
}

#[test]
fn every_result_carries_its_label_and_a_delete_never_shows_lower_than_what_it_removed() {
    let mut host = world();
    run_on(
        &mut host,
        &writer(
            r#"        let _ = st.put("a", item(1))
        let _ = st.put("keep", item(2))"#,
        ),
    );
    // Opened with the validating codec (trusted writes): `b` is written
    // trusted. `a` is deleted by a trusted write, but the record it removed
    // was untrusted, so the delete shows untrusted. `t` is written trusted
    // and deleted by a trusted write: trusted. `ghost` has no record: its
    // delete is trusted. The same read through a reader agrees.
    let validated = r#"    let vcodec = store.Codec.validated(to_value, from_value)
    let r = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("b", item(3))
        let _ = st.put("t", item(4))
        let _ = st.delete("a")
        let _ = st.delete("t")
        let _ = st.delete("ghost")
        page(st.changes_since(0, 10))
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    match store.read_protected(read, key, vcodec, cp) {
        Ok(st) => io.println(page(st.changes_since(0, 10)))?
        Err(e) => io.println(e.message())?
    }"#;
    let both = "[keep@2 public untrusted, b@3 public trusted, a@5 deleted public untrusted, t@6 deleted public trusted, ghost@7 deleted public trusted] more=false next=7";
    assert_eq!(run_on(&mut host, validated), format!("{both}\n{both}\n"));
    // A trusted record deleted by an untrusted write shows untrusted (the
    // delete's own label), and a second delete of the key that is already
    // gone keeps the highest label seen.
    let put_trusted = r#"    let vcodec = store.Codec.validated(to_value, from_value)
    let r = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("x", item(1))
        "put"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    run_on(&mut host, put_trusted);
    let steps = r#"        let _ = st.delete("x")
        lines.push(page(st.changes_since(6, 10)))
        let _ = st.delete("x")
        lines.push(page(st.changes_since(6, 10)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "[ghost@7 deleted public trusted, x@9 deleted public untrusted] more=false next=9\n[ghost@7 deleted public trusted, x@10 deleted public untrusted] more=false next=10\n"
    );
}

#[test]
fn a_delete_of_an_untrusted_record_stays_untrusted_through_a_snapshot_and_a_reopen() {
    let mut host = world();
    run_on(
        &mut host,
        &writer(
            r#"        let _ = st.put("a", item(1))
        let _ = st.put("b", item(1))"#,
        ),
    );
    let validated = r#"    let vcodec = store.Codec.validated(to_value, from_value)
    let r = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.delete("a")
        page(st.changes_since(2, 10))
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    match store.read_protected(read, key, vcodec, cp) {
        Ok(st) => io.println(page(st.changes_since(2, 10)))?
        Err(e) => io.println(e.message())?
    }"#;
    let line = "[a@3 deleted public untrusted] more=false next=3";
    assert_eq!(run_on(&mut host, validated), format!("{line}\n{line}\n"));
}

#[test]
fn the_too_old_error_prints_as_the_golden_file_says() {
    let mut out = String::new();
    let mut host = world();
    let printed = run_on(
        &mut host,
        r#"    let errors = [
        store.StoreError.TooOld(2, 6),
        store.StoreError.TooOld(0, 1),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.title())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#,
    );
    out.push_str("== every too old\n");
    out.push_str(&printed);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_changes.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &out).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        out == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{out}",
        golden.display()
    );
}
