// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `changes_since` (spec #1073, ticket #1112, ADR 0056): the
//! keys that changed after a sequence number, a bounded page at a time, in
//! the order of their last change, with the cursor to ask for the next page.
//! A sequence number older than what the store retains (the sequence number
//! its snapshot ends at: the deletes before it are gone) is the typed
//! `TooOld` (`S0010`). Every result carries the label a read gives. Each
//! program runs on the interpreter and natively (`common/mod.rs`) and must
//! print the same. The printed error is the golden file
//! `tests/golden/store_changes.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_changes`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::FakeHost;
use std::path::Path;

/// The record type, its codec, and `main` with `io`, `read` and `dir` on
/// `/data`; `body` runs inside it, and `open` runs `steps` in a writer and
/// prints what the steps return.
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

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("revision key".to_bytes())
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
        r#"    let r = store.open(read, dir, key, codec, |s: store.Store<Item>| {{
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
        r#"    match store.read(read, key, codec) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
{steps}
            io.println("\n".join(lines))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn run_on(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data")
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

#[test]
fn a_limit_below_one_is_read_as_one() {
    let mut host = world();
    let steps = format!(
        "{FIVE}\n{}",
        r#"        lines.push(page(st.changes_since(0, 0)))
        lines.push(page(st.changes_since(0, -3)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "[a@1 public untrusted] more=true next=1\n[a@1 public untrusted] more=true next=1\n"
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
S0010 store: history too old: asked after 0, the store keeps changes after 6
S0010 store: history too old: asked after 5, the store keeps changes after 6
[f@7 public untrusted] more=false next=7
{\"type\":\"urn:oska:store:S0010\",\"title\":\"The sequence is older than the retained history\",\"detail\":\"store: history too old: asked after 2, the store keeps changes after 6\",\"code\":\"S0010\",\"requested\":2,\"retained\":6}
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
S0010 store: history too old: asked after 0, the store keeps changes after 6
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
S0010 store: history too old: asked after 5, the store keeps changes after 6
S0010 store: history too old: asked after 6, the store keeps changes after 8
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
fn every_result_carries_its_label_including_a_delete_and_after_a_reopen() {
    let mut host = world();
    // `a` is written untrusted. A second program opens the store with the
    // validating codec: `b` is written trusted, and `a` is deleted trusted.
    run_on(
        &mut host,
        &writer(
            r#"        let _ = st.put("a", item(1))
        let _ = st.put("keep", item(2))"#,
        ),
    );
    let validated = r#"    let vcodec = store.Codec.validated(to_value, from_value)
    let r = store.open(read, dir, key, vcodec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("b", item(3))
        let _ = st.delete("a")
        page(st.changes_since(0, 10))
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    match store.read(read, key, vcodec) {
        Ok(st) => io.println(page(st.changes_since(0, 10)))?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        run_on(&mut host, &validated),
        "\
[keep@2 public untrusted, b@3 public trusted, a@4 deleted public trusted] more=false next=4
[keep@2 public untrusted, b@3 public trusted, a@4 deleted public trusted] more=false next=4
"
    );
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
