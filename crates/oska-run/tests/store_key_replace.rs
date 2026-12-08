// SPDX-License-Identifier: Apache-2.0
//! Replacing a store's checkpoint key on purpose (#1083, spec #1044, ADR
//! 0053): `store.replace_key` needs the old key, and `store.recover_key`
//! needs a `KeyRecovery` capability when the old key is lost. A stranger holds
//! neither and cannot move a store to a key of its own. After a replacement the
//! old key's checkpoint is refused, and a crash at any step leaves a store that
//! the same call finishes.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Tears};

const OLD: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const NEW: &str = "0707070707070707070707070707070707070707070707070707070707070707";
const STRANGER: &str = "0505050505050505050505050505050505050505050505050505050505050505";

/// `main` with the store on `/data`. `old`, `new` and `stranger` are
/// checkpoint capabilities for the three seeds, kept in `/cp`, `/cp2` and
/// `/cp3`; `lost` is the recovery capability for the old key and `bad_lost`
/// the one for the stranger's key, both reaching `/cp`.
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

fn signer(seed: String) -> Option<ed25519.SigningKey> {{
    let secret = Secret.new(Bytes.from_hex(seed).unwrap_or(Bytes.new()))
    ed25519.SigningKey.from_seed(secret)
}}

fn capability(fs: Fs, seed: String, at: String) -> Option<store.CheckpointCapability> {{
    let key = signer(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to(at), fs.write_only().restrict_to(at), key))
}}

fn recovery(fs: Fs, seed: String) -> Option<store.KeyRecovery> {{
    let key = signer(seed)?
    Some(store.KeyRecovery.new(fs.read_only().restrict_to("/cp"), key.public_key()))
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
    match capability(fs, "{OLD}", "/cp") {{
        Some(old) => match capability(fs, "{NEW}", "/cp2") {{
            Some(new) => match capability(fs, "{STRANGER}", "/cp3") {{
                Some(stranger) => match recovery(fs, "{OLD}") {{
                    Some(lost) => match recovery(fs, "{STRANGER}") {{
                        Some(bad_lost) => {{
{body}
                        }}
                        None => io.println("no key")?
                    }}
                    None => io.println("no key")?
                }}
                None => io.println("no key")?
            }}
            None => io.println("no key")?
        }}
        None => io.println("no key")?
    }}
    Ok(())
}}
"#
    )
}

