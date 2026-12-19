// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s erasure and legal hold (spec #1073, ticket #1122, ADR 0057):
//! `erase` destroys a subject's key, in the order of the ADR (the log record that
//! names the erasure with its actor and reason code, the keyring entry set to
//! `erased` with its wrapped key removed, a sync of both, and then the erasure
//! capability drops its copy of the subject's state; the wrapping key stays).
//! `hold` and `release` put a subject on legal hold, which exempts it from
//! erasure, from redaction and from retention at a snapshot. Each is a record
//! of the chain, with the actor, and none holds a key.
//!
//! The attack test is the point of the file: after `erase`, a copy of the store
//! directory taken before it reads nothing without the erasure capability's
//! state, and a copy taken after it reads nothing at all. A copy together with a
//! backup of the capability's state from before the erasure still reads the
//! subject; the test says so, because the guide does.
//!
//! Signing is slow in the interpreter (some 0.3 s a commit or an open), so
//! every test but the attack test runs on a store with no checkpoint
//! (`common::without_checkpoint`, `store.open_unprotected`), which still takes
//! subject keys because `put_subject` and `erase` take the erasure capability as
//! an argument. Only a protected store can read a subject's records back
//! (`read_with`), so the readable-or-not claims are made by the attack test on a
//! protected store, and the other tests ask what a write of the subject gives
//! (`SubjectErased`, or `ok`). The crash sweep runs on the interpreter over
//! `oska_run::CrashHost`. A step that makes a key draws it from the generator,
//! which differs between the interpreter and a native run, so those run on the
//! interpreter only. A native run costs a compile each, so the steps run
//! natively as well through `run_differential` (`run_on_both`, which starts from
//! a store whose keys the interpreter made) are the second-erase and the
//! chain-event tests and the attack test's keyless reader; the rest run on the
//! interpreter, and a program that is run again is checked once
//! (`run_interpreted`). A store with no checkpoint does not make the
//! capability, whose signing key costs the interpreter 0.6 s a run
//! (`without_signer`).
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, run_interpreted, without_checkpoint, without_signer};
use oska_run::{run, CrashHost, FakeHost, Tears};

/// The record type, its codec, the erasure capability `erasure` over `/keys`,
/// and `main` with `io`, `read`, `dir` on `/data`; `body` runs inside it.
fn program(body: &str) -> String {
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

fn shown(result: Result<Option<Item>, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(Some(i)) => "qty {{i.qty}}"
        Ok(None) => "none"
        Err(e) => failed(e)
    }}
}}

fn done<T>(result: Result<T, store.StoreError>) -> Untrusted<String> {{
    match result {{
        Ok(_) => "ok"
        Err(e) => failed(e)
    }}
}}

/// `seq op subject reason actor`, one for each keyring change, joined by `; `.
fn events(list: List<store.KeyEvent>) -> Untrusted<String> {{
    var out: List<Untrusted<String>> = []
    for e in list {{
        out.push("{{e.seq}} {{e.op}} {{e.subject}} {{e.reason}} {{e.actor}}")
    }}
    "; ".join(out)
}}

fn report(read: DirRead, key: Secret<Bytes>) -> Untrusted<String> {{
    match store.verify(read, key) {{
        Ok(r) => json.encode(r.to_json())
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
    let key = Secret.new("erase store key".to_bytes())
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let kread = fs.read_only().restrict_to("/keys")
    let khome = fs.write_only().restrict_to("/keys")
    let erasure = store.Erasure.new(kread, khome)
{body}
    Ok(())
}}
"#
    )
}

