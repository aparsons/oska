// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s history (spec #1073, ticket #1116, ADR 0056): the retained
//! versions of a key, newest first, and the version written at a sequence
//! number. History needs its own capability (`store.History`), a delete is a
//! version, each version carries its revision, operation and actor, and its
//! label is the join of its own with the labels of every later version, so a
//! downgrade never shows older data below its class. Results are bounded with
//! a limit and a cursor. The default retention keeps only the current version
//! of each live key, applied at a snapshot. Each program runs on the
//! interpreter and natively (`common/mod.rs`) and must print the same. The
//! printed errors are the golden file `tests/golden/store_history.txt`;
//! regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_history`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_differential};
use oska_run::FakeHost;
use std::path::Path;

/// The record type, its codecs, the history capability `hist` over every key,
/// and `main` with `io`, `read` and `dir` on `/data`; `body` runs inside it.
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

/// `seq op actor label qty` (`-` for no actor, no value).
fn version(v: store.Version<Item>) -> Untrusted<String> {{
    let l = label_text(v.label)
    let actor = if v.actor.len() == 0 {{ "-" }} else {{ v.actor }}
    let qty = match v.value {{
        Some(i) => "{{i.qty}}"
        None => "-"
    }}
    "{{v.seq}} {{v.op}} {{actor}} {{l}} {{qty}}"
}}

/// One line per page: its versions, then `more` and the cursor; or the
/// error's code and message.
fn page(result: Result<store.Versions<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(p) => {{
            var out: List<Untrusted<String>> = []
            for v in p.items {{
                out.push(version(v))
            }}
            let items = " | ".join(out)
            let more = if p.more {{ "true" }} else {{ "false" }}
            "[{{items}}] more={{more}} next={{p.next}}"
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{code}} {{message}}"
        }}
    }}
}}

fn one(result: Result<store.Version<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(v) => version(v)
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
    let key = Secret.new("history key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
    let vcodec = store.Codec.validated(to_value, from_value)
    let hist = store.History.new(read, "")
{body}
    Ok(())
}}
"#
    )
}

