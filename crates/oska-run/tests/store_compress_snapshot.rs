// SPDX-License-Identifier: Apache-2.0
//! Compression of snapshots in `std.store` (#1107, spec #1072, ADR 0055).
//!
//! `Store.snapshot_compressed` writes the live records in compression units.
//! These tests prove that it is off unless a program asks for it, that a
//! store reads the same with and without it, that a unit never mixes labels,
//! and that a forged size field is refused (a decompression bomb). The
//! programs are Oska programs and run on the interpreter and natively
//! (`common/mod.rs`). The forging and inspecting tools are Oska programs
//! too: they know the store's key schedule (`std.hkdf`, `std.chacha20poly1305`)
//! and so play an attacker who holds the key, which is the case that only the
//! size field, and not the seal, can stop.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::sync::Mutex;

const KEY: &str = "Secret.new(\"snapshot key\".to_bytes())";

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

fn label_text(l: Option<store.Label>) -> String {{
    match l {{
        Some(label) => {{
            if label.is_trusted() {{ "trusted" }} else {{ "untrusted" }}
        }}
        None => "none"
    }}
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    let l = label_text(rd.label(key))
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}} {{l}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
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
    let vcodec = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

const SHOW_ALL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
        }
        Err(e) => io.println(e.message())?
    }"#;

fn writing(ops: &str) -> String {
    writing_with("codec", ops)
}

fn writing_with(codec: &str, ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, {codec}, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

const SNAPSHOT: &str = "        let _ = st.snapshot()\n";
const COMPRESSED: &str = "        let _ = st.snapshot_compressed()\n";

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// A store that one session of `ops` made, with its checkpoint. Every commit
/// signs, which is slow in the interpreter, so each distinct `ops` is run
/// once and its files (log, marker, checkpoint) are copied into a fresh host
/// for every test that starts from it.
fn built(ops: &str) -> FakeHost {
    static BUILT: Mutex<Vec<(String, [String; 3])>> = Mutex::new(Vec::new());
    // The lock is held while a store is built, so two tests that need the
    // same one build it once.
    let mut cache = BUILT.lock().expect("the cache");
    let found = cache
        .iter()
        .find(|(made, _)| made == ops)
        .map(|(_, files)| files.clone());
    let [log, marker, checkpoint] = found.unwrap_or_else(|| {
        let mut host = world();
        assert_eq!(stdout(&mut host, &writing(ops)), "done\n");
        let files = [
            host.file("data/log").expect("the log").to_string(),
            host.file("data/protected").expect("the marker").to_string(),
            host.file("cp/checkpoint")
                .expect("the checkpoint")
                .to_string(),
        ];
        cache.push((ops.to_string(), files.clone()));
        files
    });
    drop(cache);
    world()
        .with_file("data/log", &log)
        .with_file("data/protected", &marker)
        .with_file("cp/checkpoint", &checkpoint)
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The common start of a tool program: the store's key schedule.
const TOOL_HEAD: &str = r#"use std.chacha20poly1305
use std.hkdf
use std.json
use std.sha2

fn line_key(seq: Int, n: Int) -> Secret<Bytes> {
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("snapshot key".to_bytes()))
    match hkdf.expand(prk, "snapshot line key {n} {seq}".to_bytes(), 32) {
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
"#;

/// Print the opened content of the unit lines of the snapshot (it is many
/// lines: the first counts them, and a compressed one has a line for each
/// unit), as an attacker with the key sees them, one to a line.
fn inspect(host: &mut FakeHost) -> String {
    let src = format!(
        r#"{TOOL_HEAD}
fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let old = read.read_to_string(Path.new("snapshot"))?.assume_trusted()
    let lines = old.split("\n")
    var n = 2
    while n <= lines.len() - 1 {{
        let line = split(lines.at(n - 1))
        let halves = split(line.at(1))
        let header = halves.at(0)
        let seq = match json.parse(header) {{
            Ok(v) => match v.int("seq") {{
                Some(k) => k
                None => 0
            }}
            Err(_) => 0
        }}
        let raw = match Bytes.from_hex(halves.at(1)) {{
            Some(b) => b
            None => Bytes.new()
        }}
        match chacha20poly1305.open(line_key(seq, n), raw.slice(0, 12), header.to_bytes(), raw.slice(12, raw.len())) {{
            Some(p) => {{
                let text = p.expose().to_text()
                match text {{
                    Some(t) => io.println(t)?
                    None => io.println("not text")?
                }}
            }}
            None => io.println("does not open")?
        }}
        n = n + 1
    }}
    Ok(())
}}
"#
    );
    let out = run(&src, host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout
}

/// Replace the content of the snapshot's unit line (its second line) with
/// `content` (JSON text), sealed under the right key with the line's own
/// header and a good hash: the file of an attacker who holds the store key.
/// The first line is kept as it was.
fn forge(host: &mut FakeHost, content: &str) {
    *host = FakeHost::from_world(host.world()).with_file("data/content.json", content);
    let src = format!(
        r#"{TOOL_HEAD}
fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let old = read.read_to_string(Path.new("snapshot"))?.assume_trusted()
    let lines = old.split("\n")
    let line = split(lines.at(1))
    let halves = split(line.at(1))
    let header = halves.at(0)
    let seq = match json.parse(header) {{
        Ok(v) => match v.int("seq") {{
            Some(n) => n
            None => 0
        }}
        Err(_) => 0
    }}
    let content = read.read_to_string(Path.new("content.json"))?.assume_trusted()
    var nonce = Bytes.new()
    for i in 0..12 {{
        nonce.push(0)
    }}
    match chacha20poly1305.seal(line_key(seq, 2), nonce, header.to_bytes(), Secret.new(content.to_bytes())) {{
        Some(s) => {{
            let nonce_hex = nonce.to_hex()
            let sealed_hex = s.expose().to_hex()
            let body = "{{header}} {{nonce_hex}}{{sealed_hex}}"
            let id = sha2.sha256(body.to_bytes()).to_hex()
            let first = lines.at(0)
            dir.write(Path.new("snapshot"), "{{first}}\n{{id}} {{body}}\n")?
        }}
        None => io.println("no seal")?
    }}
    Ok(())
}}
"#
    );
    let out = run(&src, host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    assert_eq!(out.stdout, "");
}

/// `n` similar records `key1`.. in one batch (one record, one signature), so
/// the snapshot has much to compress.
fn many(n: usize) -> String {
    format!(
        "        var ws: List<store.Write<Item>> = []\n        for i in 1..{} {{\n            ws.push(store.Write.put(\"key{{i}}\", Item(name: \"key{{i}}\", qty: i)))\n        }}\n        let _ = st.batch(ws)\n",
        n + 1
    )
}

const COUNT_ALL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            let n = rd.len()
            io.println("opened: {how} records: {n}")?
            show(io, rd, "key1")?
            show(io, rd, "key150")?
        }
        Err(e) => io.println(e.message())?
    }"#;