/// Run `steps` in a writer on `/data` (a store with no checkpoint once
/// `without_checkpoint` has turned the call); each `lines.push(...)` is printed.
fn writer(steps: &str) -> String {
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

/// The same on a store under a checkpoint, with the erasure capability.
fn protected_writer(steps: &str) -> String {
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

/// A reader on a store with no checkpoint.
fn reader(steps: &str) -> String {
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

/// A reader under a checkpoint, with the erasure capability.
fn protected_reader(steps: &str) -> String {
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

/// A reader under a checkpoint with no erasure capability.
fn protected_reader_without(steps: &str) -> String {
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

/// `body` as a program: on a store with no checkpoint, the checkpoint calls are
/// the unprotected ones and the capability, whose signing key costs the
/// interpreter some 0.6 s on every run, is not made.
fn unprotected(body: &str) -> String {
    without_signer(&without_checkpoint(&program(body)))
}

/// Run `body` on `host`. `native` also runs it natively, which costs a compile
/// each, so only some tests ask for it; `fixed` (a step that makes a key) never does.
fn run_program(host: &mut FakeHost, body: &str, protected: bool, native: bool) -> String {
    let source = if protected {
        program(body)
    } else {
        unprotected(body)
    };
    let out = if native {
        run_differential(host, &source, &[])
    } else {
        run_interpreted(host, &source, &[])
    };
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    format!("{}{}", out.stdout, out.stderr)
}

/// A step on a store with no checkpoint that makes no key: interpreter and native.
fn run_on_both(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, true)
}

/// A step on a store with no checkpoint that makes no key: interpreter only.
fn run_on(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, false)
}

/// A step on a store with no checkpoint that makes a key: interpreter only.
fn run_fixed(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, false, false)
}

/// A step on a store under a checkpoint that makes no key.
fn run_protected(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true, false)
}

/// A step on a store under a checkpoint that makes a key: interpreter only.
fn run_protected_fixed(host: &mut FakeHost, body: &str) -> String {
    run_program(host, body, true, false)
}

/// A store with no checkpoint: an empty log is what `open_unprotected` takes.
fn world() -> FakeHost {
    protected_world().with_file("data/log", "")
}

fn protected_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_dir("keys")
}

/// A store with no checkpoint with `WRITE` written (`ok` four times), made once
/// by the first test that asks: the keys it makes are random, and no test
/// reads them.
fn written_world() -> FakeHost {
    static WRITTEN: std::sync::OnceLock<oska_run::FakeWorld> = std::sync::OnceLock::new();
    let made = WRITTEN.get_or_init(|| {
        let mut host = world();
        assert_eq!(run_fixed(&mut host, &writer(WRITE)), "ok\nok\nok\nok\n");
        host.world()
    });
    // A copy of a world keeps no file modes: the capability's files are private again.
    let mut host = FakeHost::from_world(made.clone());
    for (path, text) in host.files_under("keys") {
        host = host.with_private_file_bytes(&format!("keys/{path}"), text.as_bytes());
    }
    host
}

/// A new world with the files of `host`'s `data`, `cp` and `keys` directories.
fn world_from(host: &FakeHost) -> FakeHost {
    let mut next = protected_world();
    for dir in ["data", "keys", "cp"] {
        for (path, text) in host.files_under(dir) {
            next = next.with_file(&format!("{dir}/{path}"), &text);
        }
    }
    next
}

fn text_of(host: &FakeHost, path: &str) -> String {
    host.file(path)
        .unwrap_or_else(|| panic!("{path} should exist"))
        .to_string()
}

const ERASED: &str = "S0022 store: subject erased: the subject's key was destroyed";
const LOCKED: &str =
    "S0021 store: subject locked: the erasure capability does not hold the key for this subject";
const HELD: &str = "S0026 store: held: the subject is on hold: release it first";
const NO_ACTOR: &str =
    "S0029 store: no actor: a keyring change names its actor: call set_actor first";
const NOT_HELD: &str = "S0027 store: not held: the subject is not on hold";
const ALREADY_HELD: &str = "S0028 store: already held: the subject is already on hold";

/// Alice's records `a1` and `a2`, bob's `b1`, a plain record `p`, by `admin`.
const WRITE: &str = r#"        st.set_actor("admin")
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(7))))
        lines.push(done(st.put_subject(erasure, random, "alice", "a2", item(5))))
        lines.push(done(st.put_subject(erasure, random, "bob", "b1", item(8))))
        lines.push(done(st.put("p", item(9))))"#;

const READ: &str = r#"            lines.push(shown(st.get_subject("a1")))
            lines.push(shown(st.get_subject("a2")))
            lines.push(shown(st.get_subject("b1")))
            lines.push(shown(st.get_subject("p")))"#;

// ---- the attack test ----------------------------------------------------------------------

