// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `open_migrating` (spec #1073, ticket #1125, ADR 0056
//! amendment): a store is opened, read through the upcasters, and a snapshot
//! at the codec's schema version is written after a `migrate` record that
//! names the old and new fingerprints and the actor. The programs are Oska
//! programs on a `FakeHost`, run on the interpreter; the first test, the
//! store it starts from and the protected migration also run natively and
//! must print the same (`common/mod.rs`), because a native run costs a
//! compile each. The crash sweeps run over `oska_run::CrashHost`. Every open
//! and commit of a protected store signs, which the interpreter does in some
//! 0.3 s each, so all but two of the tests run on a store with no checkpoint
//! (`without_checkpoint`), and without the capability, whose signing key costs
//! 0.6 s a run (`without_signer`). A program that a sweep runs again is checked
//! once (`run_interpreted`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted, without_checkpoint, without_signer};
use oska_run::{run, CrashHost, FakeHost, FakeWorld, Tears};
use std::sync::OnceLock;

/// The record type, the codecs of versions 1 to 3, and `main` with `io`,
/// `read`, `dir` and `hist` on `/data`; `body` runs inside it.
///
/// Version 1 is `{name, qty}`. Version 2 is `{name, qty, note}` with a
/// required `note`, read from version 1 by a function that adds the note
/// `upcast` (`v2`), or with an optional one read directly (`v2_direct`).
/// Version 3 is version 2 again, so the change from 2 to 3 is compatible.
fn program(body: &str) -> String {
    format!(
        r#"use std.json
use std.ed25519
use std.store

struct Item {{ name: Untrusted<String>, qty: Int, note: Untrusted<String> }}

fn v1_to(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
    ])
}}

fn v2_to(item: Item) -> json.Value {{
    json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(item.name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(item.qty))),
        json.Member(key: "note", value: json.Value.Text(item.note)),
    ])
}}

fn from_value(v: json.Value) -> Option<Item> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    let note = match v.text("note") {{
        Some(n) => n
        None => "none"
    }}
    Some(Item(name: name, qty: qty, note: note))
}}

fn v1_schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
    ])
}}

fn v2_schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
        json.Field.optional("note", json.Schema.string()),
    ])
}}

fn strict_schema() -> json.Schema {{
    json.Schema.object([
        json.Field.required("name", json.Schema.string()),
        json.Field.required("qty", json.Schema.integer()),
        json.Field.required("note", json.Schema.string()),
    ])
}}

fn add_note(v: json.Value) -> Option<json.Value> {{
    let name = v.text("name")?
    let qty = v.int("qty")?
    Some(json.Value.Object([
        json.Member(key: "name", value: json.Value.Text(name)),
        json.Member(key: "qty", value: json.Value.Number(json.Number.from_int(qty))),
        json.Member(key: "note", value: json.Value.Text("upcast")),
    ]))
}}

fn refuse(v: json.Value) -> Option<json.Value> {{
    None
}}

fn plain() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value)
}}

fn v1() -> store.Codec<Item> {{
    store.Codec.new(v1_to, from_value).versioned(1, v1_schema(), [])
}}

fn v2() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, strict_schema(), [store.Upcaster.new(1, v1_schema(), add_note)])
}}

fn v2_direct() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, v2_schema(), [store.Upcaster.direct(1, v1_schema())])
}}

fn v2_strict_direct() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, strict_schema(), [store.Upcaster.direct(1, v1_schema())])
}}

fn v2_refusing() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, strict_schema(), [store.Upcaster.new(1, v1_schema(), refuse)])
}}

fn v2_without_upcaster() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(2, strict_schema(), [])
}}

fn v3() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(3, v2_schema(), [store.Upcaster.new(2, strict_schema(), unchanged)])
}}

fn v3_from_1() -> store.Codec<Item> {{
    store.Codec.new(v2_to, from_value).versioned(3, v2_schema(), [store.Upcaster.new(1, v1_schema(), add_note), store.Upcaster.new(2, strict_schema(), unchanged)])
}}

fn subject_write(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>, erasure: store.Erasure, random: Random, qty: Int) -> Untrusted<String> {{
    let r = store.open_with(read, dir, key, codec, cp, erasure, |s: store.Store<Item>| {{
        var st = s
        match st.put_subject(erasure, random, "alice", "a1", item("a1", qty)) {{
            Ok(()) => "wrote"
            Err(e) => failed(e)
        }}
    }})
    match r {{
        Ok(text) => text
        Err(e) => failed(e)
    }}
}}

fn plain_snapshot(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>) -> Untrusted<String> {{
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        match st.snapshot() {{
            Ok(()) => "snapshot"
            Err(e) => failed(e)
        }}
    }})
    match r {{
        Ok(text) => text
        Err(e) => failed(e)
    }}
}}