// ---- off by default, and the same reads ----------------------------------------------------

#[test]
fn compression_is_off_unless_the_program_asks_for_it() {
    let mut plain = built(&many(150));
    stdout(&mut plain, &writing(SNAPSHOT));
    let mut packed = built(&many(150));
    stdout(&mut packed, &writing(COMPRESSED));
    let plain_size = plain.file("data/snapshot").expect("snapshot").len();
    let packed_size = packed.file("data/snapshot").expect("snapshot").len();
    assert!(
        packed_size * 2 < plain_size,
        "similar records compress: {packed_size} against {plain_size}"
    );
    // The plain snapshot has a line for each record, never a unit.
    let content = inspect(&mut plain);
    assert!(content.contains("\"key\":") && !content.contains("\"block\""));
    let content = inspect(&mut packed);
    assert!(content.contains("\"block\"") && !content.contains("\"key\":"));
}

#[test]
fn a_store_opens_and_reads_the_same_with_and_without_compression() {
    let mut plain = built(&many(150));
    stdout(&mut plain, &writing(SNAPSHOT));
    let mut packed = built(&many(150));
    stdout(
        &mut packed,
        &writing(&format!("{COMPRESSED}{}", put("tail", 9))),
    );
    let a = stdout(&mut plain, COUNT_ALL);
    let b = stdout(&mut packed, COUNT_ALL);
    assert_eq!(
        a,
        "opened: snapshot records: 150\nkey1=1 untrusted\nkey150=150 untrusted\n"
    );
    assert_eq!(
        b.replace("151", "150"),
        a,
        "the tail record is the only difference"
    );
    // A writer opens from it and a later plain snapshot replaces it.
    assert_eq!(
        stdout(
            &mut packed,
            &writing(&format!("{}{SNAPSHOT}", put("more", 1)))
        ),
        "done\n"
    );
    assert!(stdout(&mut packed, COUNT_ALL).starts_with("opened: snapshot records: 152\n"));
}

// ---- units never mix labels ------------------------------------------------------------------

/// The `trust` of each unit in the opened content, in order.
fn unit_trusts(content: &str) -> Vec<String> {
    content
        .split("\"trust\":\"")
        .skip(1)
        .map(|t| t.split('"').next().expect("a value").to_string())
        .collect()
}

#[test]
fn a_unit_never_mixes_trust_and_a_mixed_store_is_split() {
    let mut host = world();
    let ops = format!("{}{}", put("k1", 1), put("k3", 3));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let ops = format!("{}{}", put("k2", 2), put("k4", 4));
    assert_eq!(stdout(&mut host, &writing_with("vcodec", &ops)), "done\n");
    assert_eq!(stdout(&mut host, &writing(COMPRESSED)), "done\n");
    let trusts = unit_trusts(&inspect(&mut host));
    assert_eq!(trusts.len(), 2, "one unit for each trust flag: {trusts:?}");
    assert_ne!(trusts[0], trusts[1]);
    // Every record keeps its own label through the units.
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "opened: snapshot\nk1=1 untrusted\nk2=2 trusted\nk3=3 untrusted\nk4=4 trusted\n"
    );
}