/// Run `steps` in a writer on `/data` with `codec`; each `lines.push(...)`
/// is printed.
fn writer_with(codec: &str, steps: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, {codec}, |s: store.Store<Item>| {{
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

fn writer(steps: &str) -> String {
    writer_with("codec", steps)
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

/// `a` written by alice (1), bob (2), deleted by carol (3), written by dave
/// (4); `b` written with no actor (5).
const LIFE: &str = r#"        st.set_actor("alice")
        let _ = st.put("a", item(1))
        st.set_actor("bob")
        let _ = st.put("a", item(2))
        st.set_actor("carol")
        let _ = st.delete("a")
        st.set_actor("dave")
        let _ = st.put("a", item(3))
        st.set_actor("")
        let _ = st.put("b", item(9))"#;

#[test]
fn versions_come_newest_first_with_revision_operation_actor_and_a_delete_is_one() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(page(st.history(hist, "b", 0, 10)))
        lines.push(page(st.history(hist, "nothing", 0, 10)))
        lines.push(show("revision", st.get_rev("a")))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
[4 put dave public untrusted 3 | 3 delete carol public untrusted - | 2 put bob public untrusted 2 | 1 put alice public untrusted 1] more=false next=0
[5 put - public untrusted 9] more=false next=0
[] more=false next=0
revision 4
"
    );
}

#[test]
fn a_version_at_a_sequence_is_the_one_written_there_or_a_typed_error() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        lines.push(one(st.get_at(hist, "a", 2)))
        lines.push(one(st.get_at(hist, "a", 3)))
        lines.push(one(st.get_at(hist, "a", 5)))
        lines.push(one(st.get_at(hist, "a", 99)))
        lines.push(one(st.get_at(hist, "nothing", 1)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
2 put bob public untrusted 2
3 delete carol public untrusted -
S0013 store: no such version: no retained version was written at sequence 5
S0013 store: no such version: no retained version was written at sequence 99
S0013 store: no such version: no retained version was written at sequence 1
"
    );
}

#[test]
fn history_is_bounded_with_a_limit_and_a_cursor() {
    let mut host = world();
    let steps = r#"        var n = 1
        while n <= 5 {
            let _ = st.put("a", item(n))
            n = n + 1
        }
        lines.push(page(st.history(hist, "a", 0, 2)))
        lines.push(page(st.history(hist, "a", 4, 2)))
        lines.push(page(st.history(hist, "a", 2, 2)))
        lines.push(page(st.history(hist, "a", 1, 2)))
        lines.push(page(st.history(hist, "a", 0, 0)))
        lines.push(page(st.history(hist, "a", 0, -3)))
        lines.push(page(st.history(hist, "a", 0, -9223372036854775807)))
        lines.push(page(st.history(hist, "a", 4, 0)))
        lines.push(page(st.history(hist, "a", 1, 0)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
[5 put - public untrusted 5 | 4 put - public untrusted 4] more=true next=4
[3 put - public untrusted 3 | 2 put - public untrusted 2] more=true next=2
[1 put - public untrusted 1] more=false next=2
[] more=false next=1
[] more=true next=0
[] more=true next=0
[] more=true next=0
[] more=true next=4
[] more=false next=1
"
    );
}

#[test]
fn following_the_cursor_visits_every_version_once() {
    let mut host = world();
    let steps = r#"        var n = 1
        while n <= 5 {
            let _ = st.put("a", item(n))
            n = n + 1
        }
        var before = 0
        var more = true
        var pages = 0
        var seen: List<Untrusted<String>> = []
        while more {
            match st.history(hist, "a", before, 2) {
                Ok(p) => {
                    for v in p.items {
                        seen.push("{v.seq}")
                    }
                    before = p.next
                    more = p.more
                    pages = pages + 1
                }
                Err(_) => {
                    more = false
                }
            }
        }
        lines.push(", ".join(seen))
        lines.push(show("pages", pages))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "5, 4, 3, 2, 1\npages 3\n"
    );
}

#[test]
fn a_huge_limit_is_capped_and_a_page_holds_at_most_a_thousand() {
    let mut host = world();
    let steps = r#"        var n = 0
        while n < 1005 {
            let _ = st.put("a", item(n))
            n = n + 1
        }
        match st.history(hist, "a", 0, 9223372036854775807) {
            Ok(p) => {
                lines.push(show("items", p.items.len()))
                lines.push(show("next", p.next))
                lines.push(if p.more { "more" } else { "done" })
                match st.history(hist, "a", p.next, 9223372036854775807) {
                    Ok(q) => {
                        lines.push(show("items", q.items.len()))
                        lines.push(if q.more { "more" } else { "done" })
                    }
                    Err(e) => lines.push(e.message())
                }
            }
            Err(e) => lines.push(e.message())
        }"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "items 1000\nnext 6\nmore\nitems 5\ndone\n"
    );
}

#[test]
fn a_capability_that_does_not_cover_the_key_is_a_typed_error_and_reads_nothing() {
    let mut host = world();
    let steps = r#"        let _ = st.put("a/1", item(1))
        let _ = st.put("a/1", item(2))
        let _ = st.put("b/1", item(3))
        let narrow = store.History.new(read, "a/")
        lines.push(page(st.history(narrow, "a/1", 0, 10)))
        lines.push(page(st.history(narrow, "b/1", 0, 10)))
        lines.push(page(st.history(narrow, "a", 0, 10)))
        lines.push(one(st.get_at(narrow, "b/1", 3)))
        let deeper = narrow.narrow("1")
        lines.push(page(st.history(deeper, "a/1", 0, 10)))
        lines.push(page(st.history(deeper, "a/2", 0, 10)))
        let wide = hist.narrow("b")
        lines.push(page(st.history(wide, "a/1", 0, 10)))
        match st.history(narrow, "b/1", 0, 10) {
            Ok(_) => lines.push("read")
            Err(e) => lines.push(json.encode(e.to_json()))
        }"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
[2 put - public untrusted 2 | 1 put - public untrusted 1] more=false next=0
S0012 store: history denied: the capability's key prefix is not a prefix of the key
S0012 store: history denied: the capability's key prefix is not a prefix of the key
S0012 store: history denied: the capability's key prefix is not a prefix of the key
[2 put - public untrusted 2 | 1 put - public untrusted 1] more=false next=0
S0012 store: history denied: the capability's key prefix is not a prefix of the key
S0012 store: history denied: the capability's key prefix is not a prefix of the key
{\"type\":\"urn:oska:store:S0012\",\"title\":\"The history capability does not cover the key\",\"detail\":\"store: history denied: the capability's key prefix is not a prefix of the key\",\"code\":\"S0012\"}
"
    );
}

#[test]
fn history_without_the_capability_is_refused_before_it_runs() {
    // The past is behind its own capability: a call that names none does not
    // check, so a program that can read the current record cannot read it.
    assert_refused(
        &program(
            r#"    let _ = store.open(read, dir, key, codec, |s: store.Store<Item>| {
        let _ = s.history("a", 0, 10)
        0
    })"#,
        ),
        "E0220",
    );
    assert_refused(
        &program(
            r#"    match store.read(read, key, codec) {
        Ok(st) => {
            let _ = st.get_at("a", 1)
        }
        Err(_) => {}
    }"#,
        ),
        "E0220",
    );
}