fn subject_read(cp: store.CheckpointCapability, read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>, erasure: store.Erasure) -> Untrusted<String> {{
    match store.read_with(read, key, codec, cp, erasure) {{
        Ok(st) => {{
            match st.get_subject("a1") {{
                Ok(Some(i)) => show(i)
                Ok(None) => "none"
                Err(e) => failed(e)
            }}
        }}
        Err(e) => failed(e)
    }}
}}

fn opened_of(cp: store.CheckpointCapability, read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>) -> Untrusted<String> {{
    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => st.opened()
        Err(e) => failed(e)
    }}
}}

fn unchanged(v: json.Value) -> Option<json.Value> {{
    Some(v)
}}

fn item(name: Untrusted<String>, qty: Int) -> Item {{
    Item(name: name, qty: qty, note: "new")
}}

fn show(i: Item) -> Untrusted<String> {{
    let n = i.name
    let q = i.qty
    let note = i.note
    "{{n}} {{q}} {{note}}"
}}

fn failed(e: store.StoreError) -> Untrusted<String> {{
    let code = e.code()
    let message = e.message()
    "{{code}} {{message}}"
}}

/// `seq op actor qty note`.
fn version(v: store.Version<Item>) -> Untrusted<String> {{
    let actor = if v.actor.len() == 0 {{ "-" }} else {{ v.actor }}
    let what = match v.value {{
        Some(i) => "{{i.qty}} {{i.note}}"
        None => "-"
    }}
    "{{v.seq}} {{v.op}} {{actor}} {{what}}"
}}

fn page(result: Result<store.Versions<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(p) => {{
            var out: List<Untrusted<String>> = []
            for v in p.items {{
                out.push(version(v))
            }}
            let items = " | ".join(out)
            "[{{items}}]"
        }}
        Err(e) => failed(e)
    }}
}}

/// One line for each migration: its sequence number, versions, actor, and
/// whether the two fingerprints are 64 hex characters that differ.
fn chain(ms: List<store.Migration>) -> Untrusted<String> {{
    var out: List<Untrusted<String>> = []
    for m in ms {{
        let seq = m.seq
        let from = m.from
        let to = m.to
        let actor = m.actor
        let printed = if m.to_print.len() == 64 && m.to_print != m.from_print {{ "true" }} else {{ "false" }}
        out.push("m{{seq}} v{{from}}>v{{to}} by {{actor}} {{printed}}")
    }}
    "; ".join(out)
}}

fn write(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>, name: Untrusted<String>, qty: Int) -> Untrusted<String> {{
    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        match st.put(name, item(name, qty)) {{
            Ok(()) => "wrote"
            Err(e) => failed(e)
        }}
    }})
    match r {{
        Ok(text) => text
        Err(e) => failed(e)
    }}
}}

/// `open_migrating`: the chain and the snapshot sequence the body sees, or the error.
fn migrate(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>, actor: Untrusted<String>) -> Untrusted<String> {{
    let r = store.open_migrating(read, dir, key, codec, cp, actor, |s: store.Store<Item>| {{
        let d = s.describe()
        let seq = d.sequence
        let snap = d.snapshot
        let format = d.format
        let c = chain(s.migrations())
        "[{{c}}] seq {{seq}} snapshot {{snap}} format {{format}}"
    }})
    match r {{
        Ok(text) => text
        Err(e) => failed(e)
    }}
}}

/// What a reader sees: the values of `a` and `b`, the chain and the
/// snapshot's sequence number.
fn dump(cp: store.CheckpointCapability, read: DirRead, key: Secret<Bytes>, codec: store.Codec<Item>) -> Untrusted<String> {{
    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
            for name in ["a", "b"] {{
                match st.get(name) {{
                    Some(i) => lines.push(show(i))
                    None => lines.push("missing")
                }}
            }}
            let c = chain(st.migrations())
            let snap = st.describe().snapshot
            lines.push("[{{c}}] snapshot {{snap}}")
            "\n".join(lines)
        }}
        Err(e) => failed(e)
    }}
}}

fn history_of(cp: store.CheckpointCapability, read: DirRead, dir: DirWrite, key: Secret<Bytes>, codec: store.Codec<Item>, hist: store.History, name: Untrusted<String>) -> Untrusted<String> {{
    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => page(st.history(hist, name, 0, 20))
        Err(e) => failed(e)
    }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs, random: Random) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("migrate key".to_bytes())
    let hist = store.History.new(read, "")
    let erasure = store.Erasure.new(fs.read_only().restrict_to("/keys"), fs.write_only().restrict_to("/keys"))
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
{body}
    Ok(())
}}
"#
    )
}

fn check(out: &oska_run::RunOutcome, body: &str) {
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
}

/// The program for `body` on a store with no checkpoint: the checkpoint calls
/// are the unprotected ones and the capability, whose signing key costs the
/// interpreter some 0.6 s on every run, is not made.
fn unprotected_program(body: &str) -> String {
    without_signer(&without_checkpoint(&program(body)))
}

