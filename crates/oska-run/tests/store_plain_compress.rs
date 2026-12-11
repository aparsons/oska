// SPDX-License-Identifier: Apache-2.0
//! Compression in the plaintext modes of `std.store` (#1107, #1108, spec
//! #1072, ADR 0055): a compressed batch or snapshot of a Plain or an
//! Authenticated store, read with a forged size field or a raised label.
//!
//! In a Sealed store the seal authenticates a unit's size. In a plaintext
//! store an editor who rebuilds the hash chain picks it, so the bound that
//! stops a decompression bomb is a cap on the size (`json.MAX_LENGTH`, the
//! most a record can hold), checked before anything is decompressed. The
//! stores are built once for each mode and copied. Every attack reads with
//! the interpreter only (`run`); the round trips that run natively too are
//! in `store_plain.rs` and `store_authenticated.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{run, FakeHost};
use std::sync::Mutex;

/// The files of a built store: path and text.
type Files = Vec<(String, String)>;

const KEY: &str = "Secret.new(\"snapshot key\".to_bytes())";

/// The most text one unit may claim: `json.MAX_LENGTH`.
const CAP: usize = 8_388_608;

fn program(body: &str) -> String {
    format!(
        r#"use std.ed25519
use std.json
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

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = {KEY}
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

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;

fn writing(mode: &str, ops: &str) -> String {
    format!(
        r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(json.encode(e.to_json()))?
    }}"#
    )
}

const BATCH: &str = "        var ws: List<store.Write<Item>> = []\n        for i in 1..61 {\n            ws.push(store.Write.put(\"key{i}\", Item(name: \"key{i}\", qty: i)))\n        }\n        let _ = st.batch_compressed(ws)\n";

const SNAPSHOT: &str = "        let _ = st.put(\"k1\", Item(name: \"k1\", qty: 1))\n        let _ = st.put(\"k2\", Item(name: \"k2\", qty: 2))\n        let _ = st.snapshot_compressed()\n        let _ = st.put(\"k3\", Item(name: \"k3\", qty: 3))\n";

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn output(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// A store of `mode` that one session of `ops` made, with its checkpoint.
/// Every commit signs, which is slow in the interpreter, so each store is
/// built once and its files are copied into a fresh host for every test.
fn built(mode: &str, ops: &str) -> FakeHost {
    static BUILT: Mutex<Vec<(String, Files)>> = Mutex::new(Vec::new());
    let id = format!("{mode}:{ops}");
    let mut cache = BUILT.lock().expect("the cache");
    let found = cache
        .iter()
        .find(|(made, _)| *made == id)
        .map(|(_, files)| files.clone());
    let files = found.unwrap_or_else(|| {
        let mut host = world();
        assert_eq!(output(&mut host, &writing(mode, ops)), "done\n");
        let files: Files = [
            "data/log",
            "data/protected",
            "data/snapshot",
            "cp/checkpoint",
        ]
        .iter()
        .filter_map(|p| host.file(p).map(|t| ((*p).to_string(), t.to_string())))
        .collect();
        cache.push((id, files.clone()));
        files
    });
    drop(cache);
    let mut host = world();
    for (path, text) in &files {
        host = host.with_file(path, text);
    }
    host
}

/// The SHA-256 of `text`, through the Oska program that computes it.
fn sha256_hex(text: &str) -> String {
    let src = format!(
        "use std.sha2\nfn main(io: Stdout) -> Result<(), IoError> {{\n    \
         io.println(sha2.sha256(\"{}\".to_bytes()).to_hex())?\n    Ok(())\n}}\n",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('{', "\\{")
            .replace('}', "\\}")
    );
    let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout.trim().to_string()
}

/// The log with `edit` applied to the body of its first line and every hash
/// from there on recomputed and relinked, so the chain is whole again: an
/// attacker needs no key for that.
fn forge_log(host: &FakeHost, edit: &dyn Fn(&str) -> String) -> FakeHost {
    let log = host.file("data/log").expect("the log").to_string();
    let mut out = Vec::new();
    let mut old_id = String::new();
    let mut new_id = String::new();
    for (i, line) in log.lines().enumerate() {
        let (id, body) = line.split_once(' ').expect("a record");
        let body = if i == 0 {
            edit(body)
        } else {
            body.replacen(&old_id, &new_id, 1)
        };
        old_id = id.to_string();
        new_id = sha256_hex(&body);
        out.push(format!("{new_id} {body}"));
    }
    FakeHost::from_world(host.world()).with_file("data/log", &format!("{}\n", out.join("\n")))
}

/// A block of one literal and a match of `total - 1` bytes in all: a few
/// hundred input bytes that decompress to `total` bytes.
fn bomb_block(total: usize) -> String {
    let ext = total - 1 - 19;
    let mut hex = String::from("1f610100");
    hex.push_str(&"ff".repeat(ext / 255));
    hex.push_str(&format!("{:02x}", ext % 255));
    // The closing sequence: no literals.
    hex.push_str("00");
    hex
}

/// `text` with the unit's `size` and `block` replaced.
fn forge_unit(text: &str, size: usize, block: &str) -> String {
    let at = text.find("\"size\":").expect("a size") + 7;
    let end = at + text[at..].find([',', '}']).expect("the end of the size");
    let text = format!("{}{}{}", &text[..at], size, &text[end..]);
    let at = text.find("\"block\":\"").expect("a block") + 9;
    let end = at + text[at..].find('"').expect("the end of the block");
    format!("{}{}{}", &text[..at], block, &text[end..])
}

/// The snapshot's unit line (its second line: the snapshot is many lines, a
/// line for each unit) with its content replaced by `content` (JSON text),
/// sealed under the store key with the line's own header and a good hash: the
/// file of someone who holds the key. The first line is kept as it was.
fn forge_snapshot(host: &FakeHost, content: &str) -> FakeHost {
    let mut host = FakeHost::from_world(host.world()).with_file("data/content.json", content);
    let src = r#"use std.chacha20poly1305
use std.hkdf
use std.json
use std.sha2

fn record_key(seq: Int) -> Secret<Bytes> {
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("snapshot key".to_bytes()))
    match hkdf.expand(prk, "snapshot line key 2 {seq}".to_bytes(), 32) {
        Some(k) => k
        None => Secret.new(Bytes.new())
    }
}

fn split(text: String) -> List<String> {
    match text.split_once(" ") {
        Some(p) => [p.at(0), p.at(1)]
        None => ["", ""]
    }
}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let old = read.read_to_string(Path.new("snapshot"))?.assume_trusted()
    let lines = old.split("\n")
    let line = split(lines.at(1))
    let halves = split(line.at(1))
    let header = halves.at(0)
    let seq = match json.parse(header) {
        Ok(v) => match v.int("seq") {
            Some(n) => n
            None => 0
        }
        Err(_) => 0
    }
    let content = read.read_to_string(Path.new("content.json"))?.assume_trusted()
    var nonce = Bytes.new()
    for i in 0..12 {
        nonce.push(0)
    }
    match chacha20poly1305.seal(record_key(seq), nonce, header.to_bytes(), Secret.new(content.to_bytes())) {
        Some(s) => {
            let nonce_hex = nonce.to_hex()
            let sealed_hex = s.expose().to_hex()
            let body = "{header} {nonce_hex}{sealed_hex}"
            let id = sha2.sha256(body.to_bytes()).to_hex()
            let first = lines.at(0)
            dir.write(Path.new("snapshot"), "{first}\n{id} {body}\n")?
        }
        None => io.println("no seal")?
    }
    Ok(())
}
"#;
    let out = run(src, &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    assert_eq!(out.stdout, "");
    host
}

