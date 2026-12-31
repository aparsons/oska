// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s checkpoint signed with ML-DSA-65 (ticket #1373, ADR 0053
//! amendment): `CheckpointCapability.new_mldsa` signs each checkpoint, a
//! tampered checkpoint is refused with `S0010`, an Ed25519 store still
//! verifies, and `replace_key` moves a store from Ed25519 to ML-DSA. ML-DSA
//! signs in seconds on the interpreter, so the stores are made once for the
//! file and each test copies their files.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{run, FakeHost};
use std::sync::OnceLock;

const SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const OTHER_SEED: &str = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";

/// `main` with `io`, `read` and `dir` on `/data`, and both kinds of checkpoint
/// capability on `/cp`; `body` runs with `fs`, `read`, `dir`, `key`, `codec`.
fn program(body: &str) -> String {
    format!(
        r#"use std.ed25519
use std.json
use std.mldsa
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

fn ed(fs: Fs, seed: String) -> Option<store.CheckpointCapability> {{
    let secret = Secret.new(Bytes.from_hex(seed).unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(secret)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn dsa(fs: Fs, seed: String) -> Option<store.CheckpointCapability> {{
    let bytes = Bytes.from_hex(seed).unwrap_or(Bytes.new())
    let array: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(bytes)
    match array {{
        Ok(a) => match mldsa.keygen_65(a) {{
            Ok(pair) => Some(store.CheckpointCapability.new_mldsa(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), pair))
            Err(_) => None
        }}
        Err(_) => None
    }}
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
    let key = Secret.new("store key".to_bytes())
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Print what `r` is: its text, or the error's code and message.
const RESULT: &str = r#"    match r {
        Ok(text) => io.println(text)?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

/// A body that opens with the capability `make` (`ed` or `dsa`) of `seed`
/// and runs `ops` on the store.
fn writing(make: &str, seed: &str, ops: &str) -> String {
    format!(
        r#"    match {make}(fs, "{seed}") {{
        Some(cp) => {{
            let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
                var st = s
{ops}
                "done"
            }})
{RESULT}
        }}
        None => io.println("no key")?
    }}"#
    )
}

fn reading(make: &str, seed: &str) -> String {
    format!(
        r#"    match {make}(fs, "{seed}") {{
        Some(cp) => match store.read_protected(read, key, codec, cp) {{
            Ok(rd) => {{
                show(io, rd, "a")?
            }}
            Err(e) => {{
                let code = e.code()
                let message = e.message()
                io.println("{{code}} {{message}}")?
            }}
        }}
        None => io.println("no key")?
    }}"#
    )
}

fn put(key: &str, qty: i64) -> String {
    format!("                let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn world_of(files: &[(&'static str, String)]) -> FakeHost {
    files
        .iter()
        .fold(world(), |host, (name, text)| host.with_file(name, text))
}

fn files_of(host: &FakeHost) -> Vec<(&'static str, String)> {
    ["data/log", "data/protected", "cp/checkpoint"]
        .map(|name| (name, host.file(name).expect(name).to_string()))
        .to_vec()
}

/// A store with the record `a`, signed with ML-DSA-65: made once.
fn mldsa_store() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        assert_eq!(
            stdout(&mut host, &writing("dsa", SEED, &put("a", 1))),
            "done\n"
        );
        files_of(&host)
    }))
}

/// A store with the record `a`, signed with Ed25519: made once.
fn ed_store() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        assert_eq!(
            stdout(&mut host, &writing("ed", SEED, &put("a", 1))),
            "done\n"
        );
        files_of(&host)
    }))
}

