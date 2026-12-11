// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s checkpoint (#1078, spec #1044, ADR 0053): a signed
//! checkpoint kept by a checkpoint capability in a directory of its own, so
//! a log cut at a record boundary, an older copy of the store directory, a
//! deleted, older or changed checkpoint, and a store opened without the
//! capability are each refused with `S0010` on open. The programs are Oska
//! programs; each also runs natively on Linux and must print the same
//! (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::sync::OnceLock;

const SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const OTHER_SEED: &str = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";

/// `main` with `io`, `read` and `dir` on `/data`, the checkpoint capability
/// `cp` on `/cp`, signed with the key of `seed`; `body` runs inside it.
///
/// The capability costs an Ed25519 key derivation in the interpreter each
/// time a program runs, so a body that does not use `cp` runs without it.
fn program(seed: &str, body: &str) -> String {
    let main_body = if body.contains(", cp") {
        format!(
            r#"    match capability(fs, "{seed}") {{
        Some(cp) => {{
{body}
        }}
        None => io.println("no key")?
    }}"#
        )
    } else {
        body.to_string()
    };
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

fn capability(fs: Fs, seed: String) -> Option<store.CheckpointCapability> {{
    let secret = Secret.new(Bytes.from_hex(seed).unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(secret)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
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
{main_body}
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

fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
{RESULT}"#
    )
}

const READ_PROTECTED: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            show(io, rd, "a")?
            show(io, rd, "b")?
            show(io, rd, "c")?
        }
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// The program on the interpreter alone: Ed25519 is slow there, and a native
/// build of each distinct program is slower still, so only
/// `a_store_made_with_the_capability_reopens_and_reads` also builds natively.
fn stdout_with(seed: &str, host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(seed, body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    stdout_with(SEED, host, body)
}

/// The same on the interpreter and the native build, which must agree.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(SEED, body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// A copy of `host` without the files in `skip`.
fn rebuilt(host: &FakeHost, skip: &[&str]) -> FakeHost {
    let mut out = world();
    for name in [
        "data/log",
        "data/protected",
        "data/snapshot",
        "cp/checkpoint",
    ] {
        if skip.contains(&name) {
            continue;
        }
        if let Some(text) = host.file(name) {
            out = out.with_file(name, text);
        }
    }
    out
}

/// A world holding these files.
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

/// The store of three records, `a` to `c`, signed once for the whole test
/// file: each test copies its files into a world of its own.
fn three_records() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!("{}{}{}", put("a", 1), put("b", 2), put("c", 3));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        files_of(&host)
    }))
}

/// The store of one record, `a`: its log, marker and checkpoint (at 1), the
/// earlier state of `three_records`.
fn one_record() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        assert_eq!(stdout(&mut host, &writing(&put("a", 1))), "done\n");
        files_of(&host)
    }))
}

fn log_lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .expect("the log")
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_store_made_with_the_capability_reopens_and_reads() {
    let mut host = three_records();
    assert_eq!(
        stdout_differential(&mut host, READ_PROTECTED),
        "a=1\nb=2\nc=3\n"
    );
    assert_eq!(stdout(&mut host, &writing(&put("d", 4))), "done\n");
    assert!(host.file("cp/checkpoint").is_some());
    assert!(host.file("data/protected").is_some());
    // The signing key and the seed are in neither directory.
    for file in ["cp/checkpoint", "data/protected", "data/log"] {
        let text = host.file(file).expect("a file");
        assert!(!text.contains(SEED), "{file}");
    }
}

#[test]
fn a_log_cut_at_a_record_boundary_is_refused() {
    let host = three_records();
    let log = log_lines(&host);
    let mut cut = host.with_file("data/log", &format!("{}\n", log[..1].join("\n")));
    let expected = "S0010 store: checkpoint: the store has 1 records and the checkpoint is at 3: the log was cut short, or an older copy of the directory was put back\n";
    assert_eq!(stdout(&mut cut, READ_PROTECTED), expected);
    assert_eq!(stdout(&mut cut, &writing(&put("d", 4))), expected);
    // Nothing was written: the cut log is as it was left.
    assert_eq!(log_lines(&cut).len(), 1);
}

#[test]
fn a_restored_older_copy_of_the_directory_is_refused() {
    let old = one_record();
    let old_log = old.file("data/log").expect("log").to_string();
    let old_marker = old.file("data/protected").expect("marker").to_string();
    let mut restored = three_records()
        .with_file("data/log", &old_log)
        .with_file("data/protected", &old_marker);
    assert_eq!(
        stdout(&mut restored, READ_PROTECTED),
        "S0010 store: checkpoint: the store has 1 records and the checkpoint is at 3: the log was cut short, or an older copy of the directory was put back\n"
    );
}

#[test]
fn a_store_that_differs_at_the_checkpoints_sequence_is_refused() {
    let host = three_records();
    // A second store, written under the same key and capability, has other
    // records at sequence 3.
    let mut other = world();
    let ops = format!("{}{}{}", put("a", 1), put("b", 2), put("c", 9));
    assert_eq!(stdout(&mut other, &writing(&ops)), "done\n");
    let swapped = other.file("data/log").expect("log").to_string();
    let mut forked = host.with_file("data/log", &swapped);
    assert_eq!(
        stdout(&mut forked, READ_PROTECTED),
        "S0010 store: checkpoint: the record at 3 is not the one the checkpoint signed: the store is not the one that was checkpointed\n"
    );
}