/// Runs `body` on a store with no checkpoint (see `without_checkpoint`),
/// on the interpreter and natively. Native runs cost a compile each, so only
/// the tests that are about the run itself use this one.
fn run_on_both(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &unprotected_program(body), &[]);
    check(&out, body);
    out.stdout
}

/// Runs `body` on a store with no checkpoint, on the interpreter.
fn run_on(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &unprotected_program(body), &[]);
    check(&out, body);
    out.stdout
}

/// `body` as written, on a store under a checkpoint, on the interpreter.
fn run_protected(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    check(&out, body);
    out.stdout
}

/// `body` as written, on a store under a checkpoint, on the interpreter and
/// natively.
fn run_protected_both(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    check(&out, body);
    out.stdout
}

/// The interpreter alone on a store with no checkpoint, for the sweep.
fn interpreted(host: &mut FakeHost, body: &str) -> String {
    run_on(host, body)
}

/// An empty store with no checkpoint: an empty log is what `open_unprotected`
/// takes for an existing store.
fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
        .with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
}

fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

fn write(codec: &str, name: &str, qty: i64) -> String {
    format!("    io.println(write(cp, read, dir, key, {codec}(), \"{name}\", {qty}))?\n")
}

fn migrate(codec: &str, actor: &str) -> String {
    format!("    io.println(migrate(cp, read, dir, key, {codec}(), \"{actor}\"))?\n")
}

fn dump(codec: &str) -> String {
    format!("    io.println(dump(cp, read, key, {codec}()))?\n")
}

fn history_of(codec: &str, name: &str) -> String {
    format!("    io.println(history_of(cp, read, dir, key, {codec}(), hist, \"{name}\"))?\n")
}

/// `a` and `b` written by version 1: sequences 1 and 2.
fn old_store() -> FakeHost {
    static OLD: OnceLock<FakeWorld> = OnceLock::new();
    let made = OLD.get_or_init(|| {
        let mut host = world();
        let steps = format!("{}{}", write("v1", "a", 1), write("v1", "b", 2));
        assert_eq!(run_on_both(&mut host, &steps), "wrote\nwrote\n");
        host.world()
    });
    FakeHost::from_world(made.clone())
}

fn log_lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .expect("the log")
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_migration_appends_a_migrate_record_and_writes_a_snapshot_at_the_new_version() {
    let mut host = old_store();
    assert_eq!(log_lines(&host).len(), 2);
    assert!(host.file("data/snapshot").is_none());
    // The migrate record is sequence 3, the snapshot ends at it, and the format version is the one the store had.
    let out = run_on_both(&mut host, &migrate("v2", "ada"));
    assert_eq!(out, "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6\n");
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(
        log_lines(&host).len(),
        1,
        "the log's front is dropped: only the migrate record stays"
    );
    // Read at the new version, the values are the upcast ones and the chain shows the migration.
    assert_eq!(
        run_on(&mut host, &dump("v2")),
        "a 1 upcast\nb 2 upcast\n[m3 v1>v2 by ada true] snapshot 3\n"
    );
    // The snapshot is at version 2: the old codec cannot read it.
    assert_eq!(
        run_on(&mut host, &dump("v1")),
        "S0016 store: unreadable schema: schema version 2: newer than the codec's version 1\n"
    );
    // A second migration of the same store has nothing to do: no record, no snapshot.
    let before = copy(&host);
    let out = run_on(&mut host, &migrate("v2", "bob"));
    assert_eq!(out, "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6\n");
    assert_eq!(
        host.files_under("data"),
        before.files_under("data"),
        "a store at the codec's version is not written"
    );
}

#[test]
fn the_chain_keeps_each_migration_and_its_actor_across_later_writes_and_snapshots() {
    let mut host = old_store();
    let steps = format!(
        "{}{}{}{}",
        migrate("v2", "ada"),
        write("v2", "a", 10),
        migrate("v3", "bob"),
        dump("v3"),
    );
    // The second migration starts from version 2: records of the log written at 2 are read, and the snapshot ends at the new record.
    assert_eq!(
        run_on(&mut host, &steps),
        "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6\nwrote\n[m3 v1>v2 by ada true; m5 v2>v3 by bob true] seq 5 snapshot 5 format 6\na 10 new\nb 2 upcast\n[m3 v1>v2 by ada true; m5 v2>v3 by bob true] snapshot 5\n"
    );
    // A snapshot by a plain `open` keeps the chain too.
    let steps = format!(
        "{}    let _ = store.open(read, dir, key, v3(), cp, |s: store.Store<Item>| {{\n        var st = s\n        st.snapshot()\n    }})\n{}",
        write("v3", "c", 3),
        dump("v3"),
    );
    let out = run_on(&mut host, &steps);
    assert!(
        out.ends_with("[m3 v1>v2 by ada true; m5 v2>v3 by bob true] snapshot 6\n"),
        "{out}"
    );
    // `verify` reads the chain as damage-free: a migrate record is a record like any other.
    let out = run_on(
        &mut host,
        "    match store.verify(read, key) {\n        Ok(r) => io.println(if r.ok { \"true good\" } else { \"damaged\" })?\n        Err(e) => io.println(failed(e))?\n    }\n",
    );
    assert_eq!(out, "true good\n");
}