#[test]
fn a_large_label_group_is_split_into_units_of_at_most_64_kib() {
    let mut host = world();
    // 400 records of about 200 bytes each: more than one unit of one label.
    let pad = "x".repeat(180);
    // One batch: one record and one signature, so the test does not sign 400
    // times; the snapshot it writes is the same.
    let ops = format!(
        "        var ws: List<store.Write<Item>> = []\n        for i in 1..401 {{\n            ws.push(store.Write.put(\"key{{i}}\", Item(name: \"{pad}{{i}}\", qty: i)))\n        }}\n        let _ = st.batch(ws)\n"
    );
    assert_eq!(
        stdout(&mut host, &writing(&format!("{ops}{COMPRESSED}"))),
        "done\n"
    );
    let units = unit_trusts(&inspect(&mut host));
    assert!(units.len() >= 2, "{units:?}");
    assert!(units.iter().all(|t| t == &units[0]));
    assert!(stdout(&mut host, COUNT_ALL).starts_with("opened: snapshot records: 400\n"));
}

// ---- attacks: the size field -----------------------------------------------------------------------

/// A block of one literal and a match of `runs` * 255 bytes: a few hundred
/// input bytes that decompress to many thousands.
fn bomb_block(runs: usize) -> String {
    let mut hex = String::from("1f6101 00".replace(' ', "").as_str());
    for _ in 0..runs {
        hex.push_str("ff");
    }
    hex.push_str("00");
    // The closing sequence: no literals.
    hex.push_str("00");
    hex
}

fn units_content(size: i64, block: &str) -> String {
    format!(
        "{{\"block\":\"{block}\",\"class\":\"public\",\"size\":{size},\"trust\":\"untrusted\"}}"
    )
}

const BOMB_RESULT: &str = "store: corrupt snapshot: line 2: ";

fn a_good_store() -> FakeHost {
    let mut host = built(&format!("{}{}{}", put("k1", 1), put("k2", 2), put("k3", 3)));
    let ops = format!("{COMPRESSED}{}", put("k4", 4));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    host
}

#[test]
fn a_decompression_bomb_fails_on_the_authenticated_size_bound() {
    let mut host = a_good_store();
    // The attacker holds the key and seals a unit that claims 20 bytes and
    // holds a block that expands to over 100 thousand.
    forge(&mut host, &units_content(20, &bomb_block(400)));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(out.starts_with(BOMB_RESULT), "{out}");
    assert!(out.contains("too_large"), "{out}");
}

#[test]
fn a_forged_size_that_is_not_the_real_size_is_refused() {
    let mut host = a_good_store();
    // A real, small block of "x" (a literal-only block of one byte).
    let block = "1078";
    // The size is right: the unit opens as far as its text, which is not a
    // list of records, so it is refused for that.
    forge(&mut host, &units_content(1, block));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(
        out.starts_with(BOMB_RESULT) && !out.contains("size it says"),
        "{out}"
    );
    // A size above the real one: refused, nothing is allocated for it.
    forge(&mut host, &units_content(5000, block));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(
        out.starts_with(BOMB_RESULT) && out.contains("size it says"),
        "{out}"
    );
    // A size above the cap is refused before anything is decompressed.
    forge(&mut host, &units_content(1_099_511_627_776, block));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(
        out.starts_with(BOMB_RESULT) && out.contains("more than a unit may"),
        "{out}"
    );
    // A size below zero.
    forge(&mut host, &units_content(-5, block));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(
        out.starts_with(BOMB_RESULT) && out.contains("below zero"),
        "{out}"
    );
}

#[test]
fn a_size_edited_in_the_file_without_the_key_does_not_open() {
    let host = a_good_store();
    let text = host.file("data/snapshot").expect("snapshot").to_string();
    // Flip one hex digit of the unit line's seal and fix the hash: what an
    // attacker without the key can do. The seal refuses it.
    let (first, unit) = text.trim_end().split_once('\n').expect("two lines");
    let (_, body) = unit.split_once(' ').expect("hash and body");
    let mut chars: Vec<char> = body.chars().collect();
    let last = chars.len() - 40;
    chars[last] = if chars[last] == '0' { '1' } else { '0' };
    let body: String = chars.into_iter().collect();
    let hash = {
        let escaped = body
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('{', "\\{")
            .replace('}', "\\}");
        let src = format!(
            "use std.sha2\nfn main(io: Stdout) -> Result<(), IoError> {{\n    io.println(sha2.sha256(\"{escaped}\".to_bytes()).to_hex())?\n    Ok(())\n}}\n"
        );
        run(&src, &mut FakeHost::new(), &["prog.osk".to_string()])
            .stdout
            .trim()
            .to_string()
    };
    let mut host = FakeHost::from_world(host.world())
        .with_file("data/snapshot", &format!("{first}\n{hash} {body}\n"));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(
        out.starts_with(BOMB_RESULT) && out.contains("does not open"),
        "{out}"
    );
}
