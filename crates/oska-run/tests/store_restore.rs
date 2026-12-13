// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `diff` and `restore` (spec #1073, ticket #1117, ADR 0056):
//! a diff puts two versions of a key side by side with the label of each as
//! read, and `restore` writes an old version as a new write with the joined
//! label, never lowering it. `restore_if` is `restore` conditional on the
//! key's revision. A redacted or erased version is a typed error (`S0018`,
//! `S0019`). Each program runs on the interpreter and natively
//! (`common/mod.rs`) and must print the same. The printed errors are the
//! golden file `tests/golden/store_restore.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_restore`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{assert_refused, run_differential, without_checkpoint};
use oska_run::FakeHost;
use std::path::Path;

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

fn unit<T>(result: Result<T, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(_) => "ok"
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            "{{code}} {{message}}"
        }}
    }}
}}

fn diff(result: Result<store.Diff<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(d) => {{
            let a = version(d.from)
            let b = version(d.to)
            "{{a}} -> {{b}}"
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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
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

/// `a`: trusted 1 (seq 1, a validating codec), then untrusted 2 (seq 2).
fn trusted_then_untrusted(host: &mut FakeHost) {
    run_on(
        host,
        &writer_with("vcodec", "        let _ = st.put(\"a\", item(1))"),
    );
    run_on(host, &writer("        let _ = st.put(\"a\", item(2))"));
}

#[test]
fn restore_appends_a_new_write_and_never_lowers_the_label() {
    // The attack: version 1 was written trusted and a later write is
    // untrusted. A store that writes trusted (a validating codec) restores
    // version 1. The new write carries the join, untrusted, and not the
    // trusted label a fresh write through that store gets.
    let mut host = world();
    trusted_then_untrusted(&mut host);
    let body = r#"    let r = store.open(read, dir, key, vcodec, cp, |s: store.Store<Item>| {
        var st = s
        var lines: List<Untrusted<String>> = []
        lines.push(unit(st.restore(hist, "a", 1)))
        lines.push(show("revision", st.get_rev("a")))
        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(one(st.get_at(hist, "a", 3)))
        match st.label("a") {
            Some(l) => lines.push(label_text(l))
            None => lines.push("no label")
        }
        "\n".join(lines)
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        run_on(&mut host, body),
        "\
ok
revision 3
[3 put - public untrusted 1 | 2 put - public untrusted 2 | 1 put - public untrusted 1] more=false next=0
3 put - public untrusted 1
public untrusted
"
    );
}

#[test]
fn restore_is_a_new_write_so_the_old_version_stays_and_a_tombstone_restores_as_a_delete() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        lines.push(unit(st.restore(hist, "a", 2)))
        lines.push(show("revision", st.get_rev("a")))
        lines.push(unit(st.restore(hist, "a", 3)))
        lines.push(show("revision", st.get_rev("a")))
        lines.push(page(st.history(hist, "a", 0, 10)))
        lines.push(unit(st.restore(hist, "a", 1)))
        lines.push(page(st.history(hist, "a", 0, 10)))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
ok
revision 6
ok
revision 0
[7 delete - public untrusted - | 6 put - public untrusted 2 | 4 put dave public untrusted 3 | 3 delete carol public untrusted - | 2 put bob public untrusted 2 | 1 put alice public untrusted 1] more=false next=0
ok
[8 put - public untrusted 1 | 7 delete - public untrusted - | 6 put - public untrusted 2 | 4 put dave public untrusted 3 | 3 delete carol public untrusted - | 2 put bob public untrusted 2 | 1 put alice public untrusted 1] more=false next=0
"
    );
}

#[test]
fn restore_names_the_actor_of_the_restoring_store() {
    let mut host = world();
    let steps = r#"        st.set_actor("alice")
        let _ = st.put("a", item(1))
        st.set_actor("erin")
        lines.push(unit(st.restore(hist, "a", 1)))
        lines.push(one(st.get_at(hist, "a", 2)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "ok\n2 put erin public untrusted 1\n"
    );
}

/// A restore on a store under a checkpoint, and a reader of it after.
#[test]
fn restore_on_a_protected_store_is_a_new_write_the_checkpoint_covers() {
    let mut host = protected_world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        lines.push(unit(st.restore(hist, "a", 2)))
        lines.push(show("revision", st.get_rev("a")))"#
    );
    assert_eq!(
        run_protected(&mut host, &writer(&steps)),
        "ok\nrevision 6\n"
    );
    let steps = r#"            lines.push(page(st.history(hist, "a", 0, 2)))"#;
    assert_eq!(
        run_protected(&mut host, &reader(steps)),
        "[6 put - public untrusted 2 | 4 put dave public untrusted 3] more=true next=4\n"
    );
}