#[test]
fn an_incompatible_or_unreadable_change_is_refused_with_a_typed_error_and_nothing_is_written() {
    let host = old_store();
    let cases: [(&str, &str, &str); 5] = [
        // The codec's own versions break the rules: Incompatible.
        (
            "v2_strict_direct",
            "ada",
            "S0017 store: incompatible schema: version 1 to 2: ",
        ),
        // No upcaster from the store's version: Schema.
        (
            "v2_without_upcaster",
            "ada",
            "S0016 store: unreadable schema: line 1: schema version 1: no upcaster from version 1",
        ),
        // An upcaster that refuses a value: Content.
        (
            "v2_refusing",
            "ada",
            "S0004 store: corrupt log: line 1: an upcaster from version 1 did not accept the value",
        ),
        // No actor, and a codec with no version: Migration.
        (
            "v2",
            "",
            "S0030 store: migration refused: a migration names its actor",
        ),
        (
            "plain",
            "ada",
            "S0030 store: migration refused: the codec declares no schema version",
        ),
    ];
    for (codec, actor, expected) in cases {
        let mut tried = copy(&host);
        let out = run_on(&mut tried, &migrate(codec, actor));
        assert!(out.starts_with(expected), "{codec}: {out}");
        assert_eq!(
            tried.files_under("data"),
            host.files_under("data"),
            "{codec}: a refused migration writes nothing"
        );
    }
    // A store at version 2, migrated by a codec of version 1: Schema, and nothing is written.
    let mut tried = copy(&host);
    assert!(run_on(&mut tried, &migrate("v2", "ada")).starts_with("[m3"));
    let done = copy(&tried);
    assert_eq!(
        run_on(&mut tried, &migrate("v1", "ada")),
        "S0016 store: unreadable schema: schema version 2: newer than the codec's version 1\n"
    );
    assert_eq!(tried.files_under("data"), done.files_under("data"));
}

#[test]
fn an_empty_store_has_nothing_to_migrate() {
    // A new store with no records: nothing is older than the codec's version, so nothing is written.
    let mut host = world();
    let out = run_on(&mut host, &migrate("v2", "ada"));
    assert_eq!(out, "[] seq 0 snapshot 0 format 2\n");
    assert!(host.file("data/snapshot").is_none());
}

const KEEP_3: &str = "store.Retention.last_versions(3)";
const WINDOW_2: &str = "store.Retention.last_sequences(2)";

/// A store made with `policy`, then made into one from before checkpoints
/// (its `log` and `retention` files), with `a` written by version 1 `writes`
/// times (sequences 1 to `writes`).
fn retaining(policy: &str, writes: i64) -> FakeHost {
    let mut made = protected_world();
    let open = format!(
        "    let r = store.open_retaining(read, dir, key, v1(), cp, {policy}, |s: store.Store<Item>| {{ 1 }})\n    match r {{\n        Ok(_) => io.println(\"made\")?\n        Err(e) => io.println(failed(e))?\n    }}\n"
    );
    assert_eq!(run_protected(&mut made, &open), "made\n");
    let mut host = world();
    for name in ["log", "retention"] {
        if let Some(text) = made.file(&format!("data/{name}")) {
            host = copy(&host).with_file(&format!("data/{name}"), text);
        }
    }
    let steps: String = (1..=writes).map(|n| write("v1", "a", n)).collect();
    let expected = "wrote\n".repeat(usize::try_from(writes).expect("count"));
    assert_eq!(run_on(&mut host, &steps), expected);
    host
}

#[test]
fn the_migration_snapshot_applies_the_retention_policy_and_writes_the_kept_versions_at_the_new_version(
) {
    // The default keeps the current version only, as any snapshot does.
    let mut host = world();
    let steps = format!(
        "{}{}{}{}{}",
        write("v1", "a", 1),
        write("v1", "a", 2),
        write("v1", "a", 3),
        migrate("v2", "ada"),
        history_of("v2", "a")
    );
    assert_eq!(
        run_on(&mut host, &steps),
        "wrote\nwrote\nwrote\n[m4 v1>v2 by ada true] seq 4 snapshot 4 format 6\n[3 put - 3 upcast]\n"
    );
    // A policy that keeps three versions keeps them, each upcast and written at version 2.
    let mut host = retaining(KEEP_3, 4);
    let steps = format!("{}{}", migrate("v2", "ada"), history_of("v2", "a"));
    assert_eq!(
        run_on(&mut host, &steps),
        "[m5 v1>v2 by ada true] seq 5 snapshot 5 format 6\n[4 put - 4 upcast | 3 put - 3 upcast | 2 put - 2 upcast]\n"
    );
    // The policy is the store's own: describe shows it, and the old codec cannot read what was kept.
    let out = run_on(&mut host, &history_of("v1", "a"));
    assert!(out.starts_with("S0016 "), "{out}");
}

