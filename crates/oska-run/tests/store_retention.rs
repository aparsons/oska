// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s retention policy (spec #1073, ticket #1118, ADR 0056): the
//! policy is chosen when a store is created (`store.open_retaining`; `open`
//! makes the default, which keeps only the current version of each live key),
//! kept in the file `retention`, shown by `describe`, and applied at a
//! snapshot, the only place where versions are dropped. A snapshot writes the
//! signed checkpoint at its sequence before it renames the snapshot into place
//! and drops the front of the log. `history`, `get_at`, `diff` and `restore`
//! read only what the snapshot kept: a dropped version is `NoVersion`
//! (`S0014`). Each program runs on the interpreter and natively
//! (`common/mod.rs`) and must print the same, except the crash sweeps, which
//! run on the interpreter over `oska_run::CrashHost`.
//!
//! Every commit of a protected store signs a checkpoint, which the
//! interpreter does in some 0.3 s, so most tests build their store with
//! `retaining`: one protected creation (which writes the policy), then the
//! files of a store made before checkpoints, which `open_unprotected` takes
//! for the writes (the same way `store_hardening.rs` sweeps). The checkpoint
//! has its own tests below, on a protected store of a few records.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Tears};

const KEY: &str = "retention key";

/// The record type, its codec, the history capability `hist` over every key,
/// the erasure capability `erasure` over `/keys`, and `main` with `io`,
/// `read` and `dir` on `/data`; `body` runs inside it.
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

fn failed(e: store.StoreError) -> Untrusted<String> {{
    let code = e.code()
    let message = e.message()
    "{{code}} {{message}}"
}}

fn show(name: String, n: Int) -> Untrusted<String> {{
    "{{name}} {{n}}"
}}

/// `seq op actor qty` or `seq op actor redacted`.
fn version(v: store.Version<Item>) -> Untrusted<String> {{
    let actor = if v.actor.len() == 0 {{ "-" }} else {{ v.actor }}
    let qty = match v.value {{
        Some(i) => "{{i.qty}}"
        None => if v.redacted {{ "redacted" }} else {{ "-" }}
    }}
    "{{v.seq}} {{v.op}} {{actor}} {{qty}}"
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

fn unit(result: Result<(), store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(_) => "ok"
        Err(e) => failed(e)
    }}
}}

fn one(result: Result<store.Version<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(v) => version(v)
        Err(e) => failed(e)
    }}
}}

fn diff(result: Result<store.Diff<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(d) => {{
            let a = version(d.from)
            let b = version(d.to)
            "{{a}} -> {{b}}"
        }}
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
    let key = Secret.new("{KEY}".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let hist = store.History.new(read, "")
    let kread = fs.read_only().restrict_to("/keys")
    let khome = fs.write_only().restrict_to("/keys")
    let erasure = store.Erasure.new(kread, khome)
{body}
    Ok(())
}}
"#
    )
}

