// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s checkpoint signed with ML-DSA (tickets #1373 and #1372, ADR
//! 0053 amendment): `CheckpointCapability.new_mldsa` (65) and `new_mldsa87`
//! sign each checkpoint, a tampered checkpoint is refused with `S0010`, an
//! Ed25519 store and an ML-DSA-65 store still verify, and `replace_key` moves
//! a store to ML-DSA. ML-DSA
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

/// `main` with `io`, `read` and `dir` on `/data`, and each kind of checkpoint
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

fn dsa87(fs: Fs, seed: String) -> Option<store.CheckpointCapability> {{
    let bytes = Bytes.from_hex(seed).unwrap_or(Bytes.new())
    let array: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(bytes)
    match array {{
        Ok(a) => match mldsa.keygen_87(a) {{
            Ok(pair) => Some(store.CheckpointCapability.new_mldsa87(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), pair))
            Err(_) => None
        }}
        Err(_) => None
    }}
}}

fn lost87(fs: Fs, seed: String) -> Option<store.KeyRecovery> {{
    let bytes = Bytes.from_hex(seed).unwrap_or(Bytes.new())
    let array: Result<Array<U8, 32>, ArrayLengthError> = Array.from_bytes(bytes)
    match array {{
        Ok(a) => match mldsa.keygen_87(a) {{
            Ok(pair) => Some(store.KeyRecovery.new_mldsa87(fs.read_only().restrict_to("/cp"), pair.public_key))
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

/// A body that opens with the capability `make` (`ed`, `dsa` or `dsa87`) of `seed`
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

/// A body that moves a store: `call` is `replace_key` with the capability
/// `old(fs, ..)` of `SEED`, or `recover_key` with it as the recovery
/// capability, to the capability `new` of `new_seed`.
fn moving(call: &str, old: &str, new: &str, new_seed: &str) -> String {
    format!(
        r#"    match {old}(fs, "{SEED}") {{
        Some(old) => match {new}(fs, "{new_seed}") {{
            Some(new) => {{
                let r = store.{call}(read, dir, key, codec, old, new)
                match r {{
                    Ok(_) => io.println("moved")?
                    Err(e) => {{
                        let code = e.code()
                        let message = e.message()
                        io.println("{{code}} {{message}}")?
                    }}
                }}
            }}
            None => io.println("no key")?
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

/// A store with the record `a`, signed with ML-DSA-87: made once.
fn mldsa87_store() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        assert_eq!(
            stdout(&mut host, &writing("dsa87", SEED, &put("a", 1))),
            "done\n"
        );
        files_of(&host)
    }))
}

const OTHER_KEY: &str = "S0010 store: checkpoint: the store belongs to another checkpoint key\n";
const BAD_SIGNATURE: &str = "S0010 store: checkpoint: the checkpoint's signature does not verify: it was changed, or another key signed it\n";

#[test]
fn an_ml_dsa_87_checkpoint_verifies_and_names_its_algorithm() {
    let mut host = mldsa87_store();
    assert_eq!(stdout(&mut host, &reading("dsa87", SEED)), "a=1\n");
    let checkpoint = host.file("cp/checkpoint").expect("checkpoint").to_string();
    assert!(checkpoint.contains("\"alg\":\"mldsa87\""), "{checkpoint}");
    // 4627 signature bytes, as hex.
    let at = checkpoint.find("\"sig\":\"").expect("sig") + 7;
    let end = checkpoint[at..].find('"').expect("end");
    assert_eq!(end, 4627 * 2);
    let marker = host.file("data/protected").expect("marker");
    assert!(
        marker.starts_with("oska.store.protected.v2 mldsa87 "),
        "{marker}"
    );
    for file in ["cp/checkpoint", "data/protected", "data/log"] {
        assert!(!host.file(file).expect("a file").contains(SEED), "{file}");
    }
}

#[test]
fn a_tampered_ml_dsa_87_checkpoint_is_refused() {
    let host = mldsa87_store();
    let text = host.file("cp/checkpoint").expect("checkpoint").to_string();
    let at = text.find("\"sig\":\"").expect("sig") + 7;
    let flipped = format!(
        "{}{}{}",
        &text[..at],
        if &text[at..=at] == "0" { "1" } else { "0" },
        &text[at + 1..]
    );
    let mut flipped = host.with_file("cp/checkpoint", &flipped);
    assert_eq!(stdout(&mut flipped, &reading("dsa87", SEED)), BAD_SIGNATURE);
    // Neither taking the algorithm out nor naming another one changes what
    // the signature has to be.
    for alg in ["", "\"alg\":\"mldsa65\","] {
        let renamed = text.replace("\"alg\":\"mldsa87\",", alg);
        assert_ne!(renamed, text);
        let mut renamed = mldsa87_store().with_file("cp/checkpoint", &renamed);
        assert_eq!(
            stdout(&mut renamed, &reading("dsa87", SEED)),
            BAD_SIGNATURE,
            "{alg}"
        );
    }
}

#[test]
fn ml_dsa_65_and_87_keys_do_not_open_each_others_stores() {
    assert_eq!(
        stdout(&mut mldsa87_store(), &reading("dsa87", OTHER_SEED)),
        OTHER_KEY
    );
    assert_eq!(
        stdout(&mut mldsa87_store(), &reading("dsa", SEED)),
        OTHER_KEY
    );
    assert_eq!(
        stdout(&mut mldsa_store(), &reading("dsa87", SEED)),
        OTHER_KEY
    );
}

#[test]
fn an_ml_dsa_65_store_moves_to_87() {
    let mut host = mldsa_store();
    let body = moving("replace_key", "dsa", "dsa87", SEED);
    assert_eq!(stdout(&mut host, &body), "moved\n");
    assert_eq!(stdout(&mut host, &reading("dsa87", SEED)), "a=1\n");
    assert_eq!(stdout(&mut host, &reading("dsa", SEED)), OTHER_KEY);
}

#[test]
fn a_lost_ml_dsa_87_key_is_recovered_with_its_public_half() {
    let mut host = mldsa87_store();
    let body = moving("recover_key", "lost87", "dsa87", OTHER_SEED);
    assert_eq!(stdout(&mut host, &body), "moved\n");
    assert_eq!(stdout(&mut host, &reading("dsa87", OTHER_SEED)), "a=1\n");
    assert_eq!(stdout(&mut host, &reading("dsa87", SEED)), OTHER_KEY);
}
