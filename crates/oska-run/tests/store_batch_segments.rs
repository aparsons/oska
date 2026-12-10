// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s batch (#1082) with the log in segments, the snapshot of many
//! lines, hint files, the merge and the reads on demand (spec #1045, ADR
//! 0054). A batch is one line of the log for several keys, so a merge keeps
//! it whole and drops no `delete` in a run that holds one, an index on
//! demand gives all its keys the one place, the segment that holds it gets no
//! hint file, and a snapshot keeps the highest version of the records it
//! covers. `store.upgrade` and `store.replace_key` rewrite no record, so they
//! work on such a store. The programs are Oska programs; the ordinary tests
//! also run natively on Linux and must print the same (`common/mod.rs`).
//!
//! Signing is slow in the interpreter, so everything runs on a store made
//! before checkpoints (`fixtures/store_v0_log`: five records, key "hardening
//! key"), and the one test that signs does so on the interpreter alone.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]

mod common;

use common::{run_differential, run_interpreted};
use oska_run::FakeHost;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn capability2(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("0707070707070707070707070707070707070707070707070707070707070707").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp2"), fs.write_only().restrict_to("/cp2"), signer))
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = {KEY}
    let codec = store.Codec.new(to_value, from_value)
    let trusted = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in ["k1", "k2", "k3", "k4", "k5", "k6"] {{
                show(io, rd, name)?
            }}
            let n = rd.len()
            io.println("len {{n}}")?
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn read_old() -> String {
    show_all("store.read(read, key, codec)")
}

fn read_large() -> String {
    show_all("store.read_large(read, key, codec)")
}

fn writing_with(codec: &str, ops: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, {codec}, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn writing(ops: &str) -> String {
    writing_with("codec", ops)
}

fn writing_large(ops: &str) -> String {
    format!(
        r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

fn delete(key: &str) -> String {
    format!("        let _ = st.delete(\"{key}\")\n")
}

const TINY: &str = "        st.segment_after(1)\n";
const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

/// Merge and print what the merge reports: its counts, then one line for
/// each block.
const MERGE: &str = r#"        match st.merge() {
            Ok(m) => {
                let s = m.segments
                let k = m.kept
                let d = m.dropped
                let _ = io.println("merged {s} {k} {d}")
                for b in m.blocks {
                    let f = b.first
                    let l = b.last
                    let t = if b.label.is_trusted() { "trusted" } else { "untrusted" }
                    let _ = io.println("block {f} {l} {t}")
                }
            }
            Err(e) => {
                let code = e.code()
                let _ = io.println("merge {code}")
            }
        }
"#;

const VERIFY: &str = r#"    match store.verify(read, key) {
        Ok(r) => {
            let code = r.code
            if r.ok {
                io.println("verify ok")?
            } else {
                io.println("verify {code}")?
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("verify {code}")?
        }
    }"#;

fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("cp2")
}

/// Five records of format 1 in one `log` file: `k1` is 3 and `k3` is 4.
fn old_world() -> FakeHost {
    world().with_file("data/log", include_str!("fixtures/store_v0_log/log"))
}

/// The program on the interpreter alone, its check kept for the next run of
/// the same text in the test.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree: a
/// native build of each distinct program is slow, so one test uses it.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn segments(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("log"))
        .collect()
}

fn hints(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("hint."))
        .collect()
}

fn lines(host: &FakeHost, name: &str) -> Vec<String> {
    host.file(&format!("data/{name}"))
        .unwrap_or_else(|| panic!("data/{name} is missing"))
        .lines()
        .map(str::to_string)
        .collect()
}

/// A batch of the writes given, each from `bput` or `bdel`.
fn batch(writes: &[String]) -> String {
    format!("        let _ = st.batch([{}])\n", writes.join(", "))
}

fn bput(key: &str, qty: i64) -> String {
    format!("store.Write.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))")
}

fn bdel(key: &str) -> String {
    format!("store.Write.delete(\"{key}\")")
}

const SEG_6: &str = "log.000000000006";
const SEG_7: &str = "log.000000000007";
const SEG_8: &str = "log.000000000008";
const SEG_9: &str = "log.000000000009";

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("describe {code}")?
        }
    }"#;

/// Written in a store of one `log` file with five records of format 1
/// (`k1=3`, `k3=4`): `k4=10`, then a batch (`k5=11`, `k4=12`, a delete of
/// `k1`), then `k6=1` and `k2=7`, each record after the fifth in a segment of
/// its own.
fn batched() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{TINY}{}{}{}{}",
            put("k4", 10),
            batch(&[bput("k5", 11), bput("k4", 12), bdel("k1")]),
            put("k6", 1),
            put("k2", 7)
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

const BATCHED_STATE: &str = "k1=-\nk2=7\nk3=4\nk4=12\nk5=11\nk6=1\nlen 5\n";