/// `steps` in a writer on a store made before checkpoints; each
/// `lines.push(...)` is printed.
fn writer(steps: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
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

/// `steps` in a reader of a store made before checkpoints.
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

/// `steps` in a writer on a protected store, created with `policy` (a Rust
/// string of Oska code for a `store.Retention`, or `""` for `open`).
fn protected_writer(policy: &str, steps: &str) -> String {
    let open = if policy.is_empty() {
        "store.open(read, dir, key, codec, cp, ".to_string()
    } else {
        format!("store.open_retaining(read, dir, key, codec, cp, {policy}, ")
    };
    format!(
        r#"    let r = {open}|s: store.Store<Item>| {{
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

/// `steps` in a reader of a protected store.
fn protected_reader(steps: &str) -> String {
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

fn run_on(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The interpreter alone, for the walks over crashes.
fn interpreted(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
}

/// A store created with `policy` (or by `open`, for `""`), then made into one
/// from before checkpoints: only its `log` and `retention` files are kept.
fn retaining(policy: &str) -> FakeHost {
    let mut made = world();
    assert_eq!(
        run_on(&mut made, &protected_writer(policy, "")),
        "\n",
        "{policy}"
    );
    let mut host = world();
    for name in ["log", "retention"] {
        if let Some(text) = made.file(&format!("data/{name}")) {
            host = copy(&host).with_file(&format!("data/{name}"), text);
        }
    }
    host
}

/// A copy of `host`: `with_file` consumes its host.
fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", item({qty}))\n")
}

fn history(key: &str) -> String {
    format!("        lines.push(page(st.history(hist, \"{key}\", 0, 20)))\n")
}

fn history_after(key: &str) -> String {
    format!("            lines.push(page(st.history(hist, \"{key}\", 0, 20)))\n")
}

const SNAPSHOT: &str = "        lines.push(unit(st.snapshot()))\n";

const KEEP_2: &str = "store.Retention.last_versions(2)";

/// `a` written four times (sequences 1 to 4), `b` twice (5, 6), `c` put
/// and deleted (7, 8).
fn life() -> String {
    format!(
        "{}{}{}{}{}{}{}        let _ = st.delete(\"c\")\n",
        put("a", 1),
        put("a", 2),
        put("a", 3),
        put("a", 4),
        put("b", 1),
        put("b", 2),
        put("c", 1)
    )
}

#[test]
fn the_default_keeps_only_the_current_version_as_today() {
    let mut host = retaining("");
    assert!(
        host.file("data/retention").is_none(),
        "the default writes no policy file"
    );
    let steps = format!(
        "{}{SNAPSHOT}{}{}{}{}",
        life(),
        history("a"),
        history("b"),
        history("c"),
        r#"        lines.push(one(st.get_at(hist, "a", 3)))
        lines.push(one(st.get_at(hist, "a", 4)))
        lines.push(unit(st.restore(hist, "a", 2)))
        lines.push(show("a", st.get("a").unwrap_or(item(0)).qty))
        lines.push(st.describe().retention)
"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
ok
[4 put - 4]
[6 put - 2]
[]
S0014 store: no such version: no retained version was written at sequence 3
4 put - 4
S0014 store: no such version: no retained version was written at sequence 2
a 4
current
"
    );
    // After a reopen the same, and the log holds only its last record.
    let steps = format!("{}{}", history_after("a"), history_after("c"));
    assert_eq!(run_on(&mut host, &reader(&steps)), "[4 put - 4]\n[]\n");
}

#[test]
fn last_k_versions_keeps_the_newest_k_of_each_key_and_a_tombstone_counts_as_one() {
    let mut host = retaining(KEEP_2);
    let steps = format!(
        "{}{SNAPSHOT}{}{}{}{}",
        life(),
        history("a"),
        history("b"),
        history("c"),
        r#"        lines.push(one(st.get_at(hist, "a", 2)))
        lines.push(one(st.get_at(hist, "a", 3)))
        lines.push(diff(st.diff(hist, "a", 3, 4)))
        lines.push(diff(st.diff(hist, "a", 2, 4)))
        lines.push(unit(st.restore(hist, "a", 2)))
        lines.push(unit(st.restore(hist, "a", 3)))
        lines.push(show("a", st.get("a").unwrap_or(item(0)).qty))
        lines.push(page(st.history(hist, "a", 0, 20)))
"#
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
ok
[4 put - 4 | 3 put - 3]
[6 put - 2 | 5 put - 1]
[8 delete - - | 7 put - 1]
S0014 store: no such version: no retained version was written at sequence 2
3 put - 3
3 put - 3 -> 4 put - 4
S0014 store: no such version: no retained version was written at sequence 2
S0014 store: no such version: no retained version was written at sequence 2
ok
a 3
[9 put - 3 | 4 put - 4 | 3 put - 3]
"
    );
    // A reopen holds the same versions, from the snapshot and the log after it.
    let steps = format!("{}{}", history_after("a"), history_after("c"));
    assert_eq!(
        run_on(&mut host, &reader(&steps)),
        "[9 put - 3 | 4 put - 4 | 3 put - 3]\n[8 delete - - | 7 put - 1]\n"
    );
    // The next snapshot applies the policy again: `a` keeps two.
    let steps = format!("{SNAPSHOT}{}", history("a"));
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "ok\n[9 put - 3 | 4 put - 4]\n"
    );
}

#[test]
fn last_m_sequences_keeps_the_versions_written_in_the_window_and_every_current_one() {
    // `c` is written first and never again: outside the window, but current.
    let mut host = retaining("store.Retention.last_sequences(3)");
    let steps = format!(
        "{}{}{}{}{}{}{SNAPSHOT}{}{}{}{}",
        put("c", 1),
        put("a", 1),
        put("a", 2),
        put("a", 3),
        put("b", 1),
        "        let _ = st.delete(\"b\")\n",
        history("a"),
        history("b"),
        history("c"),
        r#"        lines.push(st.describe().retention)
"#
    );
    // Sequences 1 to 6; the window is sequences above 3.
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
ok
[4 put - 3]
[6 delete - - | 5 put - 1]
[1 put - 1]
last 3 sequences
"
    );
}

#[test]
fn a_rule_for_a_classification_applies_to_its_versions_and_the_rest_take_the_other_rule() {
    let policy = "store.Retention.per_class([store.ClassRule.new(store.Classification.Public, store.Keep.LastVersions(3))], store.Keep.Current)";
    let mut host = retaining(policy);
    let steps = format!(
        "{}{}{}{}{SNAPSHOT}{}{}",
        put("a", 1),
        put("a", 2),
        put("a", 3),
        put("a", 4),
        history("a"),
        "        lines.push(st.describe().retention)\n"
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "ok\n[4 put - 4 | 3 put - 3 | 2 put - 2]\nper class: public = last 3 versions; otherwise current\n"
    );
    // The fallback rule is the policy of a classification with no rule.
    let mut host = retaining("store.Retention.per_class([], store.Keep.LastVersions(2))");
    let steps = format!(
        "{}{}{}{SNAPSHOT}{}{}",
        put("a", 1),
        put("a", 2),
        put("a", 3),
        history("a"),
        "        lines.push(st.describe().retention)\n"
    );
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "ok\n[3 put - 3 | 2 put - 2]\nlast 2 versions\n"
    );
}