#[test]
fn after_erase_the_subjects_records_are_unreadable_in_every_copy() {
    let mut host = protected_world();
    assert_eq!(
        run_protected_fixed(&mut host, &protected_writer(WRITE)),
        "ok\nok\nok\nok\n"
    );
    assert_eq!(
        run_protected(&mut host, &protected_reader(READ)),
        "qty 7\nqty 5\nqty 8\nnone\n"
    );
    // The copies an attacker may hold from before the erasure.
    let before = world_from(&host);
    let old_state = text_of(&host, "keys/erasure.state");
    let old_ring = text_of(&host, "data/keyring.osk");

    let steps = r#"        st.set_actor("admin")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(events(st.keyring_events()))
        lines.push(shown(st.get_subject("a1")))
        lines.push(shown(st.get_subject("b1")))"#;
    assert_eq!(
        run_protected(&mut host, &protected_writer(steps)),
        format!("ok\n{ERASED}\n5 erase alice subject_request admin\n{ERASED}\nqty 8\n")
    );

    // The keyring no longer holds the wrapped key, and the capability no longer holds alice's salt.
    let ring = text_of(&host, "data/keyring.osk");
    assert!(
        ring.contains("\"subject\":\"alice\",\"kver\":1,\"wrapped\":\"\",\"state\":\"erased\""),
        "{ring}"
    );
    assert_ne!(ring, old_ring);
    let state = text_of(&host, "keys/erasure.state");
    assert!(!state.contains("alice"), "alice's salt is still held");
    assert!(state.contains("bob"), "bob's salt is kept");
    // After the erasure, in the store, after a reopen and in a copy of it: erased.
    let mut copied = world_from(&host);
    for copy in [&mut host, &mut copied] {
        assert_eq!(
            run_protected(copy, &protected_reader(READ)),
            format!("{ERASED}\n{ERASED}\nqty 8\nnone\n")
        );
    }
    // A reader with no erasure capability reads no subject at all (an erased one says so).
    assert_eq!(
        run_protected(&mut host, &protected_reader_without(READ)),
        format!("{ERASED}\n{ERASED}\n{LOCKED}\nnone\n")
    );

    // The attack: an old copy of the directory, and what it can be paired with.
    // 1. With no capability state at all (the attacker has the store key only).
    let mut copy = world_from(&before).with_dir("none");
    let none_program = program(&protected_reader(READ)).replace("\"/keys\"", "\"/none\"");
    let out = run_differential(&mut copy, &none_program, &[]);
    assert!(out.diagnostics.is_empty(), "{out:#?}");
    assert_eq!(out.stdout, format!("{LOCKED}\n{LOCKED}\n{LOCKED}\nnone\n"));
    // 2. With the capability's state as it is after the erasure: alice's salt is gone,
    //    so her old wrapped key does not unwrap; bob's still does.
    let mut copy = world_from(&before).with_file("keys/erasure.state", &state);
    assert_eq!(
        run_protected(&mut copy, &protected_reader(READ)),
        format!("{LOCKED}\n{LOCKED}\nqty 8\nnone\n")
    );
    // 3. The old keyring over the current directory changes nothing either.
    let mut copy = world_from(&host).with_file("data/keyring.osk", &old_ring);
    assert_eq!(
        run_protected(&mut copy, &protected_reader(READ)),
        format!("{LOCKED}\n{LOCKED}\nqty 8\nnone\n")
    );
    // The limit, stated in the guide: an old copy of the directory together with a backup of
    // the capability's state from before the erasure (the wrapping key and the salts) still
    // reads the subject. Erasure cannot reach a copy of the wrapping key.
    let mut copy = world_from(&before).with_file("keys/erasure.state", &old_state);
    assert_eq!(
        run_protected(&mut copy, &protected_reader(READ)),
        "qty 7\nqty 5\nqty 8\nnone\n"
    );
}

// ---- erase --------------------------------------------------------------------------------

#[test]
fn a_second_erase_reports_already_erased_and_the_rest_is_refused_with_a_typed_error() {
    let mut host = written_world();
    let steps = r#"        lines.push(done(st.erase(erasure, "bob", store.RedactReason.Legal)))
        st.set_actor("admin")
        lines.push(done(st.erase(erasure, "nobody", store.RedactReason.Legal)))
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.put_subject(erasure, random, "alice", "a3", item(1))))
        lines.push(done(st.put_subject(erasure, random, "bob", "b2", item(2))))"#;
    assert_eq!(
        run_on_both(&mut host, &writer(steps)),
        format!("{NO_ACTOR}\n{LOCKED}\nok\n{ERASED}\n{ERASED}\nok\n")
    );
    // Nothing was written for bob's refused erasure: his entry is whole.
    let ring = text_of(&host, "data/keyring.osk");
    assert!(
        ring.contains("\"subject\":\"bob\"")
            && !ring.contains("\"wrapped\":\"\",\"state\":\"active"),
        "{ring}"
    );
    assert_eq!(ring.matches("\"state\":\"erased\"").count(), 1, "{ring}");
}

