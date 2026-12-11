// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s history format (spec #1073): a snapshot that holds history
//! (older versions, redactions, keyring events, held records, migrations) or a
//! store whose retention policy is not the default is written in format
//! version 6, so that a build that does not read it refuses the store with
//! `S0009` instead of ignoring the members and dropping them at its next
//! snapshot. A store that uses none of these stays in format 2. Each program
//! runs on the interpreter and natively (`common/mod.rs`) and must print the
//! same. The stores are made before checkpoints, apart from their creation.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::FakeHost;

const KEY: &str = "history format key";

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
    let kread = fs.read_only().restrict_to("/keys")
    let khome = fs.write_only().restrict_to("/keys")
    let erasure = store.Erasure.new(kread, khome)
{body}
    Ok(())
}}
"#
    )
}

/// `steps` in a writer on a store made before checkpoints; the result is
/// printed.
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

/// A creation with `open_retaining` (or `open` for `""`) on a protected store.
fn creation(policy: &str) -> String {
    let open = if policy.is_empty() {
        "store.open(read, dir, key, codec, cp, ".to_string()
    } else {
        format!("store.open_retaining(read, dir, key, codec, cp, {policy}, ")
    };
    format!(
        r#"    let r = {open}|s: store.Store<Item>| {{ 1 }})
    match r {{
        Ok(_) => io.println("made")?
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
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
}

/// A copy of `host`: `with_file` consumes its host.
fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

/// A store created with `policy` and then made into one from before
/// checkpoints (only its `log` and `retention` files are kept), or, for the
/// default policy, a store with an empty log.
fn made(policy: &str) -> FakeHost {
    let mut protected = world();
    assert_eq!(run_on(&mut protected, &creation(policy)), "made\n");
    let mut host = world().with_file("data/log", "");
    for name in ["log", "retention"] {
        if let Some(text) = protected.file(&format!("data/{name}")) {
            host = copy(&host).with_file(&format!("data/{name}"), text);
        }
    }
    host
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", item({qty}))\n")
}

const SNAPSHOT: &str =
    "        lines.push(if st.snapshot().is_ok() { \"snapshot\" } else { \"failed\" })\n";

const DESCRIBE: &str = "        lines.push(json.encode(st.describe().to_json()))\n";

const DESCRIBE_AFTER: &str = "            lines.push(json.encode(st.describe().to_json()))\n";

const KEEP_2: &str = "store.Retention.last_versions(2)";

fn format_of(output: &str) -> String {
    let at = output.find("\"format\":").expect("a format member") + "\"format\":".len();
    output[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect()
}

#[test]
fn a_store_that_uses_none_of_the_features_stays_in_format_2_with_the_snapshot_it_had() {
    let mut host = made("");
    let steps = format!(
        "{}{}{}{SNAPSHOT}{DESCRIBE}",
        put("a", 1),
        put("b", 2),
        put("a", 3)
    );
    let out = run_on(&mut host, &writer(&steps));
    assert_eq!(format_of(&out), "2", "{out}");
    let snapshot = host.file("data/snapshot").expect("a snapshot").to_string();
    assert_eq!(
        run_on(&mut host, &reader(DESCRIBE_AFTER)),
        "{\"format\":2,\"sequence\":3,\"records\":2,\"snapshot\":3,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"current\",\"held\":0}\n"
    );
    // A second snapshot of the same store is the same file: nothing in it names a format.
    assert_eq!(
        run_on(&mut host, &writer(SNAPSHOT)),
        "snapshot\n",
        "the second snapshot"
    );
    assert_eq!(host.file("data/snapshot").expect("a snapshot"), snapshot);
}

#[test]
fn a_store_with_a_retention_policy_writes_format_6_and_describe_says_6() {
    let mut host = made(KEEP_2);
    assert!(host.file("data/retention").is_some());
    let steps = format!(
        "{}{}{}{SNAPSHOT}{DESCRIBE}",
        put("a", 1),
        put("a", 2),
        put("a", 3)
    );
    let out = run_on(&mut host, &writer(&steps));
    assert_eq!(format_of(&out), "6", "{out}");
    // A reopen reads the snapshot's format.
    let out = run_on(&mut host, &reader(DESCRIBE_AFTER));
    assert_eq!(format_of(&out), "6", "{out}");
    assert!(out.contains("\"retention\":\"last 2 versions\""), "{out}");
}

#[test]
fn opening_a_store_with_a_policy_and_records_writes_the_format_6_snapshot_at_once() {
    // The records are in the log only, as an older build that never snapshots leaves them.
    let mut host = made(KEEP_2);
    let steps = format!("{}{}{}", put("a", 1), put("a", 2), put("a", 3));
    assert_eq!(run_on(&mut host, &writer(&steps)), "\n");
    assert!(host.file("data/snapshot").is_none());
    // The next open, with no snapshot call, seals the format.
    let out = run_on(&mut host, &writer(DESCRIBE));
    assert_eq!(format_of(&out), "6", "{out}");
    assert!(
        host.file("data/snapshot").is_some(),
        "the snapshot is there before any older build could snapshot"
    );
    let out = run_on(&mut host, &reader(DESCRIBE_AFTER));
    assert_eq!(format_of(&out), "6", "{out}");
}

/// The line `hash header nonce+seal` that Oska's own sealing makes for `plain`
/// under the key of purpose `purpose` for `KEY`: whoever holds the store key
/// writes one like it, so only the rules of reading stand in the way.
fn forged_line(header: &str, plain: &str, purpose: &str) -> String {
    let hex = |text: &str| text.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let src = format!(
        r#"use std.chacha20poly1305
use std.hkdf
use std.sha2

fn main(io: Stdout) -> Result<(), IoError> {{
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("{KEY}".to_bytes()))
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
    let out = run_differential(&mut host, &src, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout.trim_end().to_string()
}

#[test]
fn a_snapshot_in_a_format_this_build_does_not_read_is_refused_with_s0009() {
    let mut host = made("");
    assert_eq!(run_on(&mut host, &writer(&put("a", 1))), "\n");
    let log = host.file("data/log").expect("log").to_string();
    let id = log.split(' ').next().expect("hash").to_string();
    let header = format!("{{\"seq\":1,\"prev\":\"{id}\",\"kind\":\"snapshot\"}}");
    let show = "    match store.read(read, key, codec) {\n        Ok(st) => io.println(st.opened())?\n        Err(e) => {\n            let code = e.code()\n            let message = e.message()\n            io.println(\"{code} {message}\")?\n        }\n    }\n";
    let refused = |version: &str| {
        format!("S0009 store: corrupt log: the snapshot is in format version {version}, this version reads 1 to 6\n")
    };
    for (version, expected) in [
        ("2", "snapshot\n".to_string()),
        ("3", "snapshot\n".to_string()),
        ("4", "snapshot\n".to_string()),
        ("5", "snapshot\n".to_string()),
        ("6", "snapshot\n".to_string()),
        ("7", refused("7")),
        ("0", refused("0")),
    ] {
        let plain = format!("{{\"records\":[],\"format\":{version}}}");
        let line = forged_line(&header, &plain, "snapshot key 1");
        let mut forged = copy(&host).with_file("data/snapshot", &format!("{line}\n"));
        assert_eq!(run_on(&mut forged, show), expected, "format {version}");
        // Open for writing is refused the same way, and the store is not changed.
        if expected.starts_with("S0009") {
            let before = forged.files_under("data");
            let out = run_on(&mut forged, &writer(&put("b", 2)));
            assert_eq!(out, expected.replacen("S0009 ", "", 1), "format {version}");
            let mut after = forged.files_under("data");
            let mut before = before;
            after.remove(".oska-lock");
            before.remove(".oska-lock");
            assert_eq!(after, before, "format {version}");
        }
    }
}

#[test]
fn a_redaction_mark_survives_a_snapshot_and_a_reopen_and_the_store_is_in_format_6() {
    let mut host = made(KEEP_2);
    let steps = format!(
        "        st.set_actor(\"alice\")\n{}{}{}{}{}{DESCRIBE}",
        put("a", 1),
        put("a", 2),
        put("a", 3),
        "        lines.push(if st.redact(erasure, \"a\", 2, store.RedactReason.Mistake).is_ok() { \"redacted\" } else { \"failed\" })\n",
        SNAPSHOT
    );
    let out = run_on(&mut host, &writer(&steps));
    assert!(out.starts_with("redacted\nsnapshot\n"), "{out}");
    assert_eq!(format_of(&out), "6", "{out}");
    let steps = "            let marks = st.redactions().len()\n            lines.push(\"marks {marks}\")\n";
    let reopened = format!("{steps}{DESCRIBE_AFTER}");
    let out = run_on(&mut host, &reader(&reopened));
    assert!(out.starts_with("marks 1\n"), "{out}");
    assert_eq!(format_of(&out), "6", "{out}");
    // And through one more snapshot.
    let out = run_on(&mut host, &writer(&format!("{SNAPSHOT}{DESCRIBE}")));
    assert_eq!(format_of(&out), "6", "{out}");
    let out = run_on(&mut host, &reader(steps));
    assert_eq!(out, "marks 1\n");
}