#[test]
fn a_batch_in_segments_reads_the_same_in_memory_and_on_demand() {
    let mut host = batched();
    assert_eq!(
        segments(&host),
        ["log", SEG_6, SEG_7, SEG_8, SEG_9],
        "the batch is one record, so one segment"
    );
    assert_eq!(stdout_differential(&mut host, &read_old()), BATCHED_STATE);
    assert_eq!(stdout_differential(&mut host, &read_large()), BATCHED_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // The batch is format 3 and only it is; `describe` shows the highest.
    assert!(lines(&host, SEG_7)[0].contains("\"format\":3,"));
    assert!(lines(&host, SEG_6)[0].contains("\"format\":2,"));
    assert!(lines(&host, SEG_8)[0].contains("\"format\":2,"));
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":3,"));
}

#[test]
fn the_segment_that_holds_a_batch_gets_no_hint_file_and_the_others_do() {
    let mut host = batched();
    // A writer makes the hint of each closed segment that has none, at open.
    assert_eq!(stdout(&mut host, &writing_large("")), "done\n");
    let names = hints(&host);
    assert!(
        !names.contains(&"hint.000000000007".to_string()),
        "no hint for the batch's segment: {names:?}"
    );
    for first in ["000000000006", "000000000008"] {
        assert!(names.contains(&format!("hint.{first}")), "{names:?}");
    }
    // Reading on demand uses the hints it has and reads the batch in full.
    assert_eq!(stdout(&mut host, &read_large()), BATCHED_STATE);
    assert_eq!(stdout(&mut host, &read_old()), BATCHED_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

#[test]
fn a_store_that_reads_on_demand_writes_a_batch_and_reads_it_back() {
    let mut host = old_world();
    // `k4` is written twice in the batch (the later write wins), `k3` is
    // deleted, and the writer reads each value back from the file.
    let ops = format!(
        "{TINY}{}{}",
        batch(&[bput("k4", 1), bput("k5", 2), bput("k4", 3), bdel("k3")]),
        put("k6", 4)
    );
    assert_eq!(stdout(&mut host, &writing_large(&ops)), "done\n");
    let expect = "k1=3\nk2=-\nk3=-\nk4=3\nk5=2\nk6=4\nlen 4\n";
    assert_eq!(stdout(&mut host, &read_large()), expect);
    assert_eq!(stdout(&mut host, &read_old()), expect);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // A snapshot written on demand reads each batch value from its line.
    assert_eq!(stdout(&mut host, &writing_large(SNAPSHOT)), "done\n");
    assert_eq!(stdout(&mut host, &read_large()), expect);
    assert_eq!(stdout(&mut host, &read_old()), expect);
}

#[test]
fn a_snapshot_keeps_the_highest_version_of_the_records_it_covers() {
    let mut host = old_world();
    let ops = format!(
        "{}{}{SNAPSHOT}",
        batch(&[bput("k4", 1), bput("k5", 2)]),
        put("k6", 3)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    // The log keeps only its last record, a `put` of version 2, and the
    // snapshot, whose lines are version 4, remembers the batch it covers.
    assert_eq!(lines(&host, "log").len(), 1);
    assert!(lines(&host, "log")[0].contains("\"format\":2,"));
    assert!(lines(&host, "snapshot")[1].contains("\"format\":4,"));
    let described = stdout(&mut host, DESCRIBE);
    assert!(described.starts_with("{\"format\":3,"), "{described}");
    // It stays so across the next write, snapshot and open, in either mode.
    let ops = format!("{}{SNAPSHOT}", put("k2", 9));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":3,"));
    assert_eq!(
        stdout(&mut host, &read_large()),
        "k1=3\nk2=9\nk3=4\nk4=1\nk5=2\nk6=3\nlen 6\n"
    );
    // A store with no batch never says 3.
    let mut plain = old_world();
    let ops = format!("{}{SNAPSHOT}{}", put("k4", 1), put("k5", 2));
    assert_eq!(stdout(&mut plain, &writing(&ops)), "done\n");
    assert!(stdout(&mut plain, DESCRIBE).starts_with("{\"format\":2,"));
}

#[test]
fn a_merge_keeps_a_batch_whole_and_gives_the_same_records_in_both_modes() {
    let mut host = batched();
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged 4 "), "{out}");
    assert_eq!(stdout(&mut host, &read_old()), BATCHED_STATE);
    assert_eq!(stdout(&mut host, &read_large()), BATCHED_STATE);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // The batch's line is in the merged segment as it was written.
    let merged = lines(&host, "log");
    let kept: Vec<&String> = merged
        .iter()
        .filter(|l| l.contains("\"format\":3,"))
        .collect();
    assert_eq!(kept.len(), 1, "{merged:#?}");
    // The highest version is now 5, because the merge left a skip line.
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":5,"));
    // A second merge, and a merge by a writer that reads on demand, agree.
    let mut again = batched();
    let large = stdout(&mut again, &writing_large(MERGE));
    assert!(large.starts_with("merged 4 "), "{large}");
    assert_eq!(stdout(&mut again, &read_large()), BATCHED_STATE);
    assert_eq!(stdout(&mut again, &read_old()), BATCHED_STATE);
    assert_eq!(lines(&again, "log"), merged);
}