#[test]
fn describe_shows_the_policy_and_a_reader_sees_it_too() {
    for (policy, shown) in [
        ("", "current"),
        (KEEP_2, "last 2 versions"),
        ("store.Retention.last_sequences(50)", "last 50 sequences"),
    ] {
        let mut host = retaining(policy);
        let steps = r#"            lines.push(st.describe().retention)
            lines.push(json.encode(st.describe().to_json()))"#;
        let out = run_on(&mut host, &reader(steps));
        let json = format!(
            "{{\"format\":2,\"sequence\":0,\"records\":0,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"{shown}\"}}"
        );
        assert_eq!(out, format!("{shown}\n{json}\n"), "{policy}");
    }
}

#[test]
fn an_unusable_policy_is_refused_before_the_store_is_made_and_a_made_store_keeps_its_policy() {
    let refuse = |policy: &str| {
        let mut host = world();
        let out = run_on(&mut host, &protected_writer(policy, ""));
        assert!(host.file("data/log").is_none(), "{policy}: nothing written");
        assert!(host.file("data/retention").is_none(), "{policy}");
        out
    };
    assert_eq!(
        refuse("store.Retention.last_versions(0)"),
        "store: retention: keep 0 versions: the number is from 1 to 1000\n"
    );
    assert_eq!(
        refuse("store.Retention.last_versions(1001)"),
        "store: retention: keep 1001 versions: the number is from 1 to 1000\n"
    );
    assert_eq!(
        refuse("store.Retention.last_sequences(0)"),
        "store: retention: keep 0 sequences: the number is at least 1\n"
    );
    let twice = "store.Retention.per_class([store.ClassRule.new(store.Classification.Public, store.Keep.Current), store.ClassRule.new(store.Classification.Public, store.Keep.LastVersions(2))], store.Keep.Current)";
    assert_eq!(
        refuse(twice),
        "store: retention: two rules for the classification public\n"
    );
    // The code and the problem document.
    let mut host = world();
    let steps = r#"        lines.push(failed(store.StoreError.Retention("why")))
        lines.push(json.encode(store.StoreError.Retention("why").to_json()))"#;
    let out = run_on(&mut host, &protected_writer("", steps));
    assert!(
        out.starts_with("S0024 store: retention: why\n{\"type\":\"urn:oska:store:S0024\",\"title\":\"The retention policy cannot be used\""),
        "{out}"
    );
    // A made store is opened by `open` and by its own policy; another policy is refused.
    let mut host = retaining(KEEP_2);
    let steps = "        lines.push(st.describe().retention)";
    assert_eq!(run_on(&mut host, &writer(steps)), "last 2 versions\n");
    // A protected store made with a policy refuses another and accepts its own.
    let mut made = world();
    assert_eq!(
        run_on(&mut made, &protected_writer(KEEP_2, &put("a", 1))),
        "\n"
    );
    let other = run_on(
        &mut made,
        &protected_writer("store.Retention.last_versions(3)", ""),
    );
    assert_eq!(
        other,
        "store: retention: the store was created with retention last 2 versions, not last 3 versions\n"
    );
    assert_eq!(run_on(&mut made, &protected_writer(KEEP_2, "")), "\n");
    assert_eq!(run_on(&mut made, &protected_writer("", "")), "\n");
}