#[test]
fn erase_and_hold_are_chain_events_with_their_actor() {
    let mut host = written_world();
    let steps = r#"        st.set_actor("hana")
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))
        st.set_actor("ivo")
        lines.push(done(st.release(erasure, "alice", store.RedactReason.Mistake)))
        st.set_actor("jon")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(events(st.keyring_events()))
        lines.push(report(read, key))"#;
    let out = run_on_both(&mut host, &writer(steps));
    // Each is a record of the chain: sequence numbers 5, 6 and 7 follow the four writes.
    let events =
        "5 hold alice legal hana; 6 release alice mistake ivo; 7 erase alice subject_request jon";
    assert!(
        out.starts_with(&format!("ok\nok\nok\n{events}\n{{\"ok\":true")),
        "{out}"
    );
    assert!(out.contains("\"lines\":7"), "{out}");
    // A reopen reads them back from the log, and a snapshot keeps them.
    let read_back = format!("{events}\n");
    let steps = "            lines.push(events(st.keyring_events()))";
    assert_eq!(run_on(&mut host, &reader(steps)), read_back);
    assert_eq!(
        run_on(
            &mut host,
            &writer("        lines.push(done(st.snapshot()))")
        ),
        "ok\n"
    );
    assert_eq!(run_on(&mut host, &reader(steps)), read_back);
    // A record of the log is sealed: it holds no subject, key or reason in the clear.
    let log = text_of(&host, "data/log");
    assert!(!log.contains("alice") && !log.contains("jon"), "{log}");
}

// ---- hold ---------------------------------------------------------------------------------

#[test]
fn a_held_subject_cannot_be_erased_or_redacted_and_nothing_changes() {
    let mut host = written_world();
    let held = r#"        st.set_actor("hana")
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))
        lines.push(done(st.hold(erasure, "nobody", store.RedactReason.Legal)))
        lines.push(done(st.release(erasure, "bob", store.RedactReason.Legal)))
        let d = st.describe()
        lines.push("{d.held}")"#;
    assert_eq!(
        run_on(&mut host, &writer(held)),
        format!("ok\n{ALREADY_HELD}\n{LOCKED}\n{NOT_HELD}\n1\n")
    );
    let ring = text_of(&host, "data/keyring.osk");
    assert!(ring.contains("\"state\":\"held\""), "{ring}");
    let log = text_of(&host, "data/log");

    // Erasure and redaction of a held subject: the typed error, and not one byte changes.
    let refused = r#"        st.set_actor("ivo")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.redact(erasure, "a1", 3, store.RedactReason.SubjectRequest)))
        lines.push(done(st.erase(erasure, "bob", store.RedactReason.Legal)))"#;
    assert_eq!(
        run_on(&mut host, &writer(refused)),
        format!("{HELD}\n{HELD}\nok\n")
    );
    // Bob's erasure (not held) wrote its record and changed the keyring; alice's entry is still held.
    let after = text_of(&host, "data/keyring.osk");
    assert!(
        after.contains("\"subject\":\"alice\"") && after.contains("\"state\":\"held\""),
        "{after}"
    );
    assert!(
        text_of(&host, "data/log").starts_with(&log),
        "the log only grew"
    );
    assert_eq!(
        text_of(&host, "data/log").lines().count(),
        log.lines().count() + 1,
        "only bob's erasure was recorded"
    );

    // The hold shows in `describe`, in the one that reads the directory too.
    let describe = r#"        match store.describe(read, key, codec) {
            Ok(d) => lines.push(json.encode(d.to_json()))
            Err(e) => lines.push(failed(e))
        }"#;
    let out = run_on(&mut host, &reader(describe));
    assert!(out.contains("\"held\":1"), "{out}");

    // Release lifts it; erasure is then a second, explicit request.
    let released = r#"        st.set_actor("jon")
        lines.push(done(st.release(erasure, "alice", store.RedactReason.Mistake)))
        let d = st.describe()
        lines.push("{d.held}")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))
        let d = st.describe()
        lines.push("{d.held}")"#;
    assert_eq!(
        run_on(&mut host, &writer(released)),
        format!("ok\n0\nok\n{ERASED}\n0\n")
    );
}

