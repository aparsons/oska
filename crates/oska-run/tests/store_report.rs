// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s typed errors, `describe` and `verify` (spec #1043, tickets
//! #1046 to #1048). The programs are Oska programs run on a `FakeHost`; the
//! report of the store of three writes and a delete also runs natively on
//! Linux and must print the same (`common/mod.rs`): a native build of each
//! program would cost too much. What they print is the golden file
//! `tests/golden/store_report.txt`.
//!
//! To regenerate it after an intended change, run
//! `UPDATE_GOLDEN=1 cargo test -p oska-run --test store_report` and review
//! the diff.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::path::Path;
use std::sync::OnceLock;

/// The checkpoint capability `cp`, for a body that uses it.
const CAPABILITY: &str = r#"fn capability(fs: Fs) -> Option<store.CheckpointCapability> {
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}

"#;

const CP: &str = r#"    let cp = match capability(fs) {
        Some(c) => c
        None => {
            return Ok(())
        }
    }
"#;

/// The record type, its codec, and `main` with `io`, `read` and `dir` on
/// `/data`; `body` runs inside it. The checkpoint capability `cp` costs an
/// Ed25519 key derivation in the interpreter, so it is made only for a body
/// that uses it.
fn program(body: &str) -> String {
    let uses_cp = body.contains(", cp");
    let ed25519 = if uses_cp { "use std.ed25519\n" } else { "" };
    let capability = if uses_cp { CAPABILITY } else { "" };
    let cp = if uses_cp { CP } else { "" };
    format!(
        r#"use std.json
{ed25519}use std.store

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

fn refuses(v: json.Value) -> Option<Item> {{
    None
}}

{capability}fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("store key".to_bytes())
    let wrong = Secret.new("another key".to_bytes())
{cp}    let codec = store.Codec.new(to_value, from_value)
    let strict = store.Codec.new(to_value, refuses)
{body}
    Ok(())
}}
"#
    )
}

/// Write three records and delete one, then (with `snapshot`) snapshot.
fn writing(snapshot: bool) -> String {
    let snap = if snapshot {
        "        let _ = st.snapshot()\n"
    } else {
        ""
    };
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
        let _ = st.put("a", Item(name: "a", qty: 1))
        let _ = st.put("b", Item(name: "b", qty: 2))
        let _ = st.put("a", Item(name: "a", qty: 3))
        let _ = st.delete("b")
{snap}        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

/// Print `describe` and `verify` of the store, then the error of a read
/// with the wrong key, as JSON.
const REPORT: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }
    match store.verify(read, key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// The program on the interpreter alone: Ed25519 is slow there, and a native
/// build of each distinct program is slower still.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree: used
/// once, for the report of the store of three writes and a delete.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The files of a signed store, made once for the whole test file: each test
/// copies them into a world of its own.
type Files = Vec<(String, String)>;

fn files_of(host: &FakeHost) -> Files {
    ["data", "cp"]
        .into_iter()
        .flat_map(|dir| {
            host.files_under(dir)
                .into_iter()
                .map(move |(name, text)| (format!("{dir}/{name}"), text))
        })
        .collect()
}

fn world_of(files: &Files) -> FakeHost {
    files
        .iter()
        .fold(world(), |host, (name, text)| host.with_file(name, text))
}

/// Three writes and a delete, with a checkpoint.
fn healthy() -> FakeHost {
    static FILES: OnceLock<Files> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        assert_eq!(stdout(&mut host, &writing(false)), "done\n");
        files_of(&host)
    }))
}

/// The same, then a snapshot.
fn snapshotted() -> FakeHost {
    static FILES: OnceLock<Files> = OnceLock::new();
    world_of(FILES.get_or_init(|| {
        let mut host = world();
        assert_eq!(stdout(&mut host, &writing(true)), "done\n");
        files_of(&host)
    }))
}

fn lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .expect("the log")
        .lines()
        .map(str::to_string)
        .collect()
}

fn with_log(host: &FakeHost, log: &str) -> FakeHost {
    FakeHost::from_world(host.world()).with_file("data/log", log)
}

/// A line with its last character changed, its hash left alone.
fn flip(line: &str) -> String {
    let (head, last) = line.split_at(line.len() - 1);
    format!("{head}{}", if last == "0" { "1" } else { "0" })
}