#[test]
fn a_downgraded_label_never_shows_an_older_version_below_its_class() {
    let mut host = world();
    // Trusted writes first (a validating codec), then an untrusted write and
    // an untrusted delete: the earlier versions read as untrusted.
    run_on(
        &mut host,
        &writer_with(
            "vcodec",
            r#"        let _ = st.put("a", item(1))
        let _ = st.put("a", item(2))
        let _ = st.put("b", item(3))
        let _ = st.put("c", item(4))"#,
        ),
    );
    let steps = r#"        lines.push(page(st.history(hist, "a", 0, 10)))
        let _ = st.put("a", item(5))
        let _ = st.delete("b")
        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(page(st.history(hist, "b", 0, 10)))
        lines.push(one(st.get_at(hist, "a", 1)))
        lines.push(page(st.history(hist, "c", 0, 10)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
[2 put - public trusted 2 | 1 put - public trusted 1] more=false next=0
[5 put - public untrusted 5 | 2 put - public untrusted 2 | 1 put - public untrusted 1] more=false next=0
[6 delete - public untrusted - | 3 put - public untrusted 3] more=false next=0
1 put - public untrusted 1
[4 put - public trusted 4] more=false next=0
"
    );
}

#[test]
fn the_join_is_computed_on_read_so_it_follows_later_writes_and_never_lowers() {
    let mut host = world();
    // The first version is trusted, the second untrusted: the first reads as
    // untrusted. A later trusted write does not lower anything.
    run_on(
        &mut host,
        &writer_with("vcodec", "        let _ = st.put(\"a\", item(1))"),
    );
    let steps = r#"        lines.push(page(st.history(hist, "a", 0, 10)))
        let _ = st.put("a", item(2))
        lines.push(page(st.history(hist, "a", 0, 10)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
[1 put - public trusted 1] more=false next=0
[2 put - public untrusted 2 | 1 put - public untrusted 1] more=false next=0
"
    );
    let trusted_later = r#"    let r = store.open(read, dir, key, vcodec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", item(3))
        page(st.history(hist, "a", 0, 10))
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        run_on(&mut host, trusted_later),
        "[3 put - public trusted 3 | 2 put - public untrusted 2 | 1 put - public untrusted 1] more=false next=0\n"
    );
}

#[test]
fn the_default_retention_keeps_only_the_current_version_after_a_snapshot() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        let _ = st.put("c", item(1))
        let _ = st.put("c", item(2))
        let _ = st.delete("c")
        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(page(st.history(hist, "c", 0, 10)))
        let _ = st.snapshot()
        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(page(st.history(hist, "b", 0, 10)))
        lines.push(page(st.history(hist, "c", 0, 10)))
        lines.push(one(st.get_at(hist, "a", 2)))
        lines.push(one(st.get_at(hist, "a", 4)))
        st.set_actor("erin")
        let _ = st.put("a", item(7))
        lines.push(page(st.history(hist, "a", 0, 10)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
[4 put dave public untrusted 3 | 3 delete carol public untrusted - | 2 put bob public untrusted 2 | 1 put alice public untrusted 1] more=false next=0
[8 delete - public untrusted - | 7 put - public untrusted 2 | 6 put - public untrusted 1] more=false next=0
[4 put dave public untrusted 3] more=false next=0
[5 put - public untrusted 9] more=false next=0
[] more=false next=0
S0013 store: no such version: no retained version was written at sequence 2
4 put dave public untrusted 3
[9 put erin public untrusted 7 | 4 put dave public untrusted 3] more=false next=0
"
    );
}

#[test]
fn what_is_retained_is_the_same_after_a_reopen_through_the_snapshot_and_for_a_reader() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        let _ = st.snapshot()
        st.set_actor("erin")
        let _ = st.put("b", item(1))"#
    );
    run_on(&mut host, &writer(&steps));
    let steps = r#"            lines.push(st.opened())
            lines.push(page(st.history(hist, "a", 0, 10)))
            lines.push(page(st.history(hist, "b", 0, 10)))
            lines.push(one(st.get_at(hist, "a", 4)))
            lines.push(one(st.get_at(hist, "a", 1)))"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "\
snapshot
[4 put dave public untrusted 3] more=false next=0
[6 put erin public untrusted 1 | 5 put - public untrusted 9] more=false next=0
4 put dave public untrusted 3
S0013 store: no such version: no retained version was written at sequence 1
"
    );
    // Without a snapshot, a reopen replays every version from the log.
    let mut host = world();
    run_on(&mut host, &writer(LIFE));
    let steps = r#"            lines.push(st.opened())
            lines.push(page(st.history(hist, "a", 0, 10)))"#;
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        "\
log
[4 put dave public untrusted 3 | 3 delete carol public untrusted - | 2 put bob public untrusted 2 | 1 put alice public untrusted 1] more=false next=0
"
    );
}

#[test]
fn a_store_that_names_no_actor_writes_what_it_always_did() {
    // The actor is in a record only when one was named, so a store with none
    // has records of the same size as before history.
    let mut a = world();
    let mut b = world();
    run_on(&mut a, &writer("        let _ = st.put(\"a\", item(1))"));
    run_on(
        &mut b,
        &writer("        st.set_actor(\"\")\n        let _ = st.put(\"a\", item(1))"),
    );
    let log = |h: &FakeHost| h.files_under("data");
    assert_eq!(log(&a), log(&b));
}

#[test]
fn the_history_errors_print_as_the_golden_file_says() {
    let mut out = String::new();
    let mut host = world();
    let printed = run_on(
        &mut host,
        r#"    let errors = [
        store.StoreError.Denied,
        store.StoreError.NoVersion(7),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.title())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#,
    );
    out.push_str("== every history error\n");
    out.push_str(&printed);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_history.txt");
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