#[test]
fn a_changed_policy_file_is_not_read() {
    let host = retaining(KEEP_2);
    let text = host
        .file("data/retention")
        .expect("policy file")
        .to_string();
    let steps = history_after("a");
    // Another key does not open it.
    let mut other_key = copy(&host).with_file("data/retention", &text);
    let out = run_on(
        &mut other_key,
        &reader(&steps).replace(
            "store.read(read, key, codec)",
            "store.read(read, Secret.new(\"other\".to_bytes()), codec)",
        ),
    );
    assert!(
        out.starts_with("store: corrupt log: the record does not open"),
        "{out}"
    );
    // A changed byte breaks the hash; so does a cut file.
    let flipped = text.replacen('a', "b", 1).replacen('0', "1", 1);
    let mut changed = copy(&host).with_file("data/retention", &flipped);
    let out = run_on(&mut changed, &reader(&steps));
    assert!(
        out.starts_with("store: retention: the retention policy file"),
        "{out}"
    );
    let mut cut = copy(&host).with_file("data/retention", &text[..text.len() / 2]);
    let out = run_on(&mut cut, &reader(&steps));
    assert!(
        out.starts_with("store: retention: the retention policy file"),
        "{out}"
    );
}

#[test]
fn a_redacted_version_keeps_its_mark_and_the_snapshot_applies_the_policy() {
    let mut host = retaining(KEEP_2);
    let steps = format!(
        "{}{}{}{}{}{}{}",
        r#"        st.set_actor("alice")
"#,
        put("a", 1),
        put("a", 2),
        put("a", 3),
        put("a", 4),
        r#"        lines.push(unit(st.redact(erasure, "a", 2, store.RedactReason.Mistake)))
        lines.push(page(st.history(hist, "a", 0, 20)))
        lines.push(one(st.get_at(hist, "a", 2)))
        lines.push(one(st.get_at(hist, "a", 1)))
"#,
        r#"        lines.push(unit(st.redact(erasure, "a", 3, store.RedactReason.Legal)))
        lines.push(page(st.history(hist, "a", 0, 20)))
"#
    );
    // Redaction takes its own snapshot: version 1 is dropped, version 2 stays as a mark, and with 2 redacted the newest two live versions are 4 and 3.
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "\
ok
[4 put alice 4 | 3 put alice 3 | 2 put alice redacted]
S0017 store: redacted: the body of the version at sequence 2 was redacted
S0014 store: no such version: no retained version was written at sequence 1
ok
[4 put alice 4 | 3 put alice redacted | 2 put alice redacted]
"
    );
    // The marks survive a reopen and the next snapshot.
    let steps = format!("{SNAPSHOT}{}", history("a"));
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "ok\n[4 put alice 4 | 3 put alice redacted | 2 put alice redacted]\n"
    );
    let steps = r#"            lines.push(show("redactions", st.redactions().len()))"#;
    assert_eq!(run_on(&mut host, &reader(steps)), "redactions 2\n");
}