/// The log's own hash, through the Oska program that computes it.
fn sha256_hex(text: &str) -> String {
    let src = format!(
        "use std.sha2\nfn main(io: Stdout) -> Result<(), IoError> {{\n    \
         io.println(sha2.sha256(\"{}\".to_bytes()).to_hex())?\n    Ok(())\n}}\n",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('{', "\\{")
            .replace('}', "\\}")
    );
    let out = run(&src, &mut FakeHost::new(), &["prog.osk".to_string()]);
    assert_eq!(out.exit_code, 0, "{out:#?}");
    out.stdout.trim().to_string()
}

/// A line changed and hashed again, so only its seal is wrong.
fn forged(line: &str) -> String {
    let (_, body) = line.split_once(' ').expect("record");
    let body = flip(body);
    format!("{} {body}", sha256_hex(&body))
}

fn section(out: &mut String, title: &str, body: &str) {
    out.push_str(&format!("== {title}\n{body}\n"));
}

/// Every error variant, constructed, as JSON.
const EVERY_ERROR: &str = r#"    let errors = [
        store.StoreError.Chain(2, "the hash does not match the record"),
        store.StoreError.WrongKey(3),
        store.StoreError.Content(4, "an unknown operation"),
        store.StoreError.Snapshot(0, "the log is missing, and a snapshot is there"),
        store.StoreError.Budget(12, 10),
        store.StoreError.Seal("no record key"),
        store.StoreError.Limit(9000000, 8388608),
        store.StoreError.Format(1, 9),
        store.StoreError.Checkpoint(5, "the checkpoint is not signed by this key"),
        store.StoreError.Batch(10001, "a batch holds at most 10000 writes"),
        store.StoreError.Conflict(3, 7),
        store.StoreError.TooOld(2, 6),
        store.StoreError.Denied,
        store.StoreError.NoVersion(7),
        store.StoreError.Schema(4, 3, "newer than the codec's version 2"),
        store.StoreError.Incompatible(1, "$.note: a required field that the old schema does not have"),
        store.StoreError.Redacted(5),
        store.StoreError.Erased(6),
        store.StoreError.NotSealed,
        store.StoreError.Locked,
        store.StoreError.SubjectErased,
        store.StoreError.Keyring("the keyring is not JSON"),
        store.StoreError.NotRedactable(7, "a tombstone has no body"),
        store.StoreError.Retention("keep 0 versions: the number is from 1 to 1000"),
        store.StoreError.Held,
        store.StoreError.NotHeld,
        store.StoreError.AlreadyHeld,
        store.StoreError.NoActor,
        store.StoreError.Migration("a migration names its actor"),
        store.StoreError.NoIndex("by_name"),
        store.StoreError.NoField("secret"),
        store.StoreError.SnapshotLine(3, "the hash does not match the snapshot"),
    ]
    for e in errors {
        io.println(e.code())?
        io.println(e.message())?
        io.println(json.encode(e.to_json()))?
    }"#;