#[test]
fn a_held_subject_is_not_dropped_by_retention_and_its_records_stay_sealed() {
    // Alice's record is written twice and then deleted; a snapshot applies retention.
    let life = r#"        st.set_actor("admin")
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(1))))
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(2))))
        lines.push(done(st.put_subject(erasure, random, "bob", "b1", item(3))))"#;
    let snapshot_size = |host: &FakeHost| text_of(host, "data/snapshot").len();

    // Without a hold the snapshot keeps nothing of the two versions.
    let mut plain = world();
    assert_eq!(run_fixed(&mut plain, &writer(life)), "ok\nok\nok\n");
    let steps = r#"        lines.push(done(st.delete("a1")))
        lines.push(done(st.snapshot()))"#;
    assert_eq!(run_on(&mut plain, &writer(steps)), "ok\nok\n");
    let without_hold = snapshot_size(&plain);

    // With a hold they stay, sealed under alice's key: the snapshot is larger.
    let mut host = world();
    assert_eq!(run_fixed(&mut host, &writer(life)), "ok\nok\nok\n");
    let steps = r#"        st.set_actor("admin")
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))
        lines.push(done(st.delete("a1")))
        lines.push(done(st.snapshot()))"#;
    assert_eq!(run_on(&mut host, &writer(steps)), "ok\nok\nok\n");
    let held = snapshot_size(&host);
    assert!(
        held > without_hold + 200,
        "a held subject's records stay in the snapshot: {held} against {without_hold}"
    );
    let snapshot = text_of(&host, "data/snapshot");
    assert!(
        !snapshot.contains("TOPSECRETVALUE"),
        "no value in the clear"
    );

    // A reopen reads the held records back, and another snapshot keeps them.
    assert_eq!(
        run_on(
            &mut host,
            &writer("        lines.push(done(st.snapshot()))")
        ),
        "ok\n"
    );
    assert_eq!(snapshot_size(&host), held);

    // Release, and the next snapshot drops them.
    let steps = r#"        st.set_actor("admin")
        lines.push(done(st.release(erasure, "alice", store.RedactReason.Legal)))
        lines.push(done(st.snapshot()))"#;
    assert_eq!(run_on(&mut host, &writer(steps)), "ok\nok\n");
    let released = snapshot_size(&host);
    assert!(
        released < held,
        "a released subject is retained as any: {released} against {held}"
    );

    // An erased subject has nothing left in a snapshot, and bob's record stays.
    let mut host = world();
    assert_eq!(run_fixed(&mut host, &writer(life)), "ok\nok\nok\n");
    let steps = r#"        st.set_actor("admin")
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))
        lines.push(done(st.delete("a1")))
        lines.push(done(st.snapshot()))
        lines.push(done(st.release(erasure, "alice", store.RedactReason.Legal)))
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.snapshot()))"#;
    assert_eq!(
        run_on(&mut host, &writer(steps)),
        "ok\nok\nok\nok\nok\nok\n"
    );
    assert!(
        snapshot_size(&host) < held,
        "an erased subject's records are gone from the snapshot"
    );
}

#[test]
fn a_hold_the_log_names_and_the_keyring_lacks_is_finished_on_open_and_a_snapshot_keeps_the_records()
{
    let life = r#"        st.set_actor("admin")
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(1))))
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(2))))"#;
    let mut host = world();
    assert_eq!(run_fixed(&mut host, &writer(life)), "ok\nok\n");
    let keyring_before = text_of(&host, "data/keyring.osk");
    let hold = r#"        st.set_actor("hana")
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))"#;
    assert_eq!(run_on(&mut host, &writer(hold)), "ok\n");
    // The crash: the log record is there, the keyring is as it was before the hold.
    let mut host = host.with_file("data/keyring.osk", &keyring_before);
    let open = r#"        st.set_actor("hana")
        let d = st.describe()
        lines.push("{d.held}")
        lines.push(done(st.delete("a1")))
        lines.push(done(st.snapshot()))
        lines.push(done(st.hold(erasure, "alice", store.RedactReason.Legal)))"#;
    assert_eq!(
        run_on(&mut host, &writer(open)),
        format!("1\nok\nok\n{ALREADY_HELD}\n")
    );
    assert!(
        text_of(&host, "data/keyring.osk").contains("\"state\":\"held\""),
        "the keyring says held"
    );
    // The record the delete replaced stays in the snapshot: it is larger than one without the hold.
    let mut plain = world();
    assert_eq!(run_fixed(&mut plain, &writer(life)), "ok\nok\n");
    let steps = r#"        lines.push(done(st.delete("a1")))
        lines.push(done(st.snapshot()))"#;
    assert_eq!(run_on(&mut plain, &writer(steps)), "ok\nok\n");
    assert!(
        text_of(&host, "data/snapshot").len() > text_of(&plain, "data/snapshot").len() + 200,
        "the held record was dropped"
    );
}