#[test]
fn the_migrate_record_does_not_cost_a_sequence_window_any_history() {
    // Three writes, and a window of the last two sequence numbers. A snapshot at sequence 3 keeps the versions at 2 and 3. The migrate record takes sequence 4, but a migration must not cost history beyond the policy: the window of the migration's snapshot is counted as if the record were not there, so it keeps the same two.
    let mut host = retaining(WINDOW_2, 3);
    let mut plain = copy(&host);
    let steps = "    let _ = store.open_unprotected(read, dir, key, v1(), |s: store.Store<Item>| {\n        var st = s\n        st.snapshot()\n    })\n";
    assert_eq!(run_on(&mut plain, steps), "");
    assert_eq!(
        run_on(&mut plain, &history_of("v1", "a")),
        "[3 put - 3 new | 2 put - 2 new]\n".replace(" new", " none")
    );
    let steps = format!("{}{}", migrate("v2", "ada"), history_of("v2", "a"));
    assert_eq!(
        run_on(&mut host, &steps),
        "[m4 v1>v2 by ada true] seq 4 snapshot 4 format 6\n[3 put - 3 upcast | 2 put - 2 upcast]\n"
    );
}

/// What the store prints once it is read at version 2 by a plain reader: `a` and `b` are there, upcast or migrated.
const AFTER: &str = "a 1 upcast\nb 2 upcast\n";

#[test]
fn a_crash_at_each_step_of_a_migration_leaves_a_store_that_opens_and_migrates_again() {
    let start = old_store();
    let mut host = CrashHost::new(copy(&start));
    let out = run(
        &unprotected_program(&migrate("v2", "ada")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // The store opens and reads at the new version: the old files are read through the upcaster, the new are the snapshot.
        // A writer that is not migrating opens it too (a crash after the migrate record leaves one): one program reads, then writes.
        let both = interpreted(&mut fs, &format!("{}{}", dump("v2"), write("v2", "c", 3)));
        let read = both.strip_suffix("wrote\n");
        assert!(
            read.is_some_and(|read| read.starts_with(AFTER)),
            "after {}: {both}",
            crash.describe()
        );
        let mut fs = FakeHost::from_world(crash.fs.world());
        // The migration again, from whatever the crash left: one migrate record, and the snapshot ends at it.
        let again = interpreted(&mut fs, &migrate("v2", "ada"));
        assert_eq!(
            again,
            "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6\n",
            "after {}: {again}",
            crash.describe()
        );
        let read = interpreted(&mut fs, &dump("v2"));
        assert_eq!(
            read,
            format!("{AFTER}[m3 v1>v2 by ada true] snapshot 3\n"),
            "after {}",
            crash.describe()
        );
    });
    assert!(crashes > 5, "{crashes}");
}

#[test]
fn a_migration_under_a_checkpoint_signs_at_the_snapshots_sequence_and_a_rolled_back_store_is_refused(
) {
    let mut host = protected_world();
    let steps = format!("{}{}", write("v1", "a", 1), write("v1", "b", 2));
    assert_eq!(run_protected(&mut host, &steps), "wrote\nwrote\n");
    let before = (
        host.file("data/log").expect("log").to_string(),
        host.file("cp/checkpoint").expect("checkpoint").to_string(),
    );
    assert!(before.1.contains("\"seq\":2"), "{}", before.1);
    let out = run_protected_both(&mut host, &migrate("v2", "ada"));
    assert_eq!(out, "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6\n");
    // The checkpoint is at the migration snapshot's sequence number, as for any snapshot.
    let checkpoint = host.file("cp/checkpoint").expect("checkpoint");
    assert!(checkpoint.contains("\"seq\":3"), "{checkpoint}");
    assert_eq!(
        run_protected(&mut host, &dump("v2")),
        "a 1 upcast\nb 2 upcast\n[m3 v1>v2 by ada true] snapshot 3\n"
    );
    // The two records of before the migration, put back over the migrated store: the checkpoint is ahead of them.
    let mut rolled = copy(&host).with_file("data/log", &before.0);
    let out = run_protected(&mut rolled, &dump("v2"));
    // The snapshot (sequence 3) is ahead of the cut log: refused, whichever of the two checks sees it first.
    assert!(
        out.starts_with("S0005 ") || out.starts_with("S0010 "),
        "{out}"
    );
}

