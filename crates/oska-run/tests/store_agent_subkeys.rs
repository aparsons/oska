// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s per-agent subkeys (spec #1074, ticket #1133): `agent_key`
//! derives a subkey from the store key and an agent id (HKDF), so a store
//! opened with it holds only that agent's records. No new secret is stored.
//! Each program runs on the interpreter and natively (`common/mod.rs`) and
//! must print the same.
//!
//! The attack tests: one agent's subkey does not open another's records nor
//! the store key's; a plaintext mode is refused with a typed error; the
//! subkey and the store key never reach the directory or a printed line.

mod common;

use common::run_differential;
use oska_run::FakeHost;

/// The record type, its codec, `main` with `read` and `dir` on `/data` and
/// `key` the store key; `body` runs inside it.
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

fn failed(e: store.StoreError) -> Untrusted<String> {{
    let code = e.code()
    let message = e.message()
    "{{code}} {{message}}"
}}

/// The subkey of `agent` as hex (`error` when it is refused).
fn hex_of(key: Secret<Bytes>, agent: Untrusted<String>) -> String {{
    match store.agent_key(key, "sealed", agent) {{
        Ok(k) => k.expose().to_hex()
        Err(_) => "error"
    }}
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("agent store key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// The subkey of `agent` in a sealed store, as a name `k`, or the error's
/// line printed and the program ended.
fn subkey(agent: &str) -> String {
    format!(
        r#"    let k = match store.agent_key(key, "sealed", "{agent}") {{
        Ok(k) => k
        Err(e) => {{
            io.println(failed(e))?
            return Ok(())
        }}
    }}"#
    )
}

/// Write `a1` with `qty` under the subkey of `agent`; prints `ok` or the error.
fn write_as(agent: &str, qty: i64) -> String {
    format!(
        r#"{}
    let r = store.open(read, dir, k, codec, cp, |s: store.Store<Item>| {{
        var st = s
        match st.put("a1", Item(name: "TOPSECRETVALUE", qty: {qty})) {{
            Ok(_) => "ok"
            Err(e) => failed(e)
        }}
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(failed(e))?
    }}"#,
        subkey(agent)
    )
}

/// Read `a1` under the subkey of `agent`.
fn read_as(agent: &str) -> String {
    format!(
        r#"{}
    match store.read_protected(read, k, codec, cp) {{
        Ok(st) => match st.get("a1") {{
            Some(i) => io.println("qty {{i.qty}}")?
            None => io.println("none")?
        }}
        Err(e) => io.println(failed(e))?
    }}"#,
        subkey(agent)
    )
}

/// Read `a1` under the store key itself.
const READ_AS_STORE: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(st) => match st.get("a1") {
            Some(i) => io.println("qty {i.qty}")?
            None => io.println("none")?
        }
        Err(e) => io.println(failed(e))?
    }"#;

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn run(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    format!("{}{}", out.stdout, out.stderr)
}

const WRONG_KEY: &str = "S0003";

#[test]
fn two_agents_have_different_subkeys_and_one_cannot_open_the_others_records() {
    let mut host = world();
    // The same id gives the same subkey; two ids give two subkeys.
    let same = r#"    var line = ""
    for same in [
        hex_of(key, "alice") == hex_of(key, "alice"),
        hex_of(key, "alice") == hex_of(key, "bob"),
        hex_of(key, "alice") == key.expose().to_hex(),
        hex_of(key, "alice bob") == hex_of(key, "alicebob"),
        hex_of(key, "bob") == hex_of(key, "alice bob"),
    ] {
        line = if same { "{line}T" } else { "{line}F" }
    }
    io.println(line)?"#;
    assert_eq!(run(&mut host, same), "TFFFF\n");

    // Alice writes; alice reads it back.
    assert_eq!(run(&mut host, &write_as("alice", 7)), "ok\n");
    assert_eq!(run(&mut host, &read_as("alice")), "qty 7\n");
    // Bob's subkey and the store key itself do not open it: a typed error, no value.
    let refused = run(&mut host, &read_as("bob"));
    assert!(refused.starts_with(WRONG_KEY), "{refused}");
    assert!(!refused.contains("TOPSECRETVALUE"), "{refused}");
    let refused = run(&mut host, READ_AS_STORE);
    assert!(refused.starts_with(WRONG_KEY), "{refused}");
    // Bob cannot write over alice's log either.
    let refused = run(&mut host, &write_as("bob", 9));
    assert!(refused.contains(WRONG_KEY), "{refused}");
    assert_eq!(run(&mut host, &read_as("alice")), "qty 7\n");
}

#[test]
fn a_plaintext_store_refuses_subkeys_with_a_typed_error() {
    let mut host = world();
    let body = r#"    for mode in ["sealed", "authenticated", "plain", "other"] {
        match store.agent_key(key, mode, "alice") {
            Ok(_) => io.println("{mode}: derived")?
            Err(e) => {
                let line = failed(e)
                io.println("{mode}: {line}")?
            }
        }
    }
    match store.agent_key(key, "sealed", "") {
        Ok(_) => io.println("empty: derived")?
        Err(e) => {
            let line = failed(e)
            io.println("empty: {line}")?
        }
    }"#;
    assert_eq!(
        run(&mut host, body),
        "sealed: derived\n\
         authenticated: S0020 store: subject keys refused: only a sealed store holds subject keys\n\
         plain: S0020 store: subject keys refused: only a sealed store holds subject keys\n\
         other: S0020 store: subject keys refused: only a sealed store holds subject keys\n\
         empty: S0007 store: corrupt log: an agent id is empty\n"
    );
}

