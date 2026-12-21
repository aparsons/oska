// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s retention policy (spec #1073, ticket #1118, ADR 0056): the
//! policy is chosen when a store is created (`store.open_retaining`; `open`
//! makes the default, which keeps only the current version of each live key),
//! kept in the file `retention`, shown by `describe`, and applied at a
//! snapshot, the only place where versions are dropped. A snapshot writes the
//! signed checkpoint at its sequence before it renames the snapshot into place
//! and drops the front of the log. `history`, `get_at`, `diff` and `restore`
//! read only what the snapshot kept: a dropped version is `NoVersion`
//! (`S0015`). Each program runs on the interpreter and natively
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

use common::{run_differential, run_interpreted, without_signer};
use oska_run::{run, CrashHost, FakeHost, FakeWorld, Tears};
use std::collections::HashMap;
use std::sync::Mutex;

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

fn unit<T>(result: Result<T, store.StoreError>) -> Untrusted<String> {{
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
    let vcodec = store.Codec.validated(to_value, from_value)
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

/// The program for `body`. A body that names no checkpoint capability runs
/// without it: making it derives an Ed25519 signing key, which the
/// interpreter does in some 0.6 s on every run.
fn source(body: &str) -> String {
    if body.contains(", cp,") || body.contains(", cp)") {
        program(body)
    } else {
        without_signer(&program(body))
    }
}

/// `body` on the interpreter and natively. A native run costs a compile, so
/// only a test for each kind of store (with a checkpoint and without) asks.
fn run_on_both(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &source(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// `body` on the interpreter.
fn run_on(host: &mut FakeHost, body: &str) -> String {
    interpreted(host, body)
}

/// The interpreter alone, for the walks over crashes. A program that was run
/// before is not checked again.
fn interpreted(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &source(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The world `make` builds, built once for each `name` and copied after.
fn built(name: &str, make: impl FnOnce() -> FakeHost) -> FakeHost {
    static WORLDS: Mutex<Option<HashMap<String, FakeWorld>>> = Mutex::new(None);
    let found = WORLDS
        .lock()
        .ok()
        .and_then(|worlds| worlds.as_ref().and_then(|w| w.get(name).cloned()));
    let world = found.unwrap_or_else(|| {
        let world = make().world();
        if let Ok(mut worlds) = WORLDS.lock() {
            worlds
                .get_or_insert_with(HashMap::new)
                .insert(name.to_string(), world.clone());
        }
        world
    });
    FakeHost::from_world(world)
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
    built(&format!("retaining {policy}"), || made_retaining(policy))
}

fn made_retaining(policy: &str) -> FakeHost {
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
        run_on_both(&mut host, &writer(&steps)),
        "\
ok
[4 put - 4]
[6 put - 2]
[]
S0015 store: no such version: no retained version was written at sequence 3
4 put - 4
S0015 store: no such version: no retained version was written at sequence 2
a 4
current
"
    );
    // After a reopen the same, and the log holds only its last record.
    let steps = format!("{}{}", history_after("a"), history_after("c"));
    assert_eq!(run_on_both(&mut host, &reader(&steps)), "[4 put - 4]\n[]\n");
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
S0015 store: no such version: no retained version was written at sequence 2
3 put - 3
3 put - 3 -> 4 put - 4
S0015 store: no such version: no retained version was written at sequence 2
S0015 store: no such version: no retained version was written at sequence 2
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
            "{{\"format\":2,\"sequence\":0,\"records\":0,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"{shown}\",\"held\":0}}"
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
        out.starts_with("S0025 store: retention: why\n{\"type\":\"urn:oska:store:S0025\",\"title\":\"The retention policy cannot be used\""),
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

/// The text of a retention policy file, sealed under `KEY` as the store seals
/// it, for `plain` (the policy's JSON): an attacker who holds the store key
/// writes one like it. Printed by an Oska program, so the sealing is the
/// language's own.
fn forged_policy_file(plain: &str) -> String {
    let plain_hex: String = plain.bytes().map(|b| format!("{b:02x}")).collect();
    let src = format!(
        r#"use std.chacha20poly1305
use std.hkdf
use std.json
use std.sha2

fn main(io: Stdout) -> Result<(), IoError> {{
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("{KEY}".to_bytes()))
    let enc = hkdf.expand(prk, "retention key 0".to_bytes(), 32)
    let nonce = Bytes.from_hex("000000000000000000000000").unwrap_or(Bytes.new())
    let header = json.encode(json.Value.Object([json.Member(key: "kind", value: json.Value.Text("retention"))]))
    match enc {{
        Some(k) => {{
            match chacha20poly1305.seal(k, nonce, header.to_bytes(), Secret.new(Bytes.from_hex("{plain_hex}").unwrap_or(Bytes.new()))) {{
                Some(sealed) => {{
                    let nonce_hex = nonce.to_hex()
                    let sealed_hex = sealed.expose().to_hex()
                    let body = "{{header}} {{nonce_hex}}{{sealed_hex}}"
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
"#
    );
    let mut host = FakeHost::new();
    let out = run_interpreted(&mut host, &src, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout
}

/// `line` (a policy file's `hash body` line) with its hash made right for its body again.
fn rehashed(line: &str) -> String {
    let body = line
        .trim_end()
        .split_once(' ')
        .expect("hash and body")
        .1
        .to_string();
    let src = format!(
        r#"use std.sha2

fn main(io: Stdout) -> Result<(), IoError> {{
    let raw = Bytes.from_hex("{}").unwrap_or(Bytes.new())
    let body = raw.to_text().unwrap_or("")
    let id = sha2.sha256(raw).to_hex()
    io.println("{{id}} {{body}}")?
    Ok(())
}}
"#,
        body.bytes().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let mut host = FakeHost::new();
    let out = run_interpreted(&mut host, &src, &[]);
    assert!(out.exit_code == 0, "{out:#?}");
    out.stdout
}

#[test]
fn a_changed_policy_file_is_not_read() {
    let host = retaining(KEEP_2);
    let text = host
        .file("data/retention")
        .expect("policy file")
        .to_string();
    let steps = history_after("a");
    let reads = |file: &str| {
        let mut changed = copy(&host).with_file("data/retention", file);
        run_on(&mut changed, &reader(&steps))
    };
    // The file as written reads.
    assert_eq!(reads(&text), "[]\n");
    // Another key does not open it.
    let mut other_key = copy(&host);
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
    // A hash that is not the body's.
    let (_, rest) = text.split_once(' ').expect("hash and body");
    let wrong_hash = format!("{} {rest}", "0".repeat(64));
    assert_eq!(
        reads(&wrong_hash),
        "store: retention: the retention policy file does not match its hash\n"
    );
    // A body edited in its seal, with the hash made right again: the seal breaks, not the hash.
    let (hash, body) = text.trim_end().split_once(' ').expect("hash and body");
    let last = body.len() - 1;
    let flipped = if body.ends_with('0') { "1" } else { "0" };
    let edited = format!("{hash} {}{flipped}\n", &body[..last]);
    let out = reads(&rehashed(&edited));
    assert!(
        out.starts_with("store: corrupt log: the record does not open"),
        "{out}"
    );
    // A cut file.
    assert_eq!(
        reads(&text[..text.len() / 2]),
        "store: retention: the retention policy file is not one line\n"
    );
    // A file the store key made, whose policy is out of range, is refused with S0025 and not read as a policy.
    let forged = forged_policy_file(r#"{"keep":{"kind":"versions","n":5000},"classes":[]}"#);
    assert_eq!(
        reads(&forged),
        "store: retention: keep 5000 versions: the number is from 1 to 1000\n"
    );
    // The same forging with a number in range reads: the forger can set a policy, which is why the file's permissions are the store's.
    let allowed = forged_policy_file(r#"{"keep":{"kind":"versions","n":7},"classes":[]}"#);
    let steps = "            lines.push(st.describe().retention)";
    let mut changed = copy(&host).with_file("data/retention", &allowed);
    assert_eq!(run_on(&mut changed, &reader(steps)), "last 7 versions\n");
}

/// A protected store of one record made with `KEEP_2`, as its files are.
fn protected_made() -> FakeHost {
    built("protected_made", made_protected)
}

fn made_protected() -> FakeHost {
    let mut made = world();
    assert_eq!(
        run_on(&mut made, &protected_writer(KEEP_2, &put("a", 1))),
        "\n"
    );
    made
}

#[test]
fn a_deleted_policy_file_is_refused_by_open_retaining_and_reverts_a_plain_open() {
    let made = protected_made();
    let mut world = self::world();
    for name in [
        "data/log",
        "data/snapshot",
        "data/protected",
        "cp/checkpoint",
    ] {
        if let Some(text) = made.file(name) {
            world = world.with_file(name, text);
        }
    }
    assert!(world.file("data/retention").is_none());
    let describe = "        lines.push(st.describe().retention)";
    // The program that names the policy it depends on is refused.
    let out = run_on(&mut world, &protected_writer(KEEP_2, describe));
    assert_eq!(
        out,
        "store: retention: the store was created with retention current, not last 2 versions\n"
    );
    // A plain open reverts to the default: documented, and the checkpoint does not cover the file.
    let out = run_on(&mut world, &protected_writer("", describe));
    assert_eq!(out, "current\n");
}

#[test]
fn a_policy_file_left_by_a_crash_with_no_store_is_replaced_by_the_next_creation() {
    // The policy file is written first, so a crash leaves it alone in the directory.
    let made = protected_made();
    let only_file = || {
        world().with_file(
            "data/retention",
            made.file("data/retention").expect("policy file"),
        )
    };
    let describe = "        lines.push(st.describe().retention)";
    let mut host = only_file();
    let out = run_on(
        &mut host,
        &protected_writer("store.Retention.last_versions(3)", describe),
    );
    assert_eq!(out, "last 3 versions\n");
    // The default replaces it too, with a default file rather than leaving the old policy.
    let mut host = only_file();
    assert_eq!(
        run_on(&mut host, &protected_writer("", describe)),
        "current\n"
    );
    let out = run_on(&mut host, &protected_writer("", describe));
    assert_eq!(out, "current\n");
}

#[test]
fn a_kept_tombstone_sits_between_the_versions_either_side_of_a_revival() {
    let mut host = retaining("store.Retention.last_versions(3)");
    let steps = format!(
        "{}{}{}{SNAPSHOT}{}",
        put("a", 1),
        "        let _ = st.delete(\"a\")\n",
        put("a", 3),
        history("a")
    );
    let expected = "ok\n[3 put - 3 | 2 delete - - | 1 put - 1]\n";
    assert_eq!(run_on(&mut host, &writer(&steps)), expected);
    // After a reopen, and after a write and another snapshot that takes the oldest out.
    assert_eq!(
        run_on(&mut host, &reader(&history_after("a"))),
        "[3 put - 3 | 2 delete - - | 1 put - 1]\n"
    );
    let steps = format!("{}{SNAPSHOT}{}", put("a", 4), history("a"));
    assert_eq!(
        run_on(&mut host, &writer(&steps)),
        "ok\n[4 put - 4 | 3 put - 3 | 2 delete - -]\n"
    );
}

#[test]
fn a_kept_version_reads_at_the_label_it_had_before_retention_dropped_what_followed() {
    // A trusted write, an untrusted one, a trusted one: the first two read untrusted. The snapshot keeps two versions and a reopen reads them back with the same labels.
    let trusted = |value: i64| {
        format!(
            "    let w = store.open_unprotected(read, dir, key, vcodec, |s: store.Store<Item>| {{\n        var st = s\n        let _ = st.put(\"a\", item({value}))\n        \"\"\n    }})\n    match w {{\n        Ok(_) => {{}}\n        Err(e) => io.println(e.message())?\n    }}\n"
        )
    };
    let labelled = |host: &mut FakeHost| {
        let body = r#"    match store.read(read, key, codec) {
        Ok(st) => {
            var lines: List<Untrusted<String>> = []
            match st.history(hist, "a", 0, 20) {
                Ok(p) => {
                    for v in p.items {
                        let trust = if v.label.is_trusted() { "trusted" } else { "untrusted" }
                        lines.push("{v.seq} {trust}")
                    }
                }
                Err(e) => lines.push(e.message())
            }
            io.println("\n".join(lines))?
        }
        Err(e) => io.println(e.message())?
    }"#;
        run_on(host, body)
    };
    let mut host = retaining(KEEP_2);
    let first = format!("{}{}", trusted(1), "");
    assert_eq!(run_on(&mut host, &first), "");
    let steps = format!("{}{}", put("a", 2), "");
    assert_eq!(run_on(&mut host, &writer(&steps)), "\n");
    assert_eq!(run_on(&mut host, &trusted(3)), "");
    // Before the snapshot: 1 and 2 read untrusted, 3 trusted.
    assert_eq!(labelled(&mut host), "3 trusted\n2 untrusted\n1 untrusted\n");
    assert_eq!(run_on(&mut host, &writer(SNAPSHOT)), "ok\n");
    // After it, and after a reopen: the kept version 2 still reads untrusted.
    assert_eq!(labelled(&mut host), "3 trusted\n2 untrusted\n");
}

#[test]
fn the_writes_of_a_batch_are_versions_that_the_policy_keeps_or_drops() {
    let mut host = retaining(KEEP_2);
    let steps = format!(
        "{}{SNAPSHOT}{}{}",
        r#"        let _ = st.batch([store.Write.put("a", item(1)), store.Write.put("b", item(1))])
        let _ = st.batch([store.Write.put("a", item(2)), store.Write.delete("b")])
        let _ = st.batch([store.Write.put("a", item(3)), store.Write.put("a", item(4))])
        let _ = st.batch([store.Write.put("a", item(5))])
"#,
        history("a"),
        history("b")
    );
    // A batch that writes a key twice leaves one version, the later; the snapshot keeps two of each key.
    let expected = "ok\n[4 put - 5 | 3 put - 4]\n[2 delete - - | 1 put - 1]\n";
    assert_eq!(run_on(&mut host, &writer(&steps)), expected);
    let steps = format!("{}{}", history_after("a"), history_after("b"));
    assert_eq!(
        run_on(&mut host, &reader(&steps)),
        "[4 put - 5 | 3 put - 4]\n[2 delete - - | 1 put - 1]\n"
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
S0018 store: redacted: the body of the version at sequence 2 was redacted
S0015 store: no such version: no retained version was written at sequence 1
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
    built("snapshotted", made_snapshotted)
}

fn made_snapshotted() -> FakeHost {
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
        run_on_both(&mut host, &protected_reader(&steps)),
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
        // One program: the store reads (two lines), a writer opens it and takes the snapshot again (two lines), and it reads once more (two lines).
        let all = interpreted(
            &mut fs,
            &format!(
                "{}\n{}\n{}",
                reader(SHOW_A),
                writer(&format!("{SNAPSHOT}{}", history("a"))),
                reader(SHOW_A)
            ),
        );
        let lines: Vec<&str> = all.lines().collect();
        assert_eq!(lines.len(), 6, "after {}: {all}", crash.describe());
        let part = |from: usize| format!("{}\n", lines[from..from + 2].join("\n"));
        // The store reads: the old files give versions 6, 5, 4 and 3; the new, 6 and 5.
        let read = part(0);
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
        let again = part(2);
        assert_eq!(
            again,
            "ok\n[6 put - 6 | 5 put - 5]\n",
            "after {}: {again}",
            crash.describe()
        );
        let read = part(4);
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
fn a_crash_at_each_step_of_a_second_snapshot_under_a_checkpoint_leaves_a_store_that_opens_and_snapshots_again(
) {
    // Two writes under a checkpoint, a snapshot (which keeps both), a third write: the snapshot under crash is the second, over a snapshot and the record after it, so the checkpoint is written before the snapshot is renamed over another. A short history, because every commit signs and every open verifies.
    let mut start = world();
    let steps = format!("{}{}{SNAPSHOT}{}", put("a", 1), put("a", 2), put("a", 3));
    assert_eq!(
        run_on(&mut start, &protected_writer(KEEP_2, &steps)),
        "ok\n"
    );
    let mut host = CrashHost::new(FakeHost::from_world(start.world()));
    let out = run(
        &program(&protected_writer("", SNAPSHOT)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // One program: a writer opens the crashed store under its checkpoint (an empty line), a reader reads it (one line), and the snapshot is taken again (two lines).
        let all = interpreted(
            &mut fs,
            &format!(
                "{}\n{}\n{}",
                protected_writer("", ""),
                protected_reader(&history_after("a")),
                protected_writer("", &format!("{SNAPSHOT}{}", history("a")))
            ),
        );
        let lines: Vec<&str> = all.lines().collect();
        assert_eq!(lines.len(), 4, "after {}: {all}", crash.describe());
        let opened = format!("{}\n", lines[0]);
        assert_eq!(opened, "\n", "after {}: {opened}", crash.describe());
        // The old files give versions 3, 2 and 1, the new 3 and 2.
        let read = format!("{}\n", lines[1]);
        assert!(
            [
                "[3 put - 3 | 2 put - 2 | 1 put - 1]\n",
                "[3 put - 3 | 2 put - 2]\n"
            ]
            .contains(&read.as_str()),
            "after {}: {read}",
            crash.describe()
        );
        // The snapshot again, from whatever the crash left: it ends at the same two versions.
        let again = format!("{}\n{}\n", lines[2], lines[3]);
        assert_eq!(
            again,
            "ok\n[3 put - 3 | 2 put - 2]\n",
            "after {}: {again}",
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
        // One program: the store is made (an empty line), then read.
        let both = interpreted(
            &mut fs,
            &format!(
                "{}\n{}",
                protected_writer(KEEP_2, ""),
                protected_reader("            lines.push(st.describe().retention)")
            ),
        );
        assert_eq!(
            both,
            "\nlast 2 versions\n",
            "after {}: {both}",
            crash.describe()
        );
    });
    assert!(crashes > 5, "{crashes}");
}