#[test]
fn a_deleted_checkpoint_is_refused() {
    let host = three_records();
    let mut host = rebuilt(&host, &["cp/checkpoint"]);
    assert_eq!(
        stdout(&mut host, READ_PROTECTED),
        "S0010 store: checkpoint: the checkpoint is missing\n"
    );
    assert_eq!(
        stdout(&mut host, &writing(&put("d", 4))),
        "S0010 store: checkpoint: the checkpoint is missing\n"
    );
}

#[test]
fn a_checkpoint_replaced_by_an_older_valid_one_is_refused() {
    let old = one_record();
    let old = old.file("cp/checkpoint").expect("checkpoint");
    let mut replaced = three_records().with_file("cp/checkpoint", old);
    assert_eq!(
        stdout(&mut replaced, READ_PROTECTED),
        "S0010 store: checkpoint: the checkpoint is at 1 but the store has 3 records: a commit leaves it at most one record behind, so this checkpoint is older than the store allows\n"
    );
}

#[test]
fn a_bit_flip_in_the_checkpoint_is_refused() {
    let host = three_records();
    let text = host.file("cp/checkpoint").expect("checkpoint").to_string();
    let at = text.find("\"sig\":\"").expect("sig") + 7;
    let flipped = format!(
        "{}{}{}",
        &text[..at],
        if &text[at..=at] == "0" { "1" } else { "0" },
        &text[at + 1..]
    );
    let mut host = host.with_file("cp/checkpoint", &flipped);
    assert_eq!(
        stdout(&mut host, READ_PROTECTED),
        "S0010 store: checkpoint: the checkpoint's signature does not verify: it was changed, or another key signed it\n"
    );
    let junk = host.with_file("cp/checkpoint", "not json\n");
    let mut junk = junk;
    assert_eq!(
        stdout(&mut junk, READ_PROTECTED),
        "S0010 store: checkpoint: the checkpoint is not readable\n"
    );
}

#[test]
fn another_key_cannot_open_or_replace_the_checkpoint() {
    let mut host = three_records();
    assert_eq!(
        stdout_with(OTHER_SEED, &mut host, READ_PROTECTED),
        "S0010 store: checkpoint: the store belongs to another checkpoint key\n"
    );
}

#[test]
fn a_protected_store_opened_without_the_capability_is_refused() {
    let mut host = three_records();
    let without = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| 1)
    match r {
        Ok(_) => io.println("opened")?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }
    match store.read(read, key, codec) {
        Ok(_) => io.println("read")?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;
    assert_eq!(
        stdout(&mut host, without),
        "S0010 store: checkpoint: the store is protected: open it with its checkpoint capability\n\
         S0010 store: checkpoint: the store is protected: read it with its checkpoint capability\n"
    );
}

#[test]
fn a_new_store_cannot_be_made_without_the_capability() {
    let mut host = world();
    let without = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| 1)
    match r {
        Ok(_) => io.println("opened")?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;
    assert_eq!(
        stdout(&mut host, without),
        "S0010 store: checkpoint: a new store needs a checkpoint capability: use open\n"
    );
    assert!(host.file("data/log").is_none());
}

#[test]
fn a_store_deleted_whole_cannot_clear_its_checkpoint() {
    let host = three_records();
    let mut gone = rebuilt(&host, &["data/log", "data/protected"]);
    assert_eq!(
        stdout(&mut gone, &writing(&put("x", 1))),
        "S0010 store: checkpoint: a checkpoint is there but the store is not: it was deleted, or the checkpoint is another store's\n"
    );
}

#[test]
fn describe_says_rollback_protection_is_on() {
    let mut host = three_records();
    let body = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(
        stdout(&mut host, body),
        "{\"format\":2,\"sequence\":3,\"records\":3,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":true,\"retention\":\"current\",\"held\":0}\n"
    );
}

/// A checkpoint capability built from attenuated directories keeps to them
/// (#1080): the checkpoint is written under `/cp/inner`, never beside it,
/// and a directory capability attenuated to `/cp/inner` cannot name `/cp`
/// through `..`, so the holder cannot reach the store's other checkpoints.
#[test]
fn a_narrowed_checkpoint_capability_cannot_widen() {
    let mut host = world().with_dir("cp/inner");
    let narrowed = program(SEED, &writing(&put("a", 1)))
        .replace("restrict_to(\"/cp\")", "restrict_to(\"/cp/inner\")");
    let out = run(&narrowed, &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    assert!(host.file("cp/inner/checkpoint").is_some());
    assert!(host.file("cp/checkpoint").is_none(), "nothing beside it");
    // The narrowed directory capability cannot name its parent.
    let widen = r#"use std.json
fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {
    let inner = fs.write_only().restrict_to("/cp/inner")
    match inner.write(Path.new("../checkpoint"), "x") {
        Ok(_) => io.println("wrote")?
        Err(_) => io.println("refused")?
    }
    Ok(())
}
"#;
    let out = common::run_differential(&mut host, widen, &[]);
    assert_eq!(out.stdout, "refused\n", "{out:#?}");
    assert!(host.file("cp/checkpoint").is_none());
}
