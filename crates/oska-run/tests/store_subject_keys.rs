// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s subject keys (spec #1073, ticket #1121, ADR 0056, ADR 0057):
//! in a sealed store a record may name a subject, and its value is sealed
//! under a random key of that subject's own. The keys sit in `keyring.osk`
//! beside the log, wrapped under a key that the erasure capability holds in a
//! directory of its own, outside the store's. Destroying a subject's key (`erase`) makes its records unreadable in
//! the store and in a backup of it.
//!
//! The attack tests are the point of the file: an attacker with the store key
//! and a backup copy of the keyring reads nothing of an erased subject, and
//! the wrapping key and the subject keys never reach the store's directory or
//! a printed line. Each program runs on the interpreter and natively
//! (`common/mod.rs`) and must print the same. The printed errors are the
//! golden file `tests/golden/store_subject_keys.txt`; regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_subject_keys`.
//!
//! The key property is that removing a protection makes its test fail. Each
//! was checked by hand: break it in `crates/oska-check/src/std/store.osk`, run
//! `cargo test -p oska-run --test store_subject_keys`, see the named test
//! fail, restore.
//!
//! | Protection in `store.osk` | Mutation | Tests that failed (observed) |
//! | --- | --- | --- |
//! | store bound into the wrapping key, its authenticated data and the salt lookup | the store removed from all three | `an_entry_moved_to_another_subject_or_store_does_not_unwrap`, `a_keyring_that_does_not_read_...` |
//! | subject bound into the same three | the subject removed from all three | `an_entry_moved_...`, `an_erased_subject_is_unreadable_...`, `a_snapshot_keeps_...`, `a_subjects_records_open_...` |
//! | the authenticated data of the wrapped key alone | store and subject removed from `wrap_aad` only | none: the derived wrapping key and the salt lookup bind the same fields, so the data is defence in depth that no test sees alone |
//! | erasure drops the capability's salt | `erase` keeps the salt | `an_erased_subject_is_unreadable_with_the_store_key_and_a_backup_of_the_keyring` |
//! | erasure removes the wrapped key | the entry keeps `wrapped` | the same test (the keyring file still holds it) |
//! | a snapshot drops an erased subject's records | the snapshot keeps them | `a_snapshot_keeps_a_subjects_value_sealed_and_an_erased_subject_stays_gone` |
//! | a subject is locked without the capability | `get_subject` of a locked record gives `Ok(None)` | `a_subjects_records_open_with_the_capability_and_fail_without_it` and several more |
//! | the wrapping key is held apart | `erasure.state` written to the store's directory | `the_wrapping_key_and_the_subject_keys_never_reach_the_store_directory_or_a_printed_line` and several more |
//! | the capability's file is private | written with `write`, not `write_private_bytes` | `the_capability_state_is_private_and_a_state_others_can_read_is_never_filled` |
//! | a subject is named once in a keyring | the duplicate check removed | `a_keyring_or_capability_state_that_names_a_subject_twice_is_refused` |
//! | no subject record over plain versions | the refusal removed | `a_subject_record_is_refused_over_a_key_with_plain_versions_and_history_shows_no_subject_value` |
//!
//! The capability's lock was not mutated mechanically (the language cannot
//! drop one `with_lock` without a rewrite). Its test holds the directory's lock
//! from outside and needs `L0001`, which a store that takes no lock would not
//! give.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted};
use oska_run::{run, FakeHost, FakeWorld, FAKE_SEED};
use std::path::Path;

/// The record type, its codec, and `main` with `io`, `read` and `dir` on
/// `/data`, the capability's directory `{keys}`, `erasure` over it, and
/// `key`; `body` runs inside it.
fn program(keys: &str, body: &str) -> String {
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

fn item(qty: Int) -> Item {{
    Item(name: "TOPSECRETVALUE", qty: qty)
}}

fn failed(e: store.StoreError) -> Untrusted<String> {{
    let code = e.code()
    let message = e.message()
    "{{code}} {{message}}"
}}

/// `qty n`, `none`, or the error's code and message.
fn shown(result: Result<Option<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(Some(i)) => "qty {{i.qty}}"
        Ok(None) => "none"
        Err(e) => failed(e)
    }}
}}