#[test]
fn a_new_checkpoint_verifies_and_names_its_algorithm() {
    let mut host = mldsa_store();
    assert_eq!(stdout(&mut host, &reading("dsa", SEED)), "a=1\n");
    let checkpoint = host.file("cp/checkpoint").expect("checkpoint").to_string();
    assert!(checkpoint.contains("\"alg\":\"mldsa65\""), "{checkpoint}");
    // 3309 signature bytes, as hex.
    let at = checkpoint.find("\"sig\":\"").expect("sig") + 7;
    let end = checkpoint[at..].find('"').expect("end");
    assert_eq!(end, 3309 * 2);
    let marker = host.file("data/protected").expect("marker");
    assert!(
        marker.starts_with("oska.store.protected.v2 mldsa65 "),
        "{marker}"
    );
    // The seed is in no file.
    for file in ["cp/checkpoint", "data/protected", "data/log"] {
        assert!(!host.file(file).expect("a file").contains(SEED), "{file}");
    }
}

#[test]
fn a_tampered_checkpoint_is_refused() {
    let host = mldsa_store();
    let text = host.file("cp/checkpoint").expect("checkpoint").to_string();
    let at = text.find("\"sig\":\"").expect("sig") + 7;
    let flipped = format!(
        "{}{}{}",
        &text[..at],
        if &text[at..=at] == "0" { "1" } else { "0" },
        &text[at + 1..]
    );
    let mut flipped = host.with_file("cp/checkpoint", &flipped);
    assert_eq!(
        stdout(&mut flipped, &reading("dsa", SEED)),
        "S0010 store: checkpoint: the checkpoint's signature does not verify: it was changed, or another key signed it\n"
    );
    // Taking the algorithm out does not turn it into a checkpoint of another kind.
    let stripped = text.replace("\"alg\":\"mldsa65\",", "");
    assert_ne!(stripped, text);
    let mut stripped = mldsa_store().with_file("cp/checkpoint", &stripped);
    assert_eq!(
        stdout(&mut stripped, &reading("dsa", SEED)),
        "S0010 store: checkpoint: the checkpoint's signature does not verify: it was changed, or another key signed it\n"
    );
}

#[test]
fn another_key_or_another_algorithm_cannot_open_it() {
    let mut other = mldsa_store();
    assert_eq!(
        stdout(&mut other, &reading("dsa", OTHER_SEED)),
        "S0010 store: checkpoint: the store belongs to another checkpoint key\n"
    );
    let mut ed = mldsa_store();
    assert_eq!(
        stdout(&mut ed, &reading("ed", SEED)),
        "S0010 store: checkpoint: the store belongs to another checkpoint key\n"
    );
}

#[test]
fn an_old_ed25519_checkpoint_still_verifies_and_moves_to_ml_dsa() {
    let mut host = ed_store();
    assert_eq!(stdout(&mut host, &reading("ed", SEED)), "a=1\n");
    let old = host.file("cp/checkpoint").expect("checkpoint").to_string();
    assert!(!old.contains("\"alg\""), "{old}");
    // An ML-DSA key does not read the Ed25519 store.
    let mut wrong = ed_store();
    assert_eq!(
        stdout(&mut wrong, &reading("dsa", SEED)),
        "S0010 store: checkpoint: the store belongs to another checkpoint key\n"
    );
    // replace_key moves it, with the old key.
    let replace = r#"    match ed(fs, "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60") {
        Some(old) => match dsa(fs, "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60") {
            Some(new) => {
                let r = store.replace_key(read, dir, key, codec, old, new)
                match r {
                    Ok(_) => io.println("replaced")?
                    Err(e) => {
                        let code = e.code()
                        let message = e.message()
                        io.println("{code} {message}")?
                    }
                }
            }
            None => io.println("no key")?
        }
        None => io.println("no key")?
    }"#;
    assert_eq!(stdout(&mut host, replace), "replaced\n");
    assert_eq!(stdout(&mut host, &reading("dsa", SEED)), "a=1\n");
    assert!(host
        .file("cp/checkpoint")
        .expect("checkpoint")
        .contains("\"alg\":\"mldsa65\""));
    // The old key's checkpoint is refused after the move.
    assert_eq!(
        stdout(&mut host, &reading("ed", SEED)),
        "S0010 store: checkpoint: the store belongs to another checkpoint key\n"
    );
}