fn units_content(label: &str, size: usize, block: &str) -> String {
    format!(
        "{{\"block\":\"{block}\",\"class\":\"{label}\",\"size\":{size},\"trust\":\"untrusted\"}}"
    )
}

/// A compressed batch whose unit claims one byte more than the cap, with a
/// block that really expands to that much, is refused before it is
/// decompressed.
fn batch_bomb_is_refused(mode: &str) {
    let host = built(mode, BATCH);
    let log = host.file("data/log").expect("the log").to_string();
    assert!(log.contains("\"units\""), "the batch is compressed: {log}");
    let size = CAP + 1;
    let mut forged = forge_log(&host, &|b| forge_unit(b, size, &bomb_block(size)));
    let out = output(&mut forged, DESCRIBE);
    assert!(out.contains("\"code\":\"S0004\""), "{mode}: {out}");
    assert!(out.contains("\"line\":1"), "{mode}: {out}");
    assert!(out.contains("more than a unit may"), "{mode}: {out}");
}

/// The same for a compressed snapshot: it reads as damaged, and the log
/// that follows it does not go back to record 1.
fn snapshot_bomb_is_refused(mode: &str) {
    let host = built(mode, SNAPSHOT);
    let size = CAP + 1;
    let mut forged = forge_snapshot(&host, &units_content("public", size, &bomb_block(size)));
    let out = output(&mut forged, DESCRIBE);
    assert!(out.contains("more than a unit may"), "{mode}: {out}");
    // A size in bounds that is not the block's size is still refused.
    let mut forged = forge_snapshot(&host, &units_content("public", 5, &bomb_block(40)));
    let out = output(&mut forged, DESCRIBE);
    assert!(out.contains("snapshot"), "{mode}: {out}");
    assert!(!out.contains("\"records\""), "{mode}: {out}");
}

/// A snapshot whose unit names a class above Public is refused, and none of
/// its records is read.
fn snapshot_label_is_refused(mode: &str) {
    let host = built(mode, SNAPSHOT);
    let mut forged = forge_snapshot(&host, &units_content("secret", 5, "1078"));
    let out = output(&mut forged, DESCRIBE);
    assert!(out.contains("snapshot"), "{mode}: {out}");
    assert!(out.contains("label"), "{mode}: {out}");
    assert!(!out.contains("\"records\""), "{mode}: {out}");
}

#[test]
fn a_forged_size_in_a_plain_store_is_refused() {
    batch_bomb_is_refused("Plain");
    snapshot_bomb_is_refused("Plain");
}

#[test]
fn a_forged_size_in_an_authenticated_store_is_refused() {
    batch_bomb_is_refused("Authenticated");
    snapshot_bomb_is_refused("Authenticated");
}

#[test]
fn a_raised_label_in_a_plain_snapshot_is_refused_as_corrupt() {
    snapshot_label_is_refused("Plain");
}

#[test]
fn a_raised_label_in_an_authenticated_snapshot_is_refused_as_corrupt() {
    snapshot_label_is_refused("Authenticated");
}