/// `ok`, or the error's code and message.
fn done<T>(result: Result<T, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(_) => "ok"
        Err(e) => failed(e)
    }}
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs, random: Random) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("subject store key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let kread = fs.read_only().restrict_to("/{keys}")
    let khome = fs.write_only().restrict_to("/{keys}")
    let erasure = store.Erasure.new(kread, khome)
{body}
    Ok(())
}}
"#
    )
}

/// Run `steps` in a writer on `/data` that holds the erasure capability; the
/// lines pushed are printed.
fn writer(steps: &str) -> String {
    format!(
        r#"    let r = store.open_with(read, dir, key, codec, cp, erasure, |s: store.Store<Item>| {{
        var st = s
        var lines: List<Untrusted<String>> = []
{steps}
        "\n".join(lines)
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// The same with no erasure capability.
fn writer_without(steps: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        var lines: List<Untrusted<String>> = []
{steps}
        "\n".join(lines)
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Run `steps` in a reader that holds the erasure capability.
fn reader(steps: &str) -> String {
    format!(
        r#"    match store.read_with(read, key, codec, cp, erasure) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
{steps}
            io.println("\n".join(lines))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Run `steps` in a reader with no erasure capability.
fn reader_without(steps: &str) -> String {
    format!(
        r#"    match store.read_protected(read, key, codec, cp) {{
        Ok(st) => {{
            var lines: List<Untrusted<String>> = []
{steps}
            io.println("\n".join(lines))?
        }}
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// `body` on the interpreter alone: a native run costs a compile, so only the
/// steps of `run_on_both` and the golden test have one. A program that was run
/// before is not checked again.
fn run_in(host: &mut FakeHost, keys: &str, body: &str) -> String {
    let out = run_interpreted(host, &program(keys, body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    format!("{}{}", out.stdout, out.stderr)
}

/// Run on the interpreter only. A step that makes a subject's key draws it
/// from the generator, which is fixed on the test host and seeded by the OS in
/// a native run, so the two would write different keys and the differential
/// comparison of the files would fail. Every other step is deterministic and
/// runs on both.
fn run_fixed(host: &mut FakeHost, body: &str) -> String {
    let out = run_interpreted(host, &program("keys", body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    format!("{}{}", out.stdout, out.stderr)
}

fn run_on(host: &mut FakeHost, body: &str) -> String {
    run_in(host, "keys", body)
}

/// `body` on the interpreter and natively.
fn run_on_both(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program("keys", body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    format!("{}{}", out.stdout, out.stderr)
}

/// A store with `WRITE` written (`ok` three times), made once: the generator
/// of the test host is fixed, so the keys are the same each time.
fn written_world() -> FakeHost {
    static WRITTEN: std::sync::OnceLock<FakeWorld> = std::sync::OnceLock::new();
    let made = WRITTEN.get_or_init(|| {
        let mut host = world();
        assert_eq!(run_fixed(&mut host, &writer(WRITE)), "ok\nok\nok\n");
        host.world()
    });
    // A copy of a world keeps no file modes: the capability's files are private again.
    let mut host = FakeHost::from_world(made.clone());
    for (path, text) in host.files_under("keys") {
        host = host.with_private_file_bytes(&format!("keys/{path}"), text.as_bytes());
    }
    host
}

fn world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
}

/// Alice's record `a1` and bob's `b1`, a plain record `p`.
const WRITE: &str = r#"        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(7))))
        lines.push(done(st.put_subject(erasure, random, "bob", "b1", item(8))))
        lines.push(done(st.put("p", item(9))))"#;

const READ: &str = r#"            lines.push(shown(st.get_subject("a1")))
            lines.push(shown(st.get_subject("b1")))
            lines.push(shown(st.get_subject("p")))"#;

fn text_of(host: &FakeHost, path: &str) -> String {
    host.file(path)
        .unwrap_or_else(|| panic!("{path} should exist"))
        .to_string()
}

#[test]
fn a_subjects_records_open_with_the_capability_and_fail_without_it() {
    let mut host = written_world();
    let steps = r#"        lines.push(shown(st.get_subject("a1")))
        lines.push(shown(st.get_subject("b1")))
        lines.push(shown(st.get_subject("p")))
        lines.push(shown(st.get_subject("nothing")))
        let plain = match st.get("a1") {
            Some(_) => "a1 plain"
            None => "a1 not plain"
        }
        lines.push(plain)"#;
    // A writer that holds the capability reads a subject's records back after a reopen.
    assert_eq!(
        run_on_both(&mut host, &writer(steps)),
        "qty 7\nqty 8\nnone\nnone\na1 not plain\n"
    );
    // A reader that holds it too.
    assert_eq!(
        run_on_both(&mut host, &reader(READ)),
        "qty 7\nqty 8\nnone\n"
    );
    // Without it, a reader and a writer are refused, and the plain record still reads.
    let locked = "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
    let plain = r#"            lines.push(shown(st.get_subject("a1")))
            lines.push(shown(st.get_subject("b1")))
            let p = match st.get("p") {
                Some(i) => "p {i.qty}"
                None => "p none"
            }
            lines.push(p)"#;
    assert_eq!(
        run_on(&mut host, &reader_without(plain)),
        format!("{locked}\n{locked}\np 9\n")
    );
    let write = r#"        lines.push(done(st.put_subject(erasure, random, "alice", "a2", item(1))))
        lines.push(shown(st.get_subject("a1")))"#;
    // The writer opened without the capability, and given one over another directory (no key for alice).
    let mut other = world_from(&host).with_dir("elsewhere");
    assert_eq!(
        run_in(&mut other, "elsewhere", &writer_without(write)),
        format!("{locked}\n{locked}\n")
    );
    // The refused write left nothing behind.
    assert_eq!(
        run_on(
            &mut host,
            &reader(r#"            lines.push(shown(st.get_subject("a2")))"#)
        ),
        "none\n"
    );
}

#[test]
fn a_plaintext_store_refuses_subject_keys_with_a_typed_error() {
    // Only the sealed mode exists in `std.store` so far (#1072 adds the others), and
    // `put_subject` asks `subjects_allowed` of its store's mode; the question is
    // answered for each mode by name here.
    let mut host = world();
    let out = run_on(
        &mut host,
        r#"    for mode in ["sealed", "authenticated", "plain", "other"] {
        match store.subjects_allowed(mode) {
            Ok(()) => io.println("{mode}: allowed")?
            Err(e) => {
                let code = e.code()
                let message = e.message()
                io.println("{mode}: {code} {message}")?
            }
        }
    }"#,
    );
    assert_eq!(
        out,
        "sealed: allowed\n\
         authenticated: S0020 store: subject keys refused: only a sealed store holds subject keys\n\
         plain: S0020 store: subject keys refused: only a sealed store holds subject keys\n\
         other: S0020 store: subject keys refused: only a sealed store holds subject keys\n"
    );
}

#[test]
fn an_erased_subject_is_unreadable_with_the_store_key_and_a_backup_of_the_keyring() {
    let mut host = written_world();
    // What an attacker keeps: the whole store directory, and the capability's
    // directory from before the erasure is NOT among it (that is the limit the guide names).
    let old_ring = text_of(&host, "data/keyring.osk");
    let old_log = text_of(&host, "data/log");
    let old_state = text_of(&host, "keys/erasure.state");

    let erase = r#"        st.set_actor("admin")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(shown(st.get_subject("a1")))
        lines.push(shown(st.get_subject("b1")))
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.erase(erasure, "nobody", store.RedactReason.SubjectRequest)))
        lines.push(done(st.put_subject(erasure, random, "alice", "a3", item(1))))"#;
    let erased = "S0022 store: subject erased: the subject's key was destroyed";
    assert_eq!(
        run_on(&mut host, &writer(erase)),
        format!(
            "ok\n{erased}\nqty 8\n{erased}\nS0021 store: subject locked: the erasure capability does not hold the key for this subject\n{erased}\n"
        )
    );
    // The keyring no longer holds the wrapped key.
    let ring = text_of(&host, "data/keyring.osk");
    assert!(ring.contains("\"state\":\"erased\""), "{ring}");
    assert_ne!(ring, old_ring);
    let old_wrapped = old_ring
        .split("\"subject\":\"alice\",\"kver\":1,\"wrapped\":\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the old keyring holds alice's wrapped key");
    assert!(
        !old_wrapped.is_empty() && !ring.contains(old_wrapped),
        "the wrapped key is still in the keyring"
    );
    // After a reopen the subject is still erased and the other is not.
    assert_eq!(
        run_on(&mut host, &reader(READ)),
        format!("{erased}\nqty 8\nnone\n")
    );

    // The attack: put the old keyring back. The attacker has the store key and
    // the old keyring, and the live capability (wrapping key) is the one it
    // would need if only the keyring entry had been destroyed.
    let mut attacked = world_from(&host).with_file("data/keyring.osk", &old_ring);
    let locked = "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
    // 1. With the live capability: the salt that the entry needed is gone.
    assert_eq!(
        run_on(&mut attacked, &reader(READ)),
        format!("{locked}\nqty 8\nnone\n")
    );
    // 2. With no capability at all.
    assert_eq!(
        run_on(
            &mut attacked,
            &reader_without(
                READ.replace("lines.push(shown(st.get_subject(\"p\")))", "")
                    .as_str()
            )
        ),
        format!("{locked}\n{locked}\n")
    );
    // 3. With a capability of the attacker's own (another directory, so another wrapping key).
    let mut own = world_from(&attacked).with_dir("mine");
    assert_eq!(
        run_in(&mut own, "mine", &reader(READ)),
        format!("{locked}\n{locked}\nnone\n")
    );
    // 4. The old log and old keyring together are a rolled-back store: the erasure is a record
    //    of the chain now, so the checkpoint is ahead of the old log and refuses it.
    let mut whole = world_from(&host)
        .with_file("data/keyring.osk", &old_ring)
        .with_file("data/log", &old_log);
    assert_eq!(
        run_on(&mut whole, &reader(READ)),
        "store: checkpoint: the store has 3 records and the checkpoint is at 4: the log was cut short, or an older copy of the directory was put back\n"
    );

    // The limit, stated: a copy of the capability's own directory from before
    // the erasure, with the old keyring, still unwraps the subject. Erasure is
    // only as strong as the destruction of every copy of that state.
    let mut copy = world_from(&host)
        .with_file("data/keyring.osk", &old_ring)
        .with_file("keys/erasure.state", &old_state);
    assert_eq!(run_on(&mut copy, &reader(READ)), "qty 7\nqty 8\nnone\n");
}

/// A new world with the files of `host`'s `data` and `keys` directories.
fn world_from(host: &FakeHost) -> FakeHost {
    let mut next = world();
    for dir in ["data", "keys", "cp"] {
        for (path, text) in host.files_under(dir) {
            next = next.with_file(&format!("{dir}/{path}"), &text);
        }
    }
    next
}

/// The first `len` bytes the test host's generator gives.
fn fixed_bytes(len: usize) -> Vec<u8> {
    let mut state = FAKE_SEED;
    let mut bytes = Vec::new();
    while bytes.len() < len {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        bytes.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The text of every file under `/data` and the lines the program printed.
fn everything_a_copy_of_the_store_holds(host: &FakeHost, printed: &str) -> String {
    let mut all = String::from(printed);
    for (path, text) in host.files_under("data") {
        all.push_str(&format!("\n--- {path}\n{text}"));
    }
    all
}

#[test]
fn the_wrapping_key_and_the_subject_keys_never_reach_the_store_directory_or_a_printed_line() {
    let mut host = world();
    let with_snapshot = format!("{WRITE}\n        lines.push(done(st.snapshot()))");
    let mut printed = run_fixed(&mut host, &writer(&with_snapshot));
    assert!(
        host.file("data/snapshot").is_some(),
        "the snapshot is written"
    );
    printed.push_str(&run_on(
        &mut host,
        &writer(
            r#"        st.set_actor("admin")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(shown(st.get_subject("a1")))
        lines.push(shown(st.get_subject("b1")))
        lines.push(done(st.snapshot()))"#,
        ),
    ));
    printed.push_str(&run_on(&mut host, &reader_without(READ)));

    // The wrapping key is in the capability's directory, and only there.
    let state = text_of(&host, "keys/erasure.state");
    let wrapping = state
        .split("\"wrapping\":\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the capability's state holds the wrapping key");
    assert_eq!(wrapping.len(), 64, "{state}");
    let held = everything_a_copy_of_the_store_holds(&host, &printed);
    assert!(
        !held.contains(wrapping),
        "the wrapping key is in the store directory or a line"
    );
    assert!(
        held.contains("--- snapshot") && held.contains("--- keyring.osk"),
        "the scan covers the snapshot and the keyring"
    );
    assert!(
        !host.files_under("data").contains_key("erasure.state"),
        "the capability's state is in the store directory"
    );
    // The wrapping key is taken from the capability's file above. The test
    // host's generator is fixed, so every key a run draws is a window of its
    // first bytes: no 32-byte window, in hex, is in a file of the store or a
    // printed line, whatever the order of the draws (what the capability's own
    // file holds is skipped).
    let stream = fixed_bytes(4096);
    for at in 0..stream.len() - 32 {
        let candidate = hex(&stream[at..at + 32]);
        if state.contains(&candidate) {
            continue;
        }
        assert!(
            !held.contains(&candidate),
            "key material of the host's generator at byte {at} is in the store directory or a line"
        );
    }
    // The subject keys are unwrapped only in memory: the keyring's `wrapped`
    // is longer than a key (nonce-less AEAD: key plus tag) and the value is not in the clear.
    assert!(!held.contains("TOPSECRETVALUE"), "a value is in the clear");
}

#[test]
fn a_snapshot_keeps_a_subjects_value_sealed_and_an_erased_subject_stays_gone() {
    let mut host = written_world();
    let snap = r#"        lines.push(done(st.snapshot()))
        lines.push(done(st.put_subject(erasure, random, "alice", "a2", item(5))))"#;
    assert_eq!(run_on(&mut host, &writer(snap)), "ok\nok\n");
    // The snapshot is there, and holds no value in the clear.
    let snapshot = text_of(&host, "data/snapshot");
    assert!(!snapshot.contains("TOPSECRETVALUE"));
    let steps = r#"            lines.push(shown(st.get_subject("a1")))
            lines.push(shown(st.get_subject("a2")))
            lines.push(shown(st.get_subject("b1")))"#;
    assert_eq!(run_on(&mut host, &reader(steps)), "qty 7\nqty 5\nqty 8\n");
    // A snapshot written by a writer that cannot open the subjects is refused
    // as locked would be; a reader without the capability sees them locked.
    let locked = "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
    assert_eq!(
        run_on(&mut host, &reader_without(steps)),
        format!("{locked}\n{locked}\n{locked}\n")
    );
    // Erase alice after the snapshot: her record in the snapshot and in the log are gone.
    let erased = "S0022 store: subject erased: the subject's key was destroyed";
    assert_eq!(
        run_on(
            &mut host,
            &writer(
                "        st.set_actor(\"admin\")\n        lines.push(done(st.erase(erasure, \"alice\", store.RedactReason.SubjectRequest)))"
            )
        ),
        "ok\n"
    );
    assert_eq!(
        run_on(&mut host, &reader(steps)),
        format!("{erased}\n{erased}\nqty 8\n")
    );
    // A snapshot after the erasure drops her records altogether; bob's stay.
    assert_eq!(
        run_on(
            &mut host,
            &writer("        lines.push(done(st.snapshot()))")
        ),
        "ok\n"
    );
    assert_eq!(run_on(&mut host, &reader(steps)), "none\nnone\nqty 8\n");
}

#[test]
fn a_lost_wrapping_key_loses_the_subjects_and_leaves_the_rest_of_the_store_open() {
    let mut host = written_world();
    // The capability's directory is gone: another one is given.
    let mut lost = world_from(&host).with_dir("elsewhere");
    let locked = "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
    let steps = r#"            lines.push(shown(st.get_subject("a1")))
            lines.push(shown(st.get_subject("b1")))
            let p = match st.get("p") {
                Some(i) => "p {i.qty}"
                None => "p none"
            }
            lines.push(p)"#;
    assert_eq!(
        run_in(&mut lost, "elsewhere", &reader(steps)),
        format!("{locked}\n{locked}\np 9\n")
    );
    // The chain still verifies without any of it.
    let out = run_on(
        &mut host,
        r#"    match store.verify(read, key) {
        Ok(report) => {
            if report.ok {
                io.println("ok")?
            } else {
                io.println("damaged")?
            }
        }
        Err(e) => io.println(e.message())?
    }"#,
    );
    assert_eq!(out, "ok\n");
}

#[test]
fn a_keyring_that_does_not_read_is_a_typed_error_and_nothing_is_opened() {
    let host = written_world();
    let ring = text_of(&host, "data/keyring.osk");
    for (damaged, why) in [
        ("not json\n".to_string(), "the keyring is not JSON"),
        (
            ring.replace("\"state\":\"active\"", "\"state\":\"gone\""),
            "an entry with a state this version does not know",
        ),
        (
            ring.replace("\"format\":1", "\"format\":9"),
            "the keyring's format version is not one this version reads",
        ),
    ] {
        let mut host = world_from(&host).with_file("data/keyring.osk", &damaged);
        assert_eq!(
            run_on(&mut host, &reader(READ)),
            format!("store: keyring: {why}\n")
        );
    }
    // A keyring from another store: its wrapped keys do not unwrap under this one's identifier.
    let other_id = ring.replacen("\"store\":\"", "\"store\":\"00", 1);
    let mut host = world_from(&host).with_file("data/keyring.osk", &other_id);
    let locked = "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
    assert_eq!(
        run_on(&mut host, &reader(READ)),
        format!("{locked}\n{locked}\nnone\n")
    );
}

#[test]
fn a_subjects_record_has_a_revision_a_label_and_can_be_deleted_like_any_key() {
    let mut host = world();
    let steps = r#"        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(1))))
        let r1 = st.get_rev("a1")
        lines.push("rev {r1}")
        lines.push(done(st.put_if("a1", item(2), 99)))
        lines.push(done(st.delete("a1")))
        lines.push(shown(st.get_subject("a1")))
        let r2 = st.get_rev("a1")
        lines.push("rev {r2}")
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(3))))
        lines.push(shown(st.get_subject("a1")))
        lines.push(done(st.put("a1", item(4))))
        lines.push(shown(st.get_subject("a1")))
        let plain = match st.get("a1") {
            Some(i) => "plain {i.qty}"
            None => "none"
        }
        lines.push(plain)
        let n = st.describe().records
        lines.push("records {n}")"#;
    assert_eq!(
        run_fixed(&mut host, &writer(steps)),
        "ok\nrev 1\nS0012 store: conflict: expected revision 99, the key is at revision 1\nok\nnone\nrev 0\nok\nqty 3\nok\nnone\nplain 4\nrecords 1\n"
    );
}

#[test]
fn the_subject_key_errors_print_as_the_golden_file_says() {
    let mut out = String::new();
    let mut host = world();
    let printed = run_on_both(
        &mut host,
        r#"    let errors = [
        store.StoreError.NotSealed,
        store.StoreError.Locked,
        store.StoreError.SubjectErased,
        store.StoreError.Keyring("the keyring is not JSON"),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.title())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#,
    );
    out.push_str("== every subject key error\n");
    out.push_str(&printed);
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_subject_keys.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &out).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        out == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{out}",
        golden.display()
    );
}

#[test]
fn the_capability_state_is_private_and_a_state_others_can_read_is_never_filled() {
    let host = written_world();
    // Mode 0600 whatever the umask allows; the keyring holds no secret and is an ordinary file.
    assert_eq!(host.file_mode("keys/erasure.state"), Some(0o600));
    assert_eq!(host.file_mode("data/keyring.osk"), Some(0o644));
    // A temporary file that others can read is refused, never written with a key.
    let mut leftover = world().with_file("keys/erasure.state.tmp", "someone else's file");
    let out = run_fixed(
        &mut leftover,
        &writer(
            r#"        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(1))))"#,
        ),
    );
    assert!(out.starts_with("S0001 "), "{out}");
    assert!(!out.contains("someone"), "{out}");
    assert_eq!(
        leftover.file("keys/erasure.state.tmp"),
        Some("someone else's file")
    );
    assert!(leftover.file("keys/erasure.state").is_none());
}

#[test]
fn two_stores_share_a_capability_and_neither_loses_a_salt_or_the_wrapping_key() {
    let mut host = world().with_dir("data2");
    // The first store makes the wrapping key; the second, over another directory, adds its salt to the same state.
    assert_eq!(
        run_fixed(
            &mut host,
            &writer(
                r#"        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(1))))"#
            )
        ),
        "ok\n"
    );
    let first = text_of(&host, "keys/erasure.state");
    let wrapping = first
        .split("\"wrapping\":\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .expect("a wrapping key")
        .to_string();
    let second = program(
        "keys",
        &writer(
            "        lines.push(done(st.put_subject(erasure, random, \"bob\", \"b1\", item(2))))",
        )
        .replace("/data", "/data2"),
    );
    let out = run(&second, &mut host, &["prog.osk".to_string()]);
    assert_eq!(out.stdout, "ok\n", "{out:?}");
    let both = text_of(&host, "keys/erasure.state");
    assert!(both.contains(&wrapping), "the wrapping key was overwritten");
    assert_eq!(both.matches("\"subject\":\"").count(), 2, "{both}");
    // Both stores still read.
    assert_eq!(
        run_on(
            &mut host,
            &reader(r#"            lines.push(shown(st.get_subject("a1")))"#)
        ),
        "qty 1\n"
    );
    // A writer takes the capability's lock: while another holds it, the write is refused, and nothing changes.
    let held_lock = r#"    let r = khome.with_lock(|l: DirWrite| {
        store.open_with(read, dir, key, codec, cp, erasure, |s: store.Store<Item>| {
            var st = s
            done(st.put_subject(erasure, random, "carol", "c1", item(3)))
        })
    })
    match r {
        Ok(Ok(text)) => io.println(text)?
        Ok(Err(e)) => io.println(e.message())?
        Err(e) => {
            let why = e.to_string()
            io.println("lock: {why}")?
        }
    }"#;
    let before = text_of(&host, "keys/erasure.state");
    let out = run_fixed(&mut host, held_lock);
    assert!(out.contains("L0001"), "{out}");
    assert_eq!(text_of(&host, "keys/erasure.state"), before);
}

#[test]
fn a_subject_record_is_refused_over_a_key_with_plain_versions_and_history_shows_no_subject_value() {
    let mut host = world();
    let steps = r#"        lines.push(done(st.put("p1", item(1))))
        lines.push(done(st.put_subject(erasure, random, "alice", "p1", item(2))))
        lines.push(done(st.put("gone", item(3))))
        lines.push(done(st.delete("gone")))
        lines.push(done(st.put_subject(erasure, random, "alice", "gone", item(4))))
        lines.push(done(st.put_subject(erasure, random, "alice", "s1", item(5))))
        lines.push(done(st.put_subject(erasure, random, "alice", "s1", item(6))))"#;
    assert_eq!(
        run_fixed(&mut host, &writer(steps)),
        "ok\nS0012 store: conflict: expected revision 0, the key is at revision 1\nok\nok\nS0012 store: conflict: expected revision 0, the key is at revision 2\nok\nok\n"
    );
    let read = r#"        let hist = store.History.new(read, "")
        match st.history(hist, "s1", 0, 10) {
            Ok(page) => {
                var n = 0
                for v in page.items {
                    if v.value.is_some() {
                        n = n + 1
                    }
                }
                lines.push("history values {n}")
            }
            Err(e) => lines.push(failed(e))
        }
        match st.get_at(hist, "s1", 6) {
            Ok(v) => {
                if v.value.is_some() {
                    lines.push("get_at value")
                } else {
                    lines.push("get_at no value")
                }
            }
            Err(e) => lines.push(failed(e))
        }
        match st.changes_since(0, 100) {
            Ok(c) => {
                var seen = false
                for item in c.items {
                    if item.key == "s1" {
                        seen = true
                    }
                }
                if seen {
                    lines.push("changes list s1")
                } else {
                    lines.push("changes omit s1")
                }
            }
            Err(e) => lines.push(failed(e))
        }"#;
    let out = run_on(&mut host, &writer(read));
    assert!(!out.contains("get_at value"), "{out}");
    assert!(out.contains("history values 0"), "{out}");
}

#[test]
fn a_keyring_or_capability_state_that_names_a_subject_twice_is_refused() {
    let host = written_world();
    let ring = text_of(&host, "data/keyring.osk");
    let entry = ring
        .split("\"entries\":[")
        .nth(1)
        .and_then(|r| r.split("},{").next())
        .expect("an entry")
        .to_string()
        + "}";
    let twice = ring.replacen("\"entries\":[", &format!("\"entries\":[{entry},"), 1);
    let mut doubled = world_from(&host).with_file("data/keyring.osk", &twice);
    assert_eq!(
        run_on(&mut doubled, &reader(READ)),
        "store: keyring: the keyring names a subject twice\n"
    );
}

#[test]
fn an_entry_moved_to_another_subject_or_store_does_not_unwrap() {
    let host = written_world();
    let ring = text_of(&host, "data/keyring.osk");
    let wrapped = |subject: &str| -> String {
        ring.split(&format!(
            "\"subject\":\"{subject}\",\"kver\":1,\"wrapped\":\""
        ))
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("an entry")
        .to_string()
    };
    let (alice, bob) = (wrapped("alice"), wrapped("bob"));
    // Alice's wrapped key under bob's name and the other way round.
    let swapped = ring
        .replace(&alice, "@@")
        .replace(&bob, &alice)
        .replace("@@", &bob);
    assert_ne!(swapped, ring);
    let locked = "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
    let mut moved = world_from(&host).with_file("data/keyring.osk", &swapped);
    assert_eq!(
        run_on(&mut moved, &reader(READ)),
        format!("{locked}\n{locked}\nnone\n")
    );
    // The whole keyring under another store's identifier.
    let other = ring.replacen("\"store\":\"", "\"store\":\"11", 1);
    let mut foreign = world_from(&host).with_file("data/keyring.osk", &other);
    assert_eq!(
        run_on(&mut foreign, &reader(READ)),
        format!("{locked}\n{locked}\nnone\n")
    );
}

/// An export has the plain records and not the subject's: its `omitted`
/// counts the subject records under its scope that it left out, so a hash is
/// never taken for a stamp of the whole store without saying so.
#[test]
fn an_export_counts_the_subject_records_it_leaves_out() {
    let mut host = written_world();
    let steps = r#"        for prefix in ["", "a", "b1", "p", "z"] {
            let result = if prefix == "" { st.export() } else { st.export_scope(prefix) }
            match result {
                Ok(e) => {
                    let has_a1 = if e.content.contains("a1") { "a1 in" } else { "a1 out" }
                    lines.push("[{prefix}] records {e.records} omitted {e.omitted} {has_a1}")
                }
                Err(err) => lines.push(failed(err))
            }
        }"#;
    assert_eq!(
        run_on_both(&mut host, &writer(steps)),
        "[] records 1 omitted 2 a1 out\n\
         [a] records 0 omitted 1 a1 out\n\
         [b1] records 0 omitted 1 a1 out\n\
         [p] records 1 omitted 0 a1 out\n\
         [z] records 0 omitted 0 a1 out\n"
    );
}