#[test]
fn describe_verify_and_every_error_print_as_the_golden_file_says() {
    let mut out = String::new();

    let mut host = world();
    section(&mut out, "empty store", &stdout(&mut host, REPORT));

    // The one report that also runs natively.
    let mut host = healthy();
    section(
        &mut out,
        "three writes and a delete",
        &stdout_differential(&mut host, REPORT),
    );

    let mut host = snapshotted();
    section(&mut out, "after a snapshot", &stdout(&mut host, REPORT));

    let healthy = healthy();
    let log = lines(&healthy);

    let torn = format!("{}\n{}\n{}", log[0], log[1], &log[2][..40]);
    let mut host = with_log(&healthy, &torn);
    section(&mut out, "a torn last line", &stdout(&mut host, REPORT));

    let mut changed = log.clone();
    changed[1] = flip(&changed[1]);
    let mut host = with_log(&healthy, &format!("{}\n", changed.join("\n")));
    section(&mut out, "a changed record", &stdout(&mut host, REPORT));

    let mut changed = log.clone();
    changed[2] = forged(&changed[2]);
    let mut host = with_log(&healthy, &format!("{}\n", changed.join("\n")));
    section(&mut out, "a forged seal", &stdout(&mut host, REPORT));

    let mut host = with_log(&healthy, &format!("{}\n{}\n", log[0], log[2]));
    section(&mut out, "a removed record", &stdout(&mut host, REPORT));

    let mut host = FakeHost::from_world(healthy.world());
    section(
        &mut out,
        "the wrong key",
        &stdout(
            &mut host,
            r#"    match store.describe(read, wrong, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }
    match store.verify(read, wrong) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#,
        ),
    );

    let mut host = FakeHost::from_world(healthy.world());
    section(
        &mut out,
        "a codec that refuses",
        &stdout(
            &mut host,
            r#"    match store.read_protected(read, key, strict, cp) {
        Ok(_) => io.println("read")?
        Err(e) => io.println(json.encode(e.to_json()))?
    }
    match store.verify(read, key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#,
        ),
    );

    let mut host = FakeHost::from_world(healthy.world());
    section(
        &mut out,
        "a scan over its budget",
        &stdout(
            &mut host,
            r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            match rd.scan(store.Query.all(), 0) {
                Ok(_) => io.println("scanned")?
                Err(e) => io.println(json.encode(e.to_json()))?
            }
        }
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#,
        ),
    );

    let mut host = FakeHost::new();
    section(
        &mut out,
        "a missing directory",
        &stdout(
            &mut host,
            r#"    match store.verify(fs.read_only().restrict_to("/nowhere"), key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => io.println(e.code())?
    }"#,
        ),
    );

    let snapshotted = snapshotted();
    let snapshot = snapshotted
        .file("data/snapshot")
        .expect("the snapshot")
        .to_string();
    let mut host = world().with_file("data/snapshot", &snapshot);
    section(
        &mut out,
        "a snapshot and no log",
        &stdout(&mut host, REPORT),
    );

    let mut host = FakeHost::from_world(snapshotted.world()).with_file("data/snapshot", "x y\n");
    section(&mut out, "a damaged snapshot", &stdout(&mut host, REPORT));

    let mut host = world();
    section(&mut out, "every error", &stdout(&mut host, EVERY_ERROR));

    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/store_report.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(golden.parent().expect("a directory")).expect("the directory");
        std::fs::write(&golden, &out).expect("should write the golden file");
    }
    let expected = std::fs::read_to_string(&golden).expect("golden file should exist");
    assert!(
        out == expected,
        "differs from {}; rerun with UPDATE_GOLDEN=1 if intended\n{out}",
        golden.display()
    );
}

/// No error and no report holds a record's content, a key, or a label's
/// text: the store holds `SECRETNAME` and `SECRETVALUE`, in a log that is
/// damaged in several ways, and none of the output names them.
#[test]
fn errors_and_reports_never_hold_record_content_or_keys() {
    let mut host = world();
    let ops = r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("SECRETNAME", Item(name: "SECRETVALUE", qty: 7))
        let _ = st.put("SECRETNAME2", Item(name: "SECRETVALUE2", qty: 8))
        "done"
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }"#;
    assert_eq!(stdout(&mut host, ops), "done\n");
    let log = lines(&host);
    let damages = [
        format!("{}\n", [flip(&log[0]), log[1].clone()].join("\n")),
        format!("{}\n", [forged(&log[0]), log[1].clone()].join("\n")),
        format!("{}\n", [log[1].clone(), log[0].clone()].join("\n")),
        format!("{}\n{}", log[0], &log[1][..30]),
    ];
    let both = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(_) => io.println("read")?
        Err(e) => {
            io.println(e.message())?
            io.println(json.encode(e.to_json()))?
        }
    }
    match store.read_protected(read, wrong, codec, cp) {
        Ok(_) => io.println("read")?
        Err(e) => {
            io.println(e.message())?
            io.println(json.encode(e.to_json()))?
        }
    }
    match store.verify(read, key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => io.println(json.encode(e.to_json()))?
    }"#;
    for damage in damages {
        let mut host = with_log(&host, &damage);
        let out = stdout(&mut host, both);
        for secret in ["SECRETNAME", "SECRETVALUE", "store key", "another key"] {
            assert!(!out.contains(secret), "{secret} appears in {out}");
        }
    }
}