// ---- a migrate record that a crash left, and a later codec -------------------------------

/// The world a crash of `open_migrating` leaves with the `migrate` record in the log and no snapshot: the first crash of a sweep whose log has three lines and which has no snapshot file.
fn pending_world() -> FakeHost {
    let mut host = CrashHost::new(old_store());
    let out = run(
        &unprotected_program(&migrate("v2", "ada")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut found = None;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        let fs = FakeHost::from_world(crash.fs.world());
        if found.is_none()
            && fs.file("data/snapshot").is_none()
            && fs.file("data/log").is_some_and(|l| l.lines().count() == 3)
        {
            found = Some(fs);
        }
    });
    found.expect("a crash between the migrate record and the snapshot")
}

#[test]
fn a_migrate_left_by_a_crash_is_finished_by_its_own_codec_and_superseded_by_a_newer_one() {
    // The same codec: the snapshot alone, no second record.
    let mut host = pending_world();
    assert_eq!(
        run_on(&mut host, &migrate("v2", "bob")),
        "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6\n"
    );
    // A newer codec: the crashed record was to version 2, so this is another migration, from version 2.
    let mut host = pending_world();
    assert_eq!(
        run_on(&mut host, &migrate("v3_from_1", "bob")),
        "[m3 v1>v2 by ada true; m4 v2>v3 by bob true] seq 4 snapshot 4 format 6\n"
    );
    assert_eq!(
        run_on(&mut host, &dump("v3_from_1")),
        "a 1 upcast\nb 2 upcast\n[m3 v1>v2 by ada true; m4 v2>v3 by bob true] snapshot 4\n"
    );
    // A plain open that writes after the crash, then a migration: the log still holds version 1 records, so a second record for the same version change is written. One logical migration can leave two records; the chain shows both with their actors.
    let mut host = pending_world();
    let steps = format!("{}{}", write("v2", "c", 3), migrate("v2", "bob"));
    assert_eq!(
        run_on(&mut host, &steps),
        "wrote\n[m3 v1>v2 by ada true; m5 v1>v2 by bob true] seq 5 snapshot 5 format 6\n"
    );
}

// ---- subject records ---------------------------------------------------------------------

/// A protected store with one subject record written by version 1, on the interpreter (the subject's key is random).
fn subject_store() -> FakeHost {
    let mut host = protected_world();
    let body = "    io.println(subject_write(cp, read, dir, key, v1(), erasure, random, 7))?\n";
    let out = run_interpreted(&mut host, &program(body), &[]);
    check(&out, body);
    assert_eq!(out.stdout, "wrote\n");
    host
}

fn interpreted_protected(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    check(&out, body);
    out.stdout
}

const SUBJECT_REFUSED: &str = "S0030 store: migration refused: a subject's record was written at an older schema version, which a snapshot would not upcast: write it again with put_subject\n";

#[test]
fn a_subject_record_at_an_older_version_is_refused_by_a_migration_and_by_a_plain_snapshot() {
    let mut host = subject_store();
    let before = host.files_under("data");
    let before_cp = host.files_under("cp");
    // The migration is refused before anything is written, the torn-tail repair and the policy file included.
    let out = interpreted_protected(&mut host, &migrate("v2", "ada"));
    assert_eq!(out, SUBJECT_REFUSED);
    // A plain snapshot at version 2 over the live version 1 record would write it as version 2 and read it back without its upcaster: it is refused too.
    let out = interpreted_protected(
        &mut host,
        "    io.println(plain_snapshot(cp, read, dir, key, v2()))?\n",
    );
    assert_eq!(out, SUBJECT_REFUSED);
    assert_eq!(host.files_under("data"), before);
    assert_eq!(host.files_under("cp"), before_cp);
    // The record still reads, upcast, with the erasure capability.
    let out = interpreted_protected(
        &mut host,
        "    io.println(subject_read(cp, read, key, v2(), erasure))?\n",
    );
    assert_eq!(out, "a1 7 upcast\n");
    // Written again at version 2, the record is current: a snapshot takes it and it reads the same.
    let steps = "    io.println(subject_write(cp, read, dir, key, v2(), erasure, random, 8))?\n    io.println(plain_snapshot(cp, read, dir, key, v2()))?\n    io.println(subject_read(cp, read, key, v2(), erasure))?\n";
    assert_eq!(
        interpreted_protected(&mut host, steps),
        "wrote\nsnapshot\na1 8 new\n"
    );
}

#[test]
fn an_unprotected_migration_refuses_a_store_with_a_subject_record_too() {
    let protected = subject_store();
    let log = protected.file("data/log").expect("log").to_string();
    let mut host = world().with_file("data/log", &log);
    let before = host.files_under("data");
    assert_eq!(run_on(&mut host, &migrate("v2", "ada")), SUBJECT_REFUSED);
    // The lock file is made by every open; nothing else is written.
    let mut after = host.files_under("data");
    after.remove(".oska-lock");
    assert_eq!(after, before);
}

