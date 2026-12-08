// SPDX-License-Identifier: Apache-2.0
//! Older stores and `store.upgrade` (#1079, spec #1044, ADR 0053): a store
//! made before checkpoints opens without a capability and `describe` says
//! rollback protection is off; `store.upgrade` signs a checkpoint over it,
//! after which a cut log is refused; a protected store opened without its
//! capability is an error and never a downgrade; an upgrade does not sign
//! over a store that a deleted marker made look older.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::HashSet;
use std::sync::OnceLock;

const SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";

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
/// build of each distinct program is slower still, so only the upgrade in
/// `an_upgrade_turns_protection_on_and_the_same_store_then_refuses_a_cut_log`
/// also builds natively.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(SEED, body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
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

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println(code)?
        }
    }"#;

const UPGRADE: &str = r#"    match store.upgrade(read, dir, key, codec, cp) {
        Ok(_) => io.println("upgraded")?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

const OLD_WRITE: &str = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("d", Item(name: "d", qty: 4))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => {
            let code = e.code()
            let message = e.message()
            io.println("{code} {message}")?
        }
    }"#;

/// The store of three records with a checkpoint, signed once for the whole
/// test file: each test copies its files into a world of its own.
fn three_records() -> FakeHost {
    static FILES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    FILES
        .get_or_init(|| {
            let mut host = world();
            let ops = format!("{}{}{}", put("a", 1), put("b", 2), put("c", 3));
            assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
            ["data/log", "data/protected", "cp/checkpoint"]
                .map(|name| (name, host.file(name).expect(name).to_string()))
                .to_vec()
        })
        .iter()
        .fold(world(), |host, (name, text)| host.with_file(name, text))
}

/// The store of `host` as one made before checkpoints is: its log, with no
/// marker and no checkpoint.
fn older(host: &FakeHost) -> FakeHost {
    let log = host.file("data/log").expect("the log").to_string();
    world().with_file("data/log", &log)
}

fn log_lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .expect("the log")
        .lines()
        .map(str::to_string)
        .collect()
}

const OFF: &str = "{\"format\":2,\"sequence\":3,\"records\":3,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":false,\"retention\":\"current\",\"held\":0}\n";
const ON: &str = "{\"format\":2,\"sequence\":3,\"records\":3,\"snapshot\":0,\"mode\":\"sealed\",\"rollback_protection\":true,\"retention\":\"current\",\"held\":0}\n";

#[test]
fn an_older_store_opens_without_a_capability_and_says_rollback_protection_is_off() {
    let full = three_records();
    let mut old = older(&full);
    assert_eq!(stdout(&mut old, DESCRIBE), OFF);
    assert_eq!(stdout(&mut old, OLD_WRITE), "done\n");
    assert_eq!(stdout(&mut old, READ_OLD), "a=1\nb=2\nc=3\n");
}

const READ_OLD: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            show(io, rd, "a")?
            show(io, rd, "b")?
            show(io, rd, "c")?
        }
        Err(e) => {
            let code = e.code()
            io.println(code)?
        }
    }"#;

#[test]
fn an_upgrade_turns_protection_on_and_the_same_store_then_refuses_a_cut_log() {
    let full = three_records();
    let mut old = older(&full);
    assert_eq!(stdout_differential(&mut old, UPGRADE), "upgraded\n");
    assert_eq!(stdout(&mut old, DESCRIBE), ON);
    assert_eq!(stdout(&mut old, READ_PROTECTED), "a=1\nb=2\nc=3\n");
    assert_eq!(stdout(&mut old, &writing(&put("d", 4))), "done\n");
    // Cut the log back to record 2, as an attacker with the directory can.
    let log = log_lines(&old);
    let mut cut = old.with_file("data/log", &format!("{}\n", log[..2].join("\n")));
    let out = stdout(&mut cut, READ_PROTECTED);
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_store_is_upgraded_once_and_an_empty_directory_has_nothing_to_upgrade() {
    let full = three_records();
    let mut again = full;
    let out = stdout(&mut again, UPGRADE);
    assert_eq!(
        out,
        "S0010 store: checkpoint: the store already has a checkpoint\n"
    );
    let mut empty = world();
    let out = stdout(&mut empty, UPGRADE);
    assert_eq!(
        out,
        "S0010 store: checkpoint: there is no store to upgrade\n"
    );
}

#[test]
fn a_protected_store_opened_without_the_capability_is_an_error_not_a_downgrade() {
    let mut host = three_records();
    let out = stdout(&mut host, OLD_WRITE);
    assert_eq!(
        out,
        "S0010 store: checkpoint: the store is protected: open it with its checkpoint capability\n"
    );
    let out = stdout(&mut host, READ_OLD);
    assert_eq!(out, "S0010\n");
    // Nothing was written.
    assert_eq!(log_lines(&host).len(), 3);
}

#[test]
fn an_upgrade_does_not_sign_over_a_store_that_a_deleted_marker_made_look_older() {
    let host = three_records();
    // The attacker cuts the log to record 1 and deletes the marker, so that
    // the store looks like an older one. The checkpoint is still at 3.
    let log = log_lines(&host);
    let mut cut = world()
        .with_file("data/log", &format!("{}\n", log[..1].join("\n")))
        .with_file(
            "cp/checkpoint",
            host.file("cp/checkpoint").expect("checkpoint"),
        );
    let out = stdout(&mut cut, UPGRADE);
    assert!(out.starts_with("S0010 "), "{out}");
    assert!(out.contains("the checkpoint is at 3"), "{out}");
    assert!(
        cut.file("data/protected").is_none(),
        "no marker was written"
    );
}

#[test]
fn a_crash_at_each_step_of_an_upgrade_leaves_a_store_that_upgrades_or_is_protected() {
    let full = three_records();
    let mut host = CrashHost::new(older(&full));
    let out = run(
        &program(SEED, UPGRADE),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "upgraded\n", "{out:#?}");
    let mut seen = HashSet::new();
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // Crash points that leave the same files are one case.
        if !seen.insert(["data", "cp"].map(|dir| fs.files_under(dir))) {
            return;
        }
        // A crash before the marker leaves an older store that upgrades; after
        // it the store is protected and reads under its checkpoint. One
        // program does both.
        let (body, expected) = if fs.file("data/protected").is_none() {
            (
                format!("{UPGRADE}\n{READ_PROTECTED}"),
                "upgraded\na=1\nb=2\nc=3\n",
            )
        } else {
            (READ_PROTECTED.to_string(), "a=1\nb=2\nc=3\n")
        };
        let out = stdout(&mut fs, &body);
        assert_eq!(out, expected, "after {}: {out}", crash.describe());
    });
    assert!(crashes > 3, "{crashes}");
}