#[test]
fn the_subkey_and_the_store_key_never_reach_the_directory_or_a_printed_line() {
    let mut host = world();
    let mut printed = run(&mut host, &write_as("alice", 7));
    printed.push_str(&run(&mut host, &read_as("alice")));
    printed.push_str(&run(&mut host, &read_as("bob")));
    printed.push_str(&run(&mut host, &write_as("bob", 1)));
    // The subkey's hex, taken from a run that prints it for this test only.
    let hex = run(
        &mut host,
        r#"    match store.agent_key(key, "sealed", "alice") {
        Ok(k) => io.println(k.expose().to_hex())?
        Err(e) => io.println(failed(e))?
    }"#,
    );
    let hex = hex.trim();
    assert_eq!(hex.len(), 64, "{hex}");
    let store_hex = run(&mut host, r#"    io.println(key.expose().to_hex())?"#);
    let store_hex = store_hex.trim();
    let mut held = printed;
    for dir in ["data", "cp"] {
        for (path, text) in host.files_under(dir) {
            held.push_str(&format!("\n--- {dir}/{path}\n{text}"));
        }
    }
    assert!(
        held.contains("--- data/log"),
        "the scan covers the log: {held}"
    );
    assert!(!held.contains(hex), "the subkey is in a file or a line");
    assert!(
        !held.contains(store_hex),
        "the store key is in a file or a line"
    );
    assert!(
        !held.contains("agent store key"),
        "the store key text leaked"
    );
    assert!(!held.contains("TOPSECRETVALUE"), "a record is not sealed");
}

#[test]
fn the_subkey_is_the_hkdf_sha256_of_the_store_key_with_a_length_prefixed_id() {
    // Known answers, computed outside Oska with RFC 5869 HKDF-SHA-256:
    // salt "oska.store.agent.v1", input key "agent store key", info
    // "oska.store.agent <len>:<id>", 32 bytes. They pin the salt, the info
    // text and the length prefix: a derivation without the prefix gives
    // 54dc75b2... for "alice", so this test is red without it.
    let mut host = world();
    let body = r#"    io.println(hex_of(key, "alice"))?
    io.println(hex_of(key, "bob"))?"#;
    assert_eq!(
        run(&mut host, body),
        "444fe41e3f1a36f96be2b77bd270fb0708287cb7b266ef07abb3034f58dd8bec\n\
         9493720714330504c7ba66030bfe6703e63f9e160e5d87c9f6bc880ba77b3038\n"
    );
}

#[test]
fn ids_that_differ_only_by_the_length_prefix_give_different_keys() {
    let mut host = world();
    // "5:alice" is what the derivation writes for "alice": an id that is
    // already in that form must not collide with the id it spells.
    let body = r#"    var line = ""
    for same in [
        hex_of(key, "alice") == hex_of(key, "bob"),
        hex_of(key, "alice") == hex_of(key, "5:alice"),
        hex_of(key, "a") == hex_of(key, "1:a"),
        hex_of(key, "alice") == hex_of(key, "Alice"),
        hex_of(key, "alice") == hex_of(key, "alice "),
    ] {
        line = if same { "{line}T" } else { "{line}F" }
    }
    io.println(line)?"#;
    assert_eq!(run(&mut host, body), "FFFFF\n");
}
