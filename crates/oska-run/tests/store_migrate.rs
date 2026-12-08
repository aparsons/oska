// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s `open_migrating` (spec #1073, ticket #1125, ADR 0056
//! amendment): a store is opened, read through the upcasters, and a snapshot
//! at the codec's schema version is written after a `migrate` record that
//! names the old and new fingerprints and the actor. The programs are Oska
//! programs on a `FakeHost`; each also runs natively and must print the same
//! (`common/mod.rs`), except the crash sweep, which runs on the interpreter
//! over `oska_run::CrashHost`. Every open and commit of a protected store
//! signs, which the interpreter does in some 0.3 s each, so all but one of
//! the tests run on a store with no checkpoint (`without_checkpoint`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, without_checkpoint};
use oska_run::{run, CrashHost, FakeHost, Tears};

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

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("migrate key".to_bytes())
    let hist = store.History.new(read, "")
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

/// Runs `body` on a store with no checkpoint (see `without_checkpoint`),
/// on the interpreter and natively.
fn run_on(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &without_checkpoint(&program(body)), &[]);
    check(&out, body);
    out.stdout
}

/// `body` as written, on a store under a checkpoint.
fn run_protected(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    check(&out, body);
    out.stdout
}

/// The interpreter alone on a store with no checkpoint, for the sweep.
fn interpreted(host: &mut FakeHost, body: &str) -> String {
    let source = without_checkpoint(&program(body));
    let out = run(&source, host, &["prog.osk".to_string()]);
    check(&out, body);
    out.stdout
}

/// An empty store with no checkpoint: an empty log is what `open_unprotected`
/// takes for an existing store.
fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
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
    let mut host = world();
    let steps = format!("{}{}", write("v1", "a", 1), write("v1", "b", 2));
    assert_eq!(run_on(&mut host, &steps), "wrote\nwrote\n");
    host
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
    let out = run_on(&mut host, &migrate("v2", "ada"));
    assert_eq!(out, "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 2\n");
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
    let out = run_on(&mut host, &dump("v1"));
    assert!(
        out.contains("schema version 2: newer than the codec's version 1"),
        "{out}"
    );
    // A second migration of the same store has nothing to do: no record, no snapshot.
    let before = copy(&host);
    let out = run_on(&mut host, &migrate("v2", "bob"));
    assert_eq!(out, "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 2\n");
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
        "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 2\nwrote\n[m3 v1>v2 by ada true; m5 v2>v3 by bob true] seq 5 snapshot 5 format 2\na 10 new\nb 2 upcast\n[m3 v1>v2 by ada true; m5 v2>v3 by bob true] snapshot 5\n"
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
    let out = run_on(&mut tried, &migrate("v1", "ada"));
    assert!(
        out.starts_with(
            "S0016 store: corrupt log: line 1: schema version 2: newer than the codec's version 1"
        ) || out.contains("schema version 2: newer than the codec's version 1"),
        "{out}"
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
        "wrote\nwrote\nwrote\n[m4 v1>v2 by ada true] seq 4 snapshot 4 format 2\n[3 put - 3 upcast]\n"
    );
    // A policy that keeps three versions keeps them, each upcast and written at version 2.
    let mut host = retaining(KEEP_3, 4);
    let steps = format!("{}{}", migrate("v2", "ada"), history_of("v2", "a"));
    assert_eq!(
        run_on(&mut host, &steps),
        "[m5 v1>v2 by ada true] seq 5 snapshot 5 format 2\n[4 put - 4 upcast | 3 put - 3 upcast | 2 put - 2 upcast]\n"
    );
    // The policy is the store's own: describe shows it, and the old codec cannot read what was kept.
    let out = run_on(&mut host, &history_of("v1", "a"));
    assert!(out.starts_with("S0016 "), "{out}");
}

#[test]
fn the_migrate_record_takes_a_sequence_number_that_a_sequence_window_counts() {
    // Three writes, and a window of the last two sequence numbers. A snapshot at sequence 3 keeps the versions at 2 and 3; the migration's snapshot is at sequence 4, so its window is 3 and 4, and the version at 2 goes.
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
        "[m4 v1>v2 by ada true] seq 4 snapshot 4 format 2\n[3 put - 3 upcast]\n"
    );
}

/// What the store prints once it is read at version 2 by a plain reader: `a` and `b` are there, upcast or migrated.
const AFTER: &str = "a 1 upcast\nb 2 upcast\n";

#[test]
fn a_crash_at_each_step_of_a_migration_leaves_a_store_that_opens_and_migrates_again() {
    let start = old_store();
    let mut host = CrashHost::new(copy(&start));
    let out = run(
        &without_checkpoint(&program(&migrate("v2", "ada"))),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // The store opens and reads at the new version: the old files are read through the upcaster, the new are the snapshot.
        let read = interpreted(&mut fs, &dump("v2"));
        assert!(
            read.starts_with(AFTER),
            "after {}: {read}",
            crash.describe()
        );
        // A writer that is not migrating opens it too (a crash after the migrate record leaves one).
        let opened = interpreted(&mut fs, &write("v2", "c", 3));
        assert_eq!(opened, "wrote\n", "after {}", crash.describe());
        let mut fs = FakeHost::from_world(crash.fs.world());
        // The migration again, from whatever the crash left: one migrate record, and the snapshot ends at it.
        let again = interpreted(&mut fs, &migrate("v2", "ada"));
        assert_eq!(
            again,
            "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 2\n",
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
    let out = run_protected(&mut host, &migrate("v2", "ada"));
    assert_eq!(out, "[m3 v1>v2 by ada true] seq 3 snapshot 3 format 2\n");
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
