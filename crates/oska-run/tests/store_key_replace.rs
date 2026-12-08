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
use std::collections::HashSet;
use std::sync::OnceLock;

const OLD: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
const NEW: &str = "0707070707070707070707070707070707070707070707070707070707070707";
const STRANGER: &str = "0505050505050505050505050505050505050505050505050505050505050505";

/// `main` with the store on `/data`. `old`, `new` and `stranger` are
/// checkpoint capabilities for the three seeds, kept in `/cp`, `/cp2` and
/// `/cp3`; `lost` is the recovery capability for the old key and `bad_lost`
/// the one for the stranger's key, both reaching `/cp`. Only the ones in
/// `caps` are made: each costs a key derivation in the interpreter.
fn program(caps: &[&str], body: &str) -> String {
    let mut opened = String::new();
    let mut closed = String::new();
    for (depth, cap) in caps.iter().enumerate() {
        let pad = "    ".repeat(depth + 1);
        let make = match *cap {
            "old" => Some(format!("capability(fs, \"{OLD}\", \"/cp\")")),
            "new" => Some(format!("capability(fs, \"{NEW}\", \"/cp2\")")),
            "stranger" => Some(format!("capability(fs, \"{STRANGER}\", \"/cp3\")")),
            "lost" => Some(format!("recovery(fs, \"{OLD}\")")),
            "bad_lost" => Some(format!("recovery(fs, \"{STRANGER}\")")),
            "moved" => Some(format!("capability(fs, \"{NEW}\", \"/cp\")")),
            "posing" => Some(format!("capability(fs, \"{STRANGER}\", \"/cp\")")),
            _ => None,
        }
        .expect("a known capability");
        opened.push_str(&format!(
            "{pad}match {make} {{\n{pad}    Some({cap}) => {{\n"
        ));
        closed =
            format!("{pad}    }}\n{pad}    None => io.println(\"no key\")?\n{pad}}}\n{closed}");
    }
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
{opened}{body}
{closed}    Ok(())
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
        r#"    let r_{cap} = store.open(read, dir, key, codec, {cap}, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("d", Item(name: "d", qty: 4))
        "done"
    }})
    match r_{cap} {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

/// Open the store under `old` and write three records, one put each.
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

/// The files of the store of three records under the old key, signed once
/// for the whole test file: each test copies them into a world of its own.
fn base_files() -> &'static [(&'static str, String)] {
    static BASE: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    BASE.get_or_init(|| {
        let mut host = world();
        let out = run(
            &program(&["old"], THREE),
            &mut host,
            &["prog.osk".to_string()],
        );
        assert_eq!(out.stdout, "done\n", "{out:#?}");
        ["data/log", "data/protected", "cp/checkpoint"]
            .map(|name| (name, host.file(name).expect(name).to_string()))
            .to_vec()
    })
}

fn store_of_three() -> FakeHost {
    base_files()
        .iter()
        .fold(world(), |host, (name, text)| host.with_file(name, text))
}

