// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s batch with its history and revisions (spec #1073, ticket
//! #1116, ADR 0056; batch is #1082): every write of a batch gets the revision
//! (the record's sequence number) and the retained version that a single
//! `put` or `delete` at that number gets, with the batch's actor and label,
//! and a later write of one key in a batch wins. The versions come back the
//! same when the store is opened again from its log (the replay of a batch
//! record) and, after a snapshot, as the default retention keeps them. Each
//! program runs on the interpreter and natively (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, without_checkpoint};
use oska_run::FakeHost;

/// The record type, its codecs, the history capability `hist` over every key,
/// and `main` with `io`, `read` and `dir` on `/data`; `body` runs inside it.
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

fn capability_in(fs: Fs, dir: String) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to(dir), fs.write_only().restrict_to(dir), signer))
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    capability_in(fs, "/cp")
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("history key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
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
        r#"    let r = store.open(read, dir, key, {codec}, cp, |s: store.Store<Item>| {{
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

/// `a` by alice (1); then bob's batch (2) writes `a` twice and `b`; then
/// carol's batch (3) deletes `b` and writes `c`.
const LIFE: &str = r#"        st.set_actor("alice")
        let _ = st.put("a", item(1))
        st.set_actor("bob")
        let _ = st.batch([store.Write.put("a", item(2)), store.Write.put("b", item(5)), store.Write.put("a", item(3))])
        st.set_actor("carol")
        let _ = st.batch([store.Write.delete("b"), store.Write.put("c", item(7))])"#;

const SHOW: &str = r#"        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(page(st.history(hist, "b", 0, 10)))
        lines.push(page(st.history(hist, "c", 0, 10)))
        lines.push(show("a", st.get_rev("a")))
        lines.push(show("b", st.get_rev("b")))
        lines.push(show("c", st.get_rev("c")))"#;

const LIFE_SHOWN: &str = "\
[2 put bob public untrusted 3 | 1 put alice public untrusted 1] more=false next=0
[3 delete carol public untrusted - | 2 put bob public untrusted 5] more=false next=0
[3 put carol public untrusted 7] more=false next=0
a 2
b 0
c 3
";

#[test]
fn each_write_of_a_batch_has_its_revision_and_version_and_the_later_of_one_key_wins() {
    let mut host = world();
    let steps = format!("{LIFE}\n{SHOW}");
    assert_eq!(run_on(&mut host, &writer(&steps)), LIFE_SHOWN);
}

#[test]
fn a_batch_is_read_back_from_the_log_with_the_same_revisions_and_versions() {
    let mut host = world();
    run_on(&mut host, &writer(LIFE));
    let steps = format!("{SHOW}\n        lines.push(one(st.get_at(hist, \"a\", 2)))");
    let expected = format!("{LIFE_SHOWN}2 put bob public untrusted 3\n");
    assert_eq!(run_on(&mut host, &writer(&steps)), expected);
}

#[test]
fn a_conditional_write_after_a_batch_checks_the_batch_revision() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        match st.put_if("a", item(4), 1) {
            Ok(_) => lines.push("stale 1")
            Err(_) => lines.push("stale 0")
        }
        match st.put_if("a", item(4), 2) {
            Ok(_) => lines.push("fresh 1")
            Err(_) => lines.push("fresh 0")
        }
        lines.push(show("rev", st.get_rev("a")))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "stale 0\nfresh 1\nrev 4\n"
    );
}

#[test]
fn a_snapshot_after_a_batch_keeps_the_current_versions_and_reopens_the_same() {
    let mut host = world();
    let steps = format!("{LIFE}\n        let _ = st.snapshot()");
    run_on(&mut host, &writer(&steps));
    assert_eq!(
        run_on(&mut host, &writer(SHOW)),
        "\
[2 put bob public untrusted 3] more=false next=0
[] more=false next=0
[3 put carol public untrusted 7] more=false next=0
a 2
b 0
c 3
"
    );
}

#[test]
fn a_batch_of_a_protected_store_is_read_back_by_a_reader() {
    let mut host = protected_world();
    run_protected(&mut host, &writer(LIFE));
    let steps = r#"            lines.push(page(st.history(hist, "a", 0, 10)))
            lines.push(show("a", st.get_rev("a")))"#;
    assert_eq!(
        run_protected(&mut host, &reader(steps)),
        "\
[2 put bob public untrusted 3 | 1 put alice public untrusted 1] more=false next=0
a 2
"
    );
}