#[test]
fn a_merge_does_not_drop_a_delete_that_hides_a_write_in_a_batch_it_keeps() {
    // The run starts at record 1 and there is no snapshot, so without a batch
    // the `delete` of `k5` would be dropped. Here the batch is kept whole and
    // still holds `put k5`, so the `delete` must stay or `k5` comes back.
    let mut host = old_world();
    let ops = format!(
        "{TINY}{}{}{}{}",
        batch(&[bput("k5", 1), bput("k6", 2)]),
        delete("k5"),
        put("k4", 9),
        put("k4", 10)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let expect = "k1=3\nk2=-\nk3=4\nk4=10\nk5=-\nk6=2\nlen 4\n";
    assert_eq!(stdout(&mut host, &read_old()), expect);
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged "), "{out}");
    assert_eq!(stdout(&mut host, &read_old()), expect);
    assert_eq!(stdout(&mut host, &read_large()), expect);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // A write of a key that a batch holds, after the merge, replaces it.
    assert_eq!(stdout(&mut host, &writing(&put("k6", 7))), "done\n");
    assert_eq!(
        stdout(&mut host, &read_large()),
        "k1=3\nk2=-\nk3=4\nk4=10\nk5=-\nk6=7\nlen 4\n"
    );
}

/// `body` with the checkpoint capability `cp` made, and `cp2` too.
fn with_caps(body: &str) -> String {
    format!(
        r#"    match capability(fs) {{
        Some(cp) => {{
            match capability2(fs) {{
                Some(cp2) => {{
{body}
                }}
                None => io.println("no key")?
            }}
        }}
        None => io.println("no key")?
    }}"#
    )
}

fn refusing(call: &str, said: &str) -> String {
    format!(
        r#"    match {call} {{
        Ok(_) => io.println("{said}")?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

#[test]
fn a_batch_in_a_segmented_snapshotted_merged_store_upgrades_and_changes_its_key() {
    // Everything at once on one store: segments, a batch, a snapshot of many
    // lines, a merge, and hint files. `store.upgrade` and `store.replace_key`
    // write no record, so none of that matters to them. They sign, so this
    // runs on the interpreter alone (two signatures).
    let mut host = batched();
    let ops = format!(
        "{SNAPSHOT}{TINY}{}{}{}{}",
        put("k4", 19),
        put("k4", 20),
        batch(&[bput("k6", 5), bdel("k2")]),
        put("k1", 2)
    );
    assert_eq!(stdout(&mut host, &writing_large(&ops)), "done\n");
    let out = stdout(&mut host, &writing_large(MERGE));
    assert!(out.starts_with("merged "), "{out}");
    // A later write closes the segment the merge left active; a writer's open
    // makes the hint files that are missing.
    let ops = format!("{TINY}{}", put("k3", 4));
    assert_eq!(stdout(&mut host, &writing_large(&ops)), "done\n");
    assert_eq!(stdout(&mut host, &writing_large("")), "done\n");
    assert!(!hints(&host).is_empty());
    let state = "k1=2\nk2=-\nk3=4\nk4=20\nk5=11\nk6=5\nlen 5\n";
    assert_eq!(stdout(&mut host, &read_old()), state);
    assert_eq!(stdout(&mut host, &read_large()), state);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    let described = stdout(&mut host, DESCRIBE);
    assert!(described.starts_with("{\"format\":5,"), "{described}");
    let files = host.files_under("data");

    // Upgrade: the log is checked as an open on demand does, a checkpoint is
    // signed at its last record, and the store is protected, files untouched.
    let upgrade = with_caps(&refusing(
        "store.upgrade(read, dir, key, codec, cp)",
        "upgraded",
    ));
    assert_eq!(stdout(&mut host, &upgrade), "upgraded\n");
    let mut after = host.files_under("data");
    let marker = after.remove("protected");
    assert!(marker.is_some());
    assert_eq!(after, files, "an upgrade writes only the marker");
    let both = |open: &str| with_caps(&show_all(open));
    assert_eq!(
        stdout(
            &mut host,
            &both("store.read_protected(read, key, codec, cp)")
        ),
        state
    );
    assert_eq!(
        stdout(
            &mut host,
            &both("store.read_large_protected(read, key, codec, cp)")
        ),
        state
    );
    assert!(stdout(&mut host, DESCRIBE).contains("\"rollback_protection\":true,"));

    // Replace the key: the new one reads the store, the old one is refused.
    let replace = with_caps(&refusing(
        "store.replace_key(read, dir, key, codec, cp, cp2)",
        "replaced",
    ));
    assert_eq!(stdout(&mut host, &replace), "replaced\n");
    assert_eq!(
        stdout(
            &mut host,
            &both("store.read_large_protected(read, key, codec, cp2)")
        ),
        state
    );
    let refused = stdout(
        &mut host,
        &both("store.read_protected(read, key, codec, cp)"),
    );
    assert!(refused.starts_with("S0010 "), "{refused}");
    let mut replaced = host.files_under("data");
    assert_ne!(
        replaced.remove("protected"),
        marker,
        "the marker names the new key"
    );
    assert_eq!(replaced, files, "a replacement writes only the marker");
}