// ---- forged records ----------------------------------------------------------------------

/// The line `hash header nonce+seal` that Oska's own sealing makes for `plain` under the key of purpose `purpose` (`key 2`, `snapshot key 1`), for the store key of these tests. An attacker who holds the store key writes one like it, so only the rules of replay stand in the way.
fn forged_line(header: &str, plain: &str, purpose: &str) -> String {
    let hex = |text: &str| text.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let src = format!(
        r#"use std.chacha20poly1305
use std.hkdf
use std.sha2

fn main(io: Stdout) -> Result<(), IoError> {{
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("migrate key".to_bytes()))
    let enc = hkdf.expand(prk, "{purpose}".to_bytes(), 32)
    let nonce = Bytes.from_hex("000000000000000000000001").unwrap_or(Bytes.new())
    let header = Bytes.from_hex("{}").unwrap_or(Bytes.new())
    match enc {{
        Some(k) => {{
            match chacha20poly1305.seal(k, nonce, header, Secret.new(Bytes.from_hex("{}").unwrap_or(Bytes.new()))) {{
                Some(sealed) => {{
                    let nonce_hex = nonce.to_hex()
                    let sealed_hex = sealed.expose().to_hex()
                    let head_text = header.to_text().unwrap_or("")
                    let body = "{{head_text}} {{nonce_hex}}{{sealed_hex}}"
                    let id = sha2.sha256(body.to_bytes()).to_hex()
                    io.println("{{id}} {{body}}")?
                }}
                None => io.println("no seal")?
            }}
        }}
        None => io.println("no key")?
    }}
    Ok(())
}}
"#,
        hex(header),
        hex(plain)
    );
    let mut host = FakeHost::new();
    let out = run_interpreted(&mut host, &src, &[]);
    check(&out, "forged_line");
    out.stdout.trim_end().to_string()
}

/// The header of the log's last line with its sequence number and link made those of the record after it.
fn next_header(log: &str) -> (String, String) {
    let last = log.lines().last().expect("a line");
    let (id, rest) = last.split_once(' ').expect("hash and body");
    let header = rest.split_once(' ').expect("header and seal").0;
    let seq: u64 = header
        .split("\"seq\":")
        .nth(1)
        .and_then(|t| t.split(',').next())
        .and_then(|n| n.parse().ok())
        .expect("seq");
    let prev = header
        .split("\"prev\":\"")
        .nth(1)
        .and_then(|t| t.split('"').next())
        .expect("prev");
    let next = header
        .replace(&format!("\"seq\":{seq}"), &format!("\"seq\":{}", seq + 1))
        .replace(prev, id);
    let print = header
        .split("\"fingerprint\":\"")
        .nth(1)
        .and_then(|t| t.split('"').next())
        .expect("fingerprint")
        .to_string();
    (next, print)
}

#[test]
fn a_tampered_migrate_record_is_content_with_its_reason_and_a_good_one_reads() {
    // A store of one record written by version 2; a forged `migrate` is the second.
    let mut made = world();
    assert_eq!(run_on(&mut made, &write("v2", "a", 1)), "wrote\n");
    let log = made.file("data/log").expect("log").to_string();
    let (header, print) = next_header(&log);
    let from_older = "\"from\":1,\"from_print\":\"old\"";
    let cases: [(String, &str); 7] = [
        (
            format!("{{\"op\":\"migrate\",\"from_print\":\"old\",\"to\":2,\"to_print\":\"{print}\",\"actor\":\"ada\"}}"),
            "a migration that does not name the older version it is from",
        ),
        (
            format!("{{\"op\":\"migrate\",\"from\":1,\"to\":2,\"to_print\":\"{print}\",\"actor\":\"ada\"}}"),
            "a migration that does not name the older version it is from",
        ),
        (
            format!("{{\"op\":\"migrate\",\"from\":2,\"from_print\":\"old\",\"to\":2,\"to_print\":\"{print}\",\"actor\":\"ada\"}}"),
            "a migration that does not name the older version it is from",
        ),
        (
            format!("{{\"op\":\"migrate\",{from_older},\"to\":3,\"to_print\":\"{print}\",\"actor\":\"ada\"}}"),
            "a migration whose new version is not the one of its header",
        ),
        (
            format!("{{\"op\":\"migrate\",{from_older},\"to\":2,\"to_print\":\"other\",\"actor\":\"ada\"}}"),
            "a migration whose new version is not the one of its header",
        ),
        (
            format!("{{\"op\":\"migrate\",{from_older},\"to\":2,\"to_print\":\"{print}\"}}"),
            "a migration with no actor",
        ),
        (
            format!("{{\"op\":\"migrate\",{from_older},\"to\":2,\"to_print\":\"{print}\",\"actor\":\"ada\"}}"),
            "",
        ),
    ];
    for (plain, reason) in cases {
        let line = forged_line(&header, &plain, "key 2");
        let mut host = copy(&made).with_file("data/log", &format!("{log}{line}\n"));
        let out = run_on(&mut host, &dump("v2"));
        if reason.is_empty() {
            // The same record, whole: a migration in the chain (`from_print` is any text: the record is checked for its shape).
            assert_eq!(
                out, "a 1 new\nmissing\n[m2 v1>v2 by ada true] snapshot 0\n",
                "{plain}"
            );
        } else {
            assert_eq!(
                out,
                format!("S0004 store: corrupt log: line 2: {reason}\n"),
                "{plain}"
            );
        }
    }
}