// ---- the checkpoint and the snapshot ----------------------------------------------------

/// A protected store with policy `last_versions(2)`, three puts of `a` and a snapshot.
fn snapshotted() -> FakeHost {
    let mut host = world();
    let steps = format!("{}{}{}{SNAPSHOT}", put("a", 1), put("a", 2), put("a", 3));
    assert_eq!(run_on(&mut host, &protected_writer(KEEP_2, &steps)), "ok\n");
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
fn after_a_snapshot_the_checkpoint_is_at_its_sequence_and_open_checks_it() {
    let mut host = snapshotted();
    assert_eq!(log_lines(&host).len(), 1, "the front of the log is gone");
    let checkpoint = host.file("cp/checkpoint").expect("checkpoint");
    assert!(checkpoint.contains("\"seq\":3"), "{checkpoint}");
    let steps = history_after("a");
    assert_eq!(
        run_on(&mut host, &protected_reader(&steps)),
        "[3 put - 3 | 2 put - 2]\n"
    );
    // The policy is the store's after the open, and the store takes writes under it.
    let steps = format!("{}{SNAPSHOT}{}", put("a", 4), history("a"));
    assert_eq!(
        run_on(&mut host, &protected_writer("", &steps)),
        "ok\n[4 put - 4 | 3 put - 3]\n"
    );
}

#[test]
fn a_store_cut_rolled_back_or_changed_after_a_snapshot_with_retention_is_refused() {
    let mut host = snapshotted();
    let after_first = (
        host.file("data/log").expect("log").to_string(),
        host.file("data/snapshot").expect("snapshot").to_string(),
        host.file("cp/checkpoint").expect("checkpoint").to_string(),
    );
    let steps = format!("{}{}{SNAPSHOT}", put("a", 4), put("a", 5));
    assert_eq!(run_on(&mut host, &protected_writer("", &steps)), "ok\n");
    let reads = protected_reader(&history_after("a"));
    // The directory as it was after the first snapshot, put back under the checkpoint of the second: a rollback that the retained versions cannot hide.
    let mut rolled = copy(&host)
        .with_file("data/log", &after_first.0)
        .with_file("data/snapshot", &after_first.1);
    let out = run_on(&mut rolled, &reads);
    assert!(out.starts_with("store: checkpoint:"), "{out}");
    // The same with the first snapshot's checkpoint too: the files are then consistent with each other, and are refused by their own checkpoint only if it is older than the store's; an older checkpoint over an older store is the rollback that ADR 0053 leaves to a copy of the checkpoint directory.
    // A snapshot's retained versions cannot be edited: its seal breaks.
    let snapshot = host.file("data/snapshot").expect("snapshot").to_string();
    let at = snapshot.len() / 2;
    let mut flipped = snapshot.clone();
    flipped.replace_range(
        at..at + 1,
        if &snapshot[at..at + 1] == "0" {
            "1"
        } else {
            "0"
        },
    );
    let mut changed = copy(&host).with_file("data/snapshot", &flipped);
    let out = run_on(&mut changed, &reads);
    assert!(
        out.starts_with("store: ") && !out.contains("put"),
        "a changed snapshot reads nothing: {out}"
    );
    // A cut log: the record after the snapshot removed.
    let steps = put("a", 6);
    assert_eq!(run_on(&mut host, &protected_writer("", &steps)), "\n");
    let log = log_lines(&host);
    assert_eq!(log.len(), 2);
    let mut cut = copy(&host).with_file("data/log", &format!("{}\n", log[0]));
    let out = run_on(&mut cut, &reads);
    assert!(out.starts_with("store: checkpoint:"), "{out}");
    // The checkpoint of the first snapshot over the second's files.
    let mut older = copy(&host).with_file("cp/checkpoint", &after_first.2);
    let out = run_on(&mut older, &reads);
    assert!(out.starts_with("store: checkpoint:"), "{out}");
    // Untouched, the store reads.
    assert_eq!(
        run_on(&mut host, &reads),
        "[6 put - 6 | 5 put - 5 | 4 put - 4]\n"
    );
}

// ---- a crash at each step of a snapshot with retention ----------------------------------

/// What a reader of a store from before checkpoints prints of `a` and its
/// history.
const SHOW_A: &str = r#"            lines.push(show("a", st.get("a").unwrap_or(item(0)).qty))
            lines.push(page(st.history(hist, "a", 0, 20)))"#;

#[test]
fn a_crash_at_each_step_of_a_snapshot_with_retention_leaves_a_store_that_opens() {
    // Four writes of `a`, a snapshot that keeps two, two more writes: the
    // snapshot under crash is the second, over a snapshot and a log after it.
    let mut start = retaining(KEEP_2);
    let before = format!(
        "{}{}{}{}{SNAPSHOT}{}{}",
        put("a", 1),
        put("a", 2),
        put("a", 3),
        put("a", 4),
        put("a", 5),
        put("a", 6)
    );
    assert_eq!(run_on(&mut start, &writer(&before)), "ok\n");
    let mut host = CrashHost::new(FakeHost::from_world(start.world()));
    let out = run(
        &program(&writer(SNAPSHOT)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // The store reads: the old files give versions 6, 5, 4 and 3; the new, 6 and 5.
        let read = interpreted(&mut fs, &reader(SHOW_A));
        assert!(
            [
                "a 6\n[6 put - 6 | 5 put - 5 | 4 put - 4 | 3 put - 3]\n",
                "a 6\n[6 put - 6 | 5 put - 5]\n"
            ]
            .contains(&read.as_str()),
            "after {}: {read}",
            crash.describe()
        );
        // A writer opens it, takes the snapshot again, and the store then holds exactly what the policy says.
        let again = interpreted(&mut fs, &writer(&format!("{SNAPSHOT}{}", history("a"))));
        assert_eq!(
            again,
            "ok\n[6 put - 6 | 5 put - 5]\n",
            "after {}: {again}",
            crash.describe()
        );
        let read = interpreted(&mut fs, &reader(SHOW_A));
        assert_eq!(
            read,
            "a 6\n[6 put - 6 | 5 put - 5]\n",
            "after {}",
            crash.describe()
        );
    });
    assert!(crashes > 5, "{crashes}");
}

#[test]
fn a_crash_at_each_step_of_a_snapshot_with_retention_under_a_checkpoint_leaves_a_store_that_opens()
{
    // Three writes of `a` under a checkpoint, then the snapshot is the crashed run. A short history, because every commit signs and every open verifies.
    let mut start = world();
    let steps = format!("{}{}{}", put("a", 1), put("a", 2), put("a", 3));
    assert_eq!(run_on(&mut start, &protected_writer(KEEP_2, &steps)), "\n");
    let mut host = CrashHost::new(FakeHost::from_world(start.world()));
    let out = run(
        &program(&protected_writer("", SNAPSHOT)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // A writer opens the crashed store under its checkpoint, then a reader reads it under the checkpoint.
        let opened = interpreted(&mut fs, &protected_writer("", ""));
        assert_eq!(opened, "\n", "after {}: {opened}", crash.describe());
        let read = interpreted(&mut fs, &protected_reader(&history_after("a")));
        assert!(
            [
                "[3 put - 3 | 2 put - 2 | 1 put - 1]\n",
                "[3 put - 3 | 2 put - 2]\n"
            ]
            .contains(&read.as_str()),
            "after {}: {read}",
            crash.describe()
        );
    });
    assert!(crashes > 5, "{crashes}");
}

#[test]
fn a_crash_while_a_policy_store_is_created_leaves_a_directory_that_creates_it() {
    // The policy file is the first file written, then the marker, the log and the first checkpoint.
    let mut host = CrashHost::new(world());
    let out = run(
        &program(&protected_writer(KEEP_2, "")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        let made = interpreted(&mut fs, &protected_writer(KEEP_2, ""));
        assert_eq!(made, "\n", "after {}: {made}", crash.describe());
        let shown = interpreted(
            &mut fs,
            &protected_reader("            lines.push(st.describe().retention)"),
        );
        assert_eq!(shown, "last 2 versions\n", "after {}", crash.describe());
    });
    assert!(crashes > 5, "{crashes}");
}
