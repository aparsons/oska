// SPDX-License-Identifier: Apache-2.0
//! Compression of batches in `std.store` (#1108, spec #1072, ADR 0055).
//!
//! `Store.batch_compressed` writes a batch's writes as compression units. A
//! batch is one record with one label and one writer, so a unit never mixes
//! trust, classification or writers; each unit carries the size of its text
//! inside the record's seal, and opening refuses a unit that gives any other
//! size. These tests prove that compression is off unless a program asks for
//! it, that a store reads the same with and without it, that the label of a
//! record is the record's and not the unit's, and that a forged size field
//! is refused (a decompression bomb). The programs are Oska programs and run
//! on the interpreter and natively (`common/mod.rs`). The forging and
//! inspecting tools are Oska programs too: they know the store's key
//! schedule and so play an attacker who holds the key, which is the case
//! that only the size field, and not the seal, can stop. Every commit
//! signs, which is slow in the interpreter, so each distinct store is built
//! once and its files are copied for every test that starts from it.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::sync::Mutex;

const KEY: &str = "Secret.new(\"batch key\".to_bytes())";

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
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
        }
        Err(e) => io.println(e.message())?
    }"#;

const COUNT_ALL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let n = rd.len()
            io.println("records: {n}")?
            show(io, rd, "key1")?
            show(io, rd, "key150")?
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

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// A store that one session of `ops` made, with its checkpoint, built once
/// per distinct `ops` and copied into a fresh host.
fn built(ops: &str) -> FakeHost {
    static BUILT: Mutex<Vec<(String, [String; 3])>> = Mutex::new(Vec::new());
    let mut cache = BUILT.lock().expect("the cache");
    let found = cache
        .iter()
        .find(|(made, _)| made == ops)
        .map(|(_, files)| files.clone());
    let [log, marker, checkpoint] = found.unwrap_or_else(|| {
        let mut host = world();
        assert_eq!(
            build(&mut host, &writing(ops)),
            "done
"
        );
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

/// Run a session that writes, on the interpreter only. Signing is slow, so a
/// store is built once and not on both backends; every read of it, and so
/// every refusal, still runs on both (`stdout`).
fn build(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// A batch of `n` similar writes `key1`.., written with `call`.
fn many_with(call: &str, n: usize, pad: &str) -> String {
    format!(
        "        var ws: List<store.Write<Item>> = []\n        for i in 1..{} {{\n            ws.push(store.Write.put(\"key{{i}}\", Item(name: \"{pad}{{i}}\", qty: i)))\n        }}\n        let _ = st.{call}(ws)\n",
        n + 1
    )
}

fn many(call: &str, n: usize) -> String {
    many_with(call, n, "key")
}

/// The common start of a tool program: the store's key schedule.
const TOOL_HEAD: &str = r#"use std.chacha20poly1305
use std.ed25519
use std.hkdf
use std.json
use std.sha2

fn record_key(seq: Int) -> Secret<Bytes> {
    let prk = hkdf.extract(Secret.new("oska.store.v1".to_bytes()), Secret.new("batch key".to_bytes()))
    match hkdf.expand(prk, "key {seq}".to_bytes(), 32) {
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

/// The first line of the log, opened: its header, then its content.
fn inspect(host: &mut FakeHost) -> String {
    let src = format!(
        r#"{TOOL_HEAD}
fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let old = read.read_to_string(Path.new("log"))?.assume_trusted()
    let line = split(old.split("\n").at(0))
    let halves = split(line.at(1))
    let header = halves.at(0)
    let seq = match json.parse(header) {{
        Ok(v) => match v.int("seq") {{
            Some(n) => n
            None => 0
        }}
        Err(_) => 0
    }}
    let raw = match Bytes.from_hex(halves.at(1)) {{
        Some(b) => b
        None => Bytes.new()
    }}
    match chacha20poly1305.open(record_key(seq), raw.slice(0, 12), header.to_bytes(), raw.slice(12, raw.len())) {{
        Some(p) => {{
            let text = p.expose().to_text()
            match text {{
                Some(t) => io.println("{{header}} {{t}}")?
                None => io.println("not text")?
            }}
        }}
        None => io.println("does not open")?
    }}
    Ok(())
}}
"#
    );
    let out = run(&src, host, &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout
}

/// Replace the content of the first record of the log (which must be the
/// only one) with `content` (JSON text), sealed under the right key with the
/// record's own header and a good hash: the file of an attacker who holds the
/// store key.
fn forge(host: &mut FakeHost, content: &str) {
    *host = FakeHost::from_world(host.world()).with_file("data/content.json", content);
    let src = format!(
        r#"{TOOL_HEAD}
fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let old = read.read_to_string(Path.new("log"))?.assume_trusted()
    let line = split(old.split("\n").at(0))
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
    match chacha20poly1305.seal(record_key(seq), nonce, header.to_bytes(), Secret.new(content.to_bytes())) {{
        Some(s) => {{
            let nonce_hex = nonce.to_hex()
            let sealed_hex = s.expose().to_hex()
            let body = "{{header}} {{nonce_hex}}{{sealed_hex}}"
            let id = sha2.sha256(body.to_bytes()).to_hex()
            dir.write(Path.new("log"), "{{id}} {{body}}\n")?
            let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
            match ed25519.SigningKey.from_seed(seed) {{
                Some(signer) => {{
                    let sig = signer.sign("oska.store.checkpoint.v1 {{seq}} {{id}}".to_bytes()).to_hex()
                    let at = json.Value.Number(json.Number.from_int(seq))
                    let text = json.encode(json.Value.Object([json.Member(key: "seq", value: at), json.Member(key: "head", value: json.Value.Text(id)), json.Member(key: "sig", value: json.Value.Text(sig))]))
                    fs.write_only().restrict_to("/cp").write(Path.new("checkpoint"), "{{text}}\n")?
                }}
                None => io.println("no signer")?
            }}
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

/// A store whose log is one batch of three writes, made once per call.
fn a_good_store() -> FakeHost {
    built("        let _ = st.batch_compressed([store.Write.put(\"k1\", Item(name: \"k1\", qty: 1)), store.Write.put(\"k2\", Item(name: \"k2\", qty: 2))])\n")
}

// ---- off by default, and the same reads ----------------------------------------------------

#[test]
fn compression_is_off_unless_the_program_asks_for_it() {
    let mut plain = built(&many("batch", 150));
    let mut packed = built(&many("batch_compressed", 150));
    let plain_size = plain.file("data/log").expect("log").len();
    let packed_size = packed.file("data/log").expect("log").len();
    assert!(
        packed_size * 4 < plain_size * 3,
        "similar writes compress: {packed_size} against {plain_size}"
    );
    // An ordinary batch has entries, never units.
    let content = inspect(&mut plain);
    assert!(content.contains("\"entries\"") && !content.contains("\"units\""));
    let content = inspect(&mut packed);
    assert!(content.contains("\"units\"") && !content.contains("\"entries\""));
}

#[test]
fn a_store_reads_the_same_with_and_without_compression() {
    // The same writes, with a delete and an overwrite in the batch, then a
    // second batch of the other kind and a snapshot.
    let tail = "        let _ = st.batch([store.Write.delete(\"key2\"), store.Write.put(\"key3\", Item(name: \"again\", qty: 33)), store.Write.put(\"key1\", Item(name: \"late\", qty: 100)), store.Write.delete(\"key9\")])\n";
    let tail_c = tail.replace("st.batch(", "st.batch_compressed(");
    let mut plain = built(&format!("{}{tail}", many("batch", 150)));
    let mut packed = built(&format!("{}{tail_c}", many("batch_compressed", 150)));
    let all = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let n = rd.len()
            io.println("records: {n}")?
            show(io, rd, "key1")?
            show(io, rd, "key2")?
            show(io, rd, "key3")?
            show(io, rd, "key150")?
        }
        Err(e) => io.println(e.message())?
    }"#;
    let a = stdout(&mut plain, all);
    let b = stdout(&mut packed, all);
    assert_eq!(
        a,
        "records: 148\nkey1=100 untrusted\nkey2=-\nkey3=33 untrusted\nkey150=150 untrusted\n"
    );
    assert_eq!(a, b);
    // A snapshot of the compressed log reads the same, and a writer opens it.
    assert_eq!(
        build(&mut packed, &writing("        let _ = st.snapshot()\n")),
        "done\n"
    );
    assert_eq!(stdout(&mut packed, all), a);
    assert_eq!(build(&mut packed, &writing(&put("more", 1))), "done\n");
    assert!(stdout(&mut packed, all).starts_with("records: 149\n"));
}

#[test]
fn an_empty_compressed_batch_writes_nothing() {
    let mut host = world();
    let ops = "        let _ = st.batch_compressed([])\n";
    assert_eq!(build(&mut host, &writing(ops)), "done\n");
    assert_eq!(host.file("data/log").unwrap_or_default(), "");
}

// ---- units never mix labels or writers -------------------------------------------------------

#[test]
fn a_batch_has_one_label_and_batches_of_different_trust_are_never_joined() {
    let mut host = world();
    let one = "        let _ = st.batch_compressed([store.Write.put(\"k1\", Item(name: \"k1\", qty: 1)), store.Write.put(\"k3\", Item(name: \"k3\", qty: 3))])\n";
    let two = "        let _ = st.batch_compressed([store.Write.put(\"k2\", Item(name: \"k2\", qty: 2)), store.Write.put(\"k4\", Item(name: \"k4\", qty: 4))])\n";
    assert_eq!(build(&mut host, &writing(one)), "done\n");
    assert_eq!(build(&mut host, &writing_with("vcodec", two)), "done\n");
    // Two writes with two labels are two records of the log, each its own
    // unit: no unit holds a trusted and an untrusted write.
    let log = host.file("data/log").expect("log").to_string();
    assert_eq!(log.lines().count(), 2, "{log}");
    assert_eq!(
        stdout(&mut host, SHOW_ALL),
        "k1=1 untrusted\nk2=2 trusted\nk3=3 untrusted\nk4=4 trusted\n"
    );
}

#[test]
fn a_label_written_inside_a_unit_is_not_believed() {
    // An attacker with the key puts `trusted` and `confidential` members in a
    // unit. The unit's text is only the writes: the label is the record's
    // header, which says untrusted and public, so the writes keep it.
    let mut host = a_good_store();
    let text = "{\"entries\":[{\"op\":\"put\",\"key\":\"k1\",\"trust\":\"trusted\",\"class\":\"confidential\",\"value\":{\"name\":\"k1\",\"qty\":1}}]}";
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    let block = {
        // A literal-only block of the text: a token, the length, the bytes.
        let bytes = text.as_bytes();
        let mut hex = String::new();
        assert!(bytes.len() > 15 && bytes.len() < 270);
        hex.push_str("f0");
        hex.push_str(&format!("{:02x}", bytes.len() - 15));
        for b in bytes {
            hex.push_str(&format!("{b:02x}"));
        }
        hex
    };
    let _ = escaped;
    forge(
        &mut host,
        &format!(
            "{{\"op\":\"batch\",\"units\":[{{\"block\":\"{block}\",\"size\":{}}}]}}",
            text.len()
        ),
    );
    let out = stdout(&mut host, SHOW_ALL);
    assert_eq!(out, "k1=1 untrusted\nk2=-\nk3=-\nk4=-\n", "{out}");
}

#[test]
fn a_large_batch_is_split_into_units_of_at_most_64_kib() {
    let mut host = world();
    // 290 writes of about 260 bytes each: more than one unit.
    let pad = "x".repeat(200);
    assert_eq!(
        build(
            &mut host,
            &writing(&many_with("batch_compressed", 290, &pad))
        ),
        "done\n"
    );
    let content = inspect(&mut host);
    let units = content.matches("\"size\":").count();
    assert!(units >= 2, "{content}");
    assert_eq!(host.file("data/log").expect("log").lines().count(), 1);
    assert!(stdout(&mut host, COUNT_ALL).starts_with("records: 290\n"));
}

// ---- attacks: the size field -----------------------------------------------------------------------

/// A block of one literal and a match of `runs` * 255 bytes: a few hundred
/// input bytes that decompress to many thousands.
fn bomb_block(runs: usize) -> String {
    let mut hex = String::from("1f610100");
    for _ in 0..runs {
        hex.push_str("ff");
    }
    hex.push_str("00");
    // The closing sequence: no literals.
    hex.push_str("00");
    hex
}

fn units_content(size: i64, block: &str) -> String {
    format!("{{\"op\":\"batch\",\"units\":[{{\"block\":\"{block}\",\"size\":{size}}}]}}")
}

const BOMB_RESULT: &str = "store: corrupt log: line 1:";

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
    // list of entries, so it is refused for that.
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
    // A unit with no size at all.
    forge(
        &mut host,
        &format!("{{\"op\":\"batch\",\"units\":[{{\"block\":\"{block}\"}}]}}"),
    );
    let out = stdout(&mut host, SHOW_ALL);
    assert!(
        out.starts_with(BOMB_RESULT) && out.contains("without a size"),
        "{out}"
    );
}

#[test]
fn a_batch_with_both_entries_and_units_is_refused() {
    let mut host = a_good_store();
    forge(&mut host, "{\"op\":\"batch\",\"entries\":[],\"units\":[]}");
    let out = stdout(&mut host, SHOW_ALL);
    assert!(out.contains("both entries and units"), "{out}");
}

#[test]
fn a_record_edited_without_the_key_does_not_open() {
    let host = a_good_store();
    let text = host.file("data/log").expect("log").to_string();
    // Flip one hex digit of the seal and fix the hash: what an attacker
    // without the key can do. The seal refuses it.
    let (_, body) = text.trim_end().split_once(' ').expect("hash and body");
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
    let mut host =
        FakeHost::from_world(host.world()).with_file("data/log", &format!("{hash} {body}\n"));
    let out = stdout(&mut host, SHOW_ALL);
    assert!(out.starts_with("store:") && out.contains("key"), "{out}");
}