#[test]
fn a_snapshot_whose_migrations_member_is_malformed_is_damaged_and_a_good_one_reads() {
    let mut made = world();
    assert_eq!(run_on(&mut made, &write("v2", "a", 1)), "wrote\n");
    let log = made.file("data/log").expect("log").to_string();
    let id = log.split(' ').next().expect("hash").to_string();
    let header = format!("{{\"seq\":1,\"prev\":\"{id}\",\"kind\":\"snapshot\"}}");
    let cases = [
        (
            "[{\"seq\":1}]",
            "log (the snapshot is damaged: a migration that does not read)",
        ),
        (
            "[{\"seq\":1,\"from\":1}]",
            "log (the snapshot is damaged: a migration that does not read)",
        ),
        (
            "[{\"seq\":1,\"from\":0,\"to\":1,\"actor\":\"ada\"}]",
            "snapshot",
        ),
    ];
    for (migrations, opened) in cases {
        let plain = format!("{{\"records\":[],\"migrations\":{migrations}}}");
        let line = forged_line(&header, &plain, "snapshot key 1");
        let mut host = copy(&made).with_file("data/snapshot", &format!("{line}\n"));
        let out = run_on(&mut host, "    match store.read(read, key, v2()) {\n        Ok(st) => io.println(st.opened())?\n        Err(e) => io.println(failed(e))?\n    }\n");
        assert_eq!(out, format!("{opened}\n"), "{migrations}");
    }
}

// ---- protected stores --------------------------------------------------------------------

#[test]
fn an_unprotected_migration_refuses_a_protected_store_and_a_reader_lists_the_chain() {
    let mut host = protected_world();
    assert_eq!(run_protected(&mut host, &write("v1", "a", 1)), "wrote\n");
    let before = host.files_under("data");
    let body = "    let r = store.open_unprotected_migrating(read, dir, key, v2(), \"ada\", |s: store.Store<Item>| { 1 })\n    match r {\n        Ok(_) => io.println(\"opened\")?\n        Err(e) => io.println(failed(e))?\n    }\n";
    assert_eq!(
        run_protected(&mut host, body),
        "S0010 store: checkpoint: the store is protected: open it with its checkpoint capability\n"
    );
    assert_eq!(host.files_under("data"), before);
    // A migration under the capability, and a reader (a `Reader`, not a `Store`) lists the chain.
    assert_eq!(
        run_protected(&mut host, &migrate("v2", "ada")),
        "[m2 v1>v2 by ada true] seq 2 snapshot 2 format 6\n"
    );
    assert_eq!(
        run_protected(&mut host, &dump("v2")),
        "a 1 upcast\nmissing\n[m2 v1>v2 by ada true] snapshot 2\n"
    );
}

#[test]
fn a_crash_at_each_step_of_a_migration_under_a_checkpoint_leaves_a_store_that_opens() {
    // Two records written by version 1 under a checkpoint; every step of the migration is a crash, among them the checkpoint written at the snapshot's sequence and the snapshot renamed after it. A short store, because every commit signs and every open verifies.
    let mut start = protected_world();
    let steps = format!("{}{}", write("v1", "a", 1), write("v1", "b", 2));
    assert_eq!(run_protected(&mut start, &steps), "wrote\nwrote\n");
    let mut host = CrashHost::new(copy(&start));
    let out = run(
        &program(&migrate("v2", "ada")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // One program: the store opens under its checkpoint and reads at version 2 (three lines), then the migration again: one record in the chain, and the snapshot ends at it.
        let both =
            interpreted_protected(&mut fs, &format!("{}{}", dump("v2"), migrate("v2", "ada")));
        let lines: Vec<&str> = both.lines().collect();
        assert!(
            both.starts_with(AFTER) && lines.len() == 4,
            "after {}: {both}",
            crash.describe()
        );
        assert_eq!(
            lines[3],
            "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 6",
            "after {}: {both}",
            crash.describe()
        );
    });
    assert!(crashes > 5, "{crashes}");
}