/// Print what the `Result<(), StoreError>` of `call` is.
fn outcome(call: &str) -> String {
    format!(
        r#"    match {call} {{
        Ok(_) => io.println("replaced")?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn replace(old: &str, new: &str) -> String {
    outcome(&format!(
        "store.replace_key(read, dir, key, codec, {old}, {new})"
    ))
}

fn recover(lost: &str, new: &str) -> String {
    outcome(&format!(
        "store.recover_key(read, dir, key, codec, {lost}, {new})"
    ))
}

/// Read the store under the capability `cap`.
fn reading(cap: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, {cap}) {{
        Ok(rd) => {{
            show(io, rd, "a")?
            show(io, rd, "b")?
            show(io, rd, "c")?
            show(io, rd, "d")?
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

/// Open the store for writing under `cap` and add the record `d`.
fn writing(cap: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, {cap}, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("d", Item(name: "d", qty: 4))
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

const THREE: &str = r#"    let r = store.open(read, dir, key, codec, old, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("a", Item(name: "a", qty: 1))
        let _ = st.put("b", Item(name: "b", qty: 2))
        let _ = st.put("c", Item(name: "c", qty: 3))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => {
            let code = e.code()
            io.println(code)?
        }
    }"#;

const ALL: &str = "a=1\nb=2\nc=3\nd=-\n";
const OTHER_KEY: &str = "S0010 store: checkpoint: the store belongs to another checkpoint key\n";

fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("cp2")
        .with_dir("cp3")
}

fn store_of_three() -> FakeHost {
    let mut host = world();
    assert_eq!(stdout(&mut host, THREE), "done\n");
    host
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The interpreter alone, for the walk over crashes: the differential run
/// would build a native program for each of them.
fn interpreted(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

#[test]
fn the_old_key_replaces_the_key_and_the_new_key_then_owns_the_store() {
    let mut host = store_of_three();
    assert_eq!(stdout(&mut host, &replace("old", "new")), "replaced\n");
    assert_eq!(stdout(&mut host, &reading("new")), ALL);
    assert_eq!(stdout(&mut host, &writing("new")), "done\n");
    assert_eq!(stdout(&mut host, &reading("new")), "a=1\nb=2\nc=3\nd=4\n");
}

#[test]
fn after_the_change_the_old_keys_checkpoint_is_refused() {
    let mut host = store_of_three();
    assert_eq!(stdout(&mut host, &replace("old", "new")), "replaced\n");
    assert_eq!(stdout(&mut host, &reading("old")), OTHER_KEY);
    assert_eq!(stdout(&mut host, &writing("old")), OTHER_KEY);
}

/// `body` with `moved`, the new key's capability on the old checkpoint
/// directory `/cp`, in scope.
fn in_old_directory(body: &str) -> String {
    format!(
        "    match capability(fs, \"{NEW}\", \"/cp\") {{\n        Some(moved) => {{\n{body}\n        }}\n        None => io.println(\"no key\")?\n    }}"
    )
}

#[test]
fn a_replacement_in_the_same_checkpoint_directory_refuses_the_old_key_too() {
    let mut host = store_of_three();
    let body = in_old_directory(&replace("old", "moved"));
    assert_eq!(stdout(&mut host, &body), "replaced\n");
    assert_eq!(stdout(&mut host, &in_old_directory(&reading("moved"))), ALL);
    assert_eq!(stdout(&mut host, &reading("old")), OTHER_KEY);
}

#[test]
fn a_stranger_cannot_replace_the_key() {
    let mut host = store_of_three();
    let marker = host.file("data/protected").expect("marker").to_string();
    let log = host.file("data/log").expect("log").to_string();
    // Another key, in its own checkpoint directory, standing in as the old one.
    assert_eq!(
        stdout(&mut host, &replace("stranger", "stranger")),
        OTHER_KEY
    );
    // The stranger's recovery capability names a key the store does not.
    assert_eq!(
        stdout(&mut host, &recover("bad_lost", "stranger")),
        OTHER_KEY
    );
    // The stranger's key, with the real checkpoint directory in its hands.
    let forged = format!(
        "    match capability(fs, \"{STRANGER}\", \"/cp\") {{\n        Some(posing) => {{\n{}\n        }}\n        None => io.println(\"no key\")?\n    }}",
        replace("posing", "stranger")
    );
    assert_eq!(stdout(&mut host, &forged), OTHER_KEY);
    // Nothing moved: the marker and log are as they were, no new checkpoint
    // was written, and the owner still reads the store.
    assert_eq!(host.file("data/protected").expect("marker"), marker);
    assert_eq!(host.file("data/log").expect("log"), log);
    assert!(host.file("cp3/checkpoint").is_none());
    assert_eq!(stdout(&mut host, &reading("old")), ALL);
}

#[test]
fn a_store_that_was_rolled_back_is_not_replaced_even_with_the_old_key() {
    let host = store_of_three();
    let log = host.file("data/log").expect("log").to_string();
    let lines: Vec<&str> = log.lines().collect();
    let mut cut = world()
        .with_file("data/log", &format!("{}\n", lines[..1].join("\n")))
        .with_file(
            "data/protected",
            host.file("data/protected").expect("marker"),
        )
        .with_file("cp/checkpoint", host.file("cp/checkpoint").expect("cp"));
    let out = stdout(&mut cut, &replace("old", "new"));
    assert!(out.starts_with("S0010 "), "{out}");
    assert!(out.contains("the checkpoint is at 3"), "{out}");
    assert!(cut.file("cp2/checkpoint").is_none(), "nothing was signed");
    let out = stdout(&mut cut, &recover("lost", "new"));
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_lost_key_is_replaced_with_the_recovery_capability() {
    let mut host = store_of_three();
    assert_eq!(stdout(&mut host, &recover("lost", "new")), "replaced\n");
    assert_eq!(stdout(&mut host, &reading("new")), ALL);
    assert_eq!(stdout(&mut host, &reading("old")), OTHER_KEY);
}

#[test]
fn an_older_store_and_an_empty_directory_have_no_key_to_replace() {
    let full = store_of_three();
    let log = full.file("data/log").expect("log").to_string();
    let mut older = world().with_file("data/log", &log);
    let out = stdout(&mut older, &replace("old", "new"));
    assert_eq!(
        out,
        "S0010 store: checkpoint: the store has no checkpoint key to replace: it is an older store\n"
    );
    let mut empty = world();
    let out = stdout(&mut empty, &replace("old", "new"));
    assert_eq!(
        out,
        "S0010 store: checkpoint: there is no store to replace the key of\n"
    );
}

#[test]
fn a_crash_at_each_step_of_a_replacement_leaves_a_store_that_the_same_call_finishes() {
    let mut host = CrashHost::new(store_of_three());
    let out = run(
        &program(&replace("old", "new")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "replaced\n", "{out:#?}");
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        // Whether the crash came before or after the marker moved, the same
        // call finishes the replacement.
        let finished = interpreted(&mut fs, &replace("old", "new"));
        assert_eq!(
            finished,
            "replaced\n",
            "after {}: {finished}",
            crash.describe()
        );
        let read = interpreted(&mut fs, &reading("new"));
        assert_eq!(read, ALL, "after {}: {read}", crash.describe());
        let refused = interpreted(&mut fs, &reading("old"));
        assert_eq!(refused, OTHER_KEY, "after {}: {refused}", crash.describe());
    });
    assert!(crashes > 3, "{crashes}");
}

/// A copy of the store of three with the files named in `drop` left out.
fn without(host: &FakeHost, drop: &[&str]) -> FakeHost {
    let mut out = world();
    for name in ["data/log", "data/protected", "cp/checkpoint"] {
        if !drop.contains(&name) {
            out = out.with_file(name, host.file(name).expect(name));
        }
    }
    out
}

#[test]
fn deleting_the_marker_makes_the_store_open_unprotected_and_describe_says_so() {
    let host = store_of_three();
    let mut bare = without(&host, &["data/protected"]);
    let describe = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(e.code())?
    }"#;
    let text = stdout(&mut bare, describe);
    assert!(text.contains(r#""rollback_protection":false"#), "{text}");
    let plain = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            show(io, rd, "a")?
            show(io, rd, "c")?
        }
        Err(e) => io.println(e.code())?
    }"#;
    assert_eq!(stdout(&mut bare, plain), "a=1\nc=3\n");
    let opened = r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {
        s.len()
    })
    match r {
        Ok(n) => io.println("{n}")?
        Err(e) => io.println(e.code())?
    }"#;
    assert_eq!(stdout(&mut bare, opened), "3\n");
    // A program that must not accept this opens with the marker required.
    let out = stdout(&mut bare, &reading("old"));
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_store_whose_checkpoint_file_is_missing_is_not_replaced_or_recovered() {
    let host = store_of_three();
    let mut missing = without(&host, &["cp/checkpoint"]);
    let out = stdout(&mut missing, &replace("old", "new"));
    assert!(out.starts_with("S0010 "), "{out}");
    let out = stdout(&mut missing, &recover("lost", "new"));
    assert!(out.starts_with("S0010 "), "{out}");
    assert!(
        missing.file("cp2/checkpoint").is_none(),
        "nothing was signed"
    );
}