#[test]
fn an_erasure_the_log_names_and_the_keyring_lacks_is_finished_on_open_without_a_second_record() {
    let mut host = written_world();
    let keyring_before = text_of(&host, "data/keyring.osk");
    let steps = r#"        st.set_actor("admin")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))"#;
    assert_eq!(run_on(&mut host, &writer(steps)), "ok\n");
    // The crash: the log names the erasure, the keyring and the capability's state are as before it.
    let mut host = host.with_file("data/keyring.osk", &keyring_before);
    let again = r#"        st.set_actor("admin")
        lines.push(done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest)))
        lines.push(done(st.put_subject(erasure, random, "alice", "a3", item(1))))
        lines.push(events(st.keyring_events()))"#;
    assert_eq!(
        run_on(&mut host, &writer(again)),
        format!("{ERASED}\n{ERASED}\n5 erase alice subject_request admin\n")
    );
    assert!(text_of(&host, "data/keyring.osk").contains("\"wrapped\":\"\",\"state\":\"erased\""));
    assert!(
        !text_of(&host, "keys/erasure.state").contains("alice"),
        "the salt was dropped"
    );
}

#[test]
fn a_salt_a_crash_left_before_its_keyring_entry_is_replaced_not_doubled() {
    // The capability's state is written before the keyring: a crash between the two leaves bob's
    // salt with no entry. Writing bob again must not make the state name his salt twice.
    let mut host = world();
    let alice = r#"        st.set_actor("admin")
        lines.push(done(st.put_subject(erasure, random, "alice", "a1", item(1))))"#;
    assert_eq!(run_fixed(&mut host, &writer(alice)), "ok\n");
    let keyring_one = text_of(&host, "data/keyring.osk");
    let bob = r#"        st.set_actor("admin")
        lines.push(done(st.put_subject(erasure, random, "bob", "b1", item(2))))"#;
    assert_eq!(run_fixed(&mut host, &writer(bob)), "ok\n");
    let mut host = host.with_file("data/keyring.osk", &keyring_one);
    let steps = r#"        st.set_actor("admin")
        lines.push(done(st.put_subject(erasure, random, "bob", "b2", item(3))))
        lines.push(done(st.erase(erasure, "bob", store.RedactReason.Mistake)))"#;
    assert_eq!(run_fixed(&mut host, &writer(steps)), "ok\nok\n");
    let state = text_of(&host, "keys/erasure.state");
    assert!(state.contains("alice") && !state.contains("bob"), "{state}");
}

// ---- crashes ------------------------------------------------------------------------------

/// Two subjects written, then alice erased, each step acknowledged by a printed line.
fn crash_program() -> String {
    let steps = r#"        st.set_actor("admin")
        let pa = done(st.put_subject(erasure, random, "alice", "a1", item(1)))
        let pb = done(st.put_subject(erasure, random, "bob", "b1", item(2)))
        let _ = io.println("puts {pa} {pb}")
        let _ = io.println("ack puts")
        let erased = done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest))
        let _ = io.println("erase {erased}")
        let _ = io.println("ack erase")"#;
    unprotected(&format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{steps}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    ))
}