/// The store, run with the capabilities `caps` on the interpreter and the
/// native build, which must agree.
fn stdout(host: &mut FakeHost, caps: &[&str], body: &str) -> String {
    let out = run_differential(host, &program(caps, body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The interpreter alone: Ed25519 is slow there, and a native build of each
/// distinct program is slower still, so only the first test below does both.
fn interpreted(host: &mut FakeHost, caps: &[&str], body: &str) -> String {
    let out = run(&program(caps, body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

#[test]
fn the_old_key_replaces_the_key_the_new_key_owns_the_store_and_the_old_key_is_refused() {
    let mut host = store_of_three();
    let body = [
        replace("old", "new"),
        // After the change the old key's checkpoint is refused, to read and to write.
        reading("old"),
        writing("old"),
        reading("new"),
        writing("new"),
        reading("new"),
    ]
    .join("\n");
    let expected = format!("replaced\n{OTHER_KEY}{OTHER_KEY}{ALL}done\na=1\nb=2\nc=3\nd=4\n");
    assert_eq!(stdout(&mut host, &["old", "new"], &body), expected);
}

#[test]
fn a_replacement_in_the_same_checkpoint_directory_refuses_the_old_key_too() {
    let mut host = store_of_three();
    let body = [replace("old", "moved"), reading("moved"), reading("old")].join("\n");
    let expected = format!("replaced\n{ALL}{OTHER_KEY}");
    assert_eq!(interpreted(&mut host, &["old", "moved"], &body), expected);
}

#[test]
fn a_stranger_cannot_replace_the_key() {
    let mut host = store_of_three();
    let marker = host.file("data/protected").expect("marker").to_string();
    let log = host.file("data/log").expect("log").to_string();
    let body = [
        // Another key, in its own checkpoint directory, standing in as the old one.
        replace("stranger", "stranger"),
        // The stranger's recovery capability names a key the store does not.
        recover("bad_lost", "stranger"),
        // The stranger's key, with the real checkpoint directory in its hands.
        replace("posing", "stranger"),
        // The owner still reads the store.
        reading("old"),
    ]
    .join("\n");
    let caps = ["old", "stranger", "bad_lost", "posing"];
    let expected = format!("{OTHER_KEY}{OTHER_KEY}{OTHER_KEY}{ALL}");
    assert_eq!(interpreted(&mut host, &caps, &body), expected);
    // Nothing moved: the marker and log are as they were and no new
    // checkpoint was written.
    assert_eq!(host.file("data/protected").expect("marker"), marker);
    assert_eq!(host.file("data/log").expect("log"), log);
    assert!(host.file("cp3/checkpoint").is_none());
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
    let body = [replace("old", "new"), recover("lost", "new")].join("\n");
    let out = interpreted(&mut cut, &["old", "new", "lost"], &body);
    let outs: Vec<&str> = out.lines().collect();
    assert_eq!(outs.len(), 2, "{out}");
    for line in outs {
        assert!(line.starts_with("S0010 "), "{line}");
        assert!(line.contains("the checkpoint is at 3"), "{line}");
    }
    assert!(cut.file("cp2/checkpoint").is_none(), "nothing was signed");
}

#[test]
fn a_lost_key_is_replaced_with_the_recovery_capability() {
    let mut host = store_of_three();
    let body = [recover("lost", "new"), reading("new"), reading("old")].join("\n");
    let expected = format!("replaced\n{ALL}{OTHER_KEY}");
    assert_eq!(
        interpreted(&mut host, &["lost", "new", "old"], &body),
        expected
    );
}

#[test]
fn an_older_store_and_an_empty_directory_have_no_key_to_replace() {
    let log = store_of_three().file("data/log").expect("log").to_string();
    let mut older = world().with_file("data/log", &log);
    let out = interpreted(&mut older, &["old", "new"], &replace("old", "new"));
    assert_eq!(
        out,
        "S0010 store: checkpoint: the store has no checkpoint key to replace: it is an older store\n"
    );
    let mut empty = world();
    let out = interpreted(&mut empty, &["old", "new"], &replace("old", "new"));
    assert_eq!(
        out,
        "S0010 store: checkpoint: there is no store to replace the key of\n"
    );
}

#[test]
fn a_crash_at_each_step_of_a_replacement_leaves_a_store_that_the_same_call_finishes() {
    let caps = ["old", "new"];
    let mut host = CrashHost::new(store_of_three());
    let out = run(
        &program(&caps, &replace("old", "new")),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "replaced\n", "{out:#?}");
    // Whether the crash came before or after the marker moved, the same call
    // finishes the replacement; then the new key reads the store and the old
    // one is refused. Crash points that leave the same files are one case.
    let body = [replace("old", "new"), reading("new"), reading("old")].join("\n");
    let expected = format!("replaced\n{ALL}{OTHER_KEY}");
    let mut seen = HashSet::new();
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        let state = ["data", "cp", "cp2"].map(|dir| fs.files_under(dir));
        if !seen.insert(state) {
            return;
        }
        let out = interpreted(&mut fs, &caps, &body);
        assert_eq!(out, expected, "after {}", crash.describe());
    });
    assert!(crashes > 3, "{crashes}");
    assert!(seen.len() >= 4, "{}", seen.len());
}