#[test]
fn restore_if_writes_only_when_the_key_is_still_at_the_revision() {
    let mut host = world();
    let steps = format!(
        "{LIFE}\n{}",
        r#"        lines.push(unit(st.restore_if(hist, "a", 2, 3)))
        lines.push(show("revision", st.get_rev("a")))
        lines.push(unit(st.restore_if(hist, "a", 2, 4)))
        lines.push(show("revision", st.get_rev("a")))
        lines.push(unit(st.restore_if(hist, "zzz", 1, 0)))
        lines.push(unit(st.restore_if(hist, "a", 99, 0)))
        lines.push(show("revision", st.get_rev("a")))"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
S0012 store: conflict: expected revision 3, the key is at revision 4
revision 4
ok
revision 6
S0015 store: no such version: no retained version was written at sequence 1
S0015 store: no such version: no retained version was written at sequence 99
revision 6
"
    );
}

#[test]
fn restore_needs_a_history_capability_that_covers_the_key_and_writes_nothing_otherwise() {
    let mut host = world();
    let steps = r#"        let _ = st.put("a", item(1))
        let _ = st.put("b", item(2))
        let narrow = hist.narrow("b")
        lines.push(unit(st.restore(narrow, "a", 1)))
        lines.push(unit(st.restore_if(narrow, "a", 1, 5)))
        lines.push(unit(st.restore(narrow, "b", 2)))
        lines.push(show("revision a", st.get_rev("a")))
        lines.push(show("revision b", st.get_rev("b")))
        let other = store.History.new(read, "")
        lines.push(unit(st.restore(other, "a", 1)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
S0014 store: history denied: the capability does not cover this key in this store
S0014 store: history denied: the capability does not cover this key in this store
ok
revision a 1
revision b 3
ok
"
    );
    assert_refused(
        &program(
            r#"    let _ = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.restore("a", 1)
        0
    })"#,
        ),
        "E0220",
    );
}

#[test]
fn a_reader_cannot_restore() {
    assert_refused(
        &program(
            r#"    match store.read_protected(read, key, codec, cp) {
        Ok(st) => {
            let _ = st.restore(hist, "a", 1)
        }
        Err(_) => {}
    }"#,
        ),
        "E0228",
    );
}

#[test]
fn a_diff_has_both_sides_with_the_label_each_is_read_with() {
    let mut host = world();
    trusted_then_untrusted(&mut host);
    let steps = r#"        lines.push(diff(st.diff(hist, "a", 1, 2)))
        lines.push(diff(st.diff(hist, "a", 2, 2)))
        lines.push(diff(st.diff(hist, "a", 2, 1)))
        lines.push(diff(st.diff(hist, "a", 1, 7)))
        lines.push(diff(st.diff(hist, "a", 7, 1)))
        lines.push(diff(st.diff(hist.narrow("b"), "a", 1, 2)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
1 put - public untrusted 1 -> 2 put - public untrusted 2
2 put - public untrusted 2 -> 2 put - public untrusted 2
2 put - public untrusted 2 -> 1 put - public untrusted 1
S0015 store: no such version: no retained version was written at sequence 7
S0015 store: no such version: no retained version was written at sequence 7
S0014 store: history denied: the capability does not cover this key in this store
"
    );
}

#[test]
fn a_later_untrusted_write_changes_the_label_of_both_sides_of_a_diff_in_either_order() {
    // Versions 1 and 2 are trusted and read so. Then an untrusted write (3)
    // lands: both older sides now read untrusted, whichever way round.
    let mut host = world();
    run_on(
        &mut host,
        &writer_with(
            "vcodec",
            "        let _ = st.put(\"a\", item(1))\n        let _ = st.put(\"a\", item(2))",
        ),
    );
    let steps = r#"        lines.push(diff(st.diff(hist, "a", 1, 2)))
        let _ = st.put("a", item(3))
        lines.push(diff(st.diff(hist, "a", 1, 2)))
        lines.push(diff(st.diff(hist, "a", 2, 1)))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "\
1 put - public trusted 1 -> 2 put - public trusted 2
1 put - public untrusted 1 -> 2 put - public untrusted 2
2 put - public untrusted 2 -> 1 put - public untrusted 1
"
    );
}

#[test]
fn a_diff_of_a_delete_and_a_put_differs_and_a_reader_can_diff() {
    let mut host = world();
    run_on(&mut host, &writer(LIFE));
    let reader_steps = r#"        lines.push(diff(st.diff(hist, "a", 2, 3)))
        lines.push(diff(st.diff(hist, "a", 3, 4)))"#;
    assert_eq!(
        run_on(&mut host, &reader(reader_steps)),
        "\
2 put bob public untrusted 2 -> 3 delete carol public untrusted -
3 delete carol public untrusted - -> 4 put dave public untrusted 3
"
    );
}

#[test]
fn diff_and_restore_errors_print_as_the_golden_file_says() {
    let mut out = String::new();
    let mut host = world();
    let printed = run_on(
        &mut host,
        r#"    let errors = [
        store.StoreError.Redacted(5),
        store.StoreError.Erased(6),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.title())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#,
    );
    out.push_str("== the redacted and erased errors\n");
    out.push_str(&printed);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_restore.txt");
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