/// What a recovery shows: the keyring changes the log holds, whether a record
/// can still be written for alice (her key unwraps) and for bob, the erasure
/// run again, alice once more, and the report.
const RECOVER: &str = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        st.set_actor("admin")
        let seen = events(st.keyring_events())
        let _ = io.println("events {seen}")
        let a = done(st.put_subject(erasure, random, "alice", "a9", item(5)))
        let _ = io.println("alice {a}")
        let b = done(st.put_subject(erasure, random, "bob", "b9", item(6)))
        let _ = io.println("bob {b}")
        let e = done(st.erase(erasure, "alice", store.RedactReason.SubjectRequest))
        let _ = io.println("erase {e}")
        let f = done(st.put_subject(erasure, random, "alice", "a8", item(7)))
        let _ = io.println("after {f}")
        let end = events(st.keyring_events())
        let _ = io.println("final {end}")
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }
    io.println(report(read, key))?"#;

fn recovered(fs: &FakeHost) -> Vec<String> {
    let mut host = FakeHost::from_world(fs.world());
    // A real file system keeps the mode of a file across a crash; the crashed copy does not, so
    // the capability's files (the state and a temporary one a crash left) are made private again.
    for (path, text) in fs.files_under("keys") {
        host = host.with_private_file_bytes(&format!("keys/{path}"), text.as_bytes());
    }
    let out = run_interpreted(&mut host, &unprotected(RECOVER), &[]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout.lines().map(str::to_string).collect()
}

#[test]
fn a_crash_at_every_step_of_an_erasure_leaves_a_store_that_opens_and_never_half_erased() {
    let mut host = CrashHost::new(world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(
        out.stdout, "puts ok ok\nack puts\nerase ok\nack erase\ndone\n",
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut readable = 0;
    let mut erased = 0;
    let mut salt_left = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let at = crash.describe();
        let shown = recovered(&crash.fs);
        let acked_erase = crash.printed.iter().any(|l| l == "ack erase");
        // The recovery opens, the chain verifies, and the other subject is never lost.
        assert!(shown.contains(&"done".to_string()), "after {at}: {shown:?}");
        let report = shown.last().expect("report");
        assert!(report.starts_with("{\"ok\":true"), "after {at}: {report}");
        assert!(
            shown.contains(&"bob ok".to_string()),
            "after {at}: {shown:?}"
        );
        // Whatever the crash, the erasure run again finishes it, and alice is then erased.
        assert!(
            shown.contains(&"erase ok".to_string()) || shown.contains(&format!("erase {ERASED}")),
            "after {at}: {shown:?}"
        );
        assert!(
            shown.contains(&format!("after {ERASED}")),
            "after {at}: {shown:?}"
        );
        // An acknowledged erasure is never undone: alice reads as erased before the retry.
        let alice = shown
            .iter()
            .find(|l| l.starts_with("alice "))
            .expect("alice");
        if acked_erase {
            assert_eq!(alice, &format!("alice {ERASED}"), "after {at}");
            let host = FakeHost::from_world(crash.fs.world());
            let state = text_of(&host, "keys/erasure.state");
            assert!(
                !state.contains("alice"),
                "after {at}: the capability still holds alice's salt"
            );
        }
        // The log and the keyring never disagree once the store is open: a writer that opens finishes
        // an erasure that the log names, so alice reads as erased exactly when the log says so.
        let logged = shown[0].contains(" erase alice subject_request admin");
        assert_eq!(
            alice == &format!("alice {ERASED}"),
            logged,
            "after {at}: the log says {logged} and alice reads {alice}: {shown:?}"
        );
        if logged {
            erased += 1;
        } else {
            readable += 1;
        }
        // The erasure is one record of the chain, however many times it was asked for.
        let last = shown
            .iter()
            .find(|l| l.starts_with("final "))
            .expect("final");
        assert_eq!(
            last.matches(" erase alice ").count(),
            1,
            "after {at}: {last}"
        );
        // The keyring entry is destroyed only after the log named the erasure.
        let host = FakeHost::from_world(crash.fs.world());
        let ring = host.file("data/keyring.osk").unwrap_or_default();
        if ring.contains("\"state\":\"erased\"") {
            assert!(
                shown[0].contains(" erase alice subject_request admin"),
                "after {at}: the keyring is erased and the log does not say so: {}",
                shown[0]
            );
            if host
                .file("keys/erasure.state")
                .is_some_and(|s| s.contains("alice"))
            {
                salt_left += 1;
            }
        }
    });
    assert!(crashes > 20, "every step has crashes: {crashes}");
    assert!(readable > 0, "some crash falls before the log record");
    assert!(erased > 0, "some crash falls after it");
    assert!(
        salt_left > 0,
        "some crash leaves the salt after the keyring was changed"
    );
}
