// SPDX-License-Identifier: Apache-2.0
//! A snapshot and the checkpoint (#1081, spec #1044, ADR 0053): a snapshot
//! writes the checkpoint at its sequence before it drops the front of the
//! log, so a store that has been snapshotted is still refused when it is cut,
//! rolled back or forked, and a crash at any step of the snapshot leaves a
//! store that opens under its checkpoint.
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
fn program(seed: &str, body: &str) -> String {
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
    match capability(fs, "{seed}") {{
        Some(cp) => {{
{body}
        }}
        None => io.println("no key")?
    }}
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

/// The program on the interpreter and the native build, which must agree.
/// Ed25519 is slow in the interpreter and a native build of each distinct
/// program is slower still, so only the one signed world below does both.
fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(SEED, body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The interpreter alone.
fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(SEED, body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

/// A world holding these files.
fn world_of(files: &[(&'static str, String)]) -> FakeHost {
    files
        .iter()
        .fold(world(), |host, (name, text)| host.with_file(name, text))
}

fn files_of(host: &FakeHost, names: &[&'static str]) -> Vec<(&'static str, String)> {
    names
        .iter()
        .map(|name| (*name, host.file(name).expect(name).to_string()))
        .collect()
}

const FILES: [&str; 4] = [
    "data/log",
    "data/snapshot",
    "cp/checkpoint",
    "data/protected",
];

/// Three puts, a snapshot (the log is trimmed to record 3), a fourth put
/// (`last`): the files, signed once for the whole test file. The run is the
/// one that also runs natively.
fn snapshotted_files() -> &'static [(&'static str, String)] {
    static FILES_OF: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    FILES_OF.get_or_init(|| {
        let mut host = world();
        let ops = format!(
            "{}{}{}{SNAPSHOT}{}",
            put("a", 1),
            put("b", 2),
            put("c", 3),
            put("d", 4)
        );
        assert_eq!(stdout_differential(&mut host, &writing(&ops)), "done\n");
        files_of(&host, &existing(&host))
    })
}

/// Those of `FILES` that `host` has.
fn existing(host: &FakeHost) -> Vec<&'static str> {
    FILES
        .into_iter()
        .filter(|n| host.file(n).is_some())
        .collect()
}

fn snapshotted() -> FakeHost {
    world_of(snapshotted_files())
}

fn log_lines(host: &FakeHost) -> Vec<String> {
    host.file("data/log")
        .expect("the log")
        .lines()
        .map(str::to_string)
        .collect()
}

/// The checkpoint of the store after three puts, before any snapshot.
fn checkpoint_at_three() -> &'static str {
    static AT_THREE: OnceLock<String> = OnceLock::new();
    AT_THREE.get_or_init(|| {
        let mut host = world();
        let ops = format!("{}{}{}", put("a", 1), put("b", 2), put("c", 3));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.file("cp/checkpoint").expect("checkpoint").to_string()
    })
}

#[test]
fn a_snapshotted_store_reads_under_its_checkpoint() {
    // The one test that reads on both backends.
    let mut host = snapshotted();
    assert_eq!(log_lines(&host).len(), 2, "the front of the log is gone");
    assert!(host.file("data/snapshot").is_some());
    assert_eq!(
        stdout_differential(&mut host, READ_PROTECTED),
        "a=1\nb=2\nc=3\n"
    );
    assert_eq!(stdout(&mut host, &writing(&put("e", 5))), "done\n");
}

#[test]
fn a_snapshotted_store_with_its_log_cut_is_refused() {
    let host = snapshotted();
    let log = log_lines(&host);
    let mut cut = host.with_file("data/log", &format!("{}\n", log[..1].join("\n")));
    let out = stdout(&mut cut, READ_PROTECTED);
    assert!(
        out.starts_with(
            "S0010 store: checkpoint: the store has 3 records and the checkpoint is at 4"
        ),
        "{out}"
    );
}

#[test]
fn a_snapshotted_store_with_an_older_checkpoint_is_refused_even_one_behind() {
    // The checkpoint of record 3, put back after the log was trimmed to
    // record 3 and grew to 4: one behind, below the log's front. The
    // snapshotted store is that store (three puts, a snapshot, a put).
    let mut host = snapshotted();
    // Trim again: a second snapshot leaves the log at record 4 alone.
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    assert_eq!(log_lines(&host).len(), 1);
    let mut replaced = host.with_file("cp/checkpoint", checkpoint_at_three());
    let out = stdout(&mut replaced, READ_PROTECTED);
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_snapshotted_store_with_a_forked_log_is_refused() {
    let host = snapshotted();
    let mut other = world();
    let ops = format!(
        "{}{}{}{SNAPSHOT}{}",
        put("a", 1),
        put("b", 2),
        put("c", 3),
        put("d", 9)
    );
    assert_eq!(stdout(&mut other, &writing(&ops)), "done\n");
    let swapped = other.file("data/log").expect("log").to_string();
    let mut forked = host.with_file("data/log", &swapped);
    let out = stdout(&mut forked, READ_PROTECTED);
    assert!(out.starts_with("S0010 "), "{out}");
}

#[test]
fn a_crash_at_each_step_of_a_snapshot_leaves_a_store_that_opens_under_its_checkpoint() {
    let ops = format!("{}{}{SNAPSHOT}", put("a", 1), put("b", 2));
    let mut host = CrashHost::new(world());
    let out = run(
        &program(SEED, &writing(&ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.exit_code, 0, "{out:#?}");
    // A writer opens the crashed store (it may finish a creation or a
    // checkpoint), then a reader reads it under the checkpoint: one program.
    // A store with no record yet reads empty. Crash points that leave the
    // same files are one case.
    let body = format!("{}\n{READ_PROTECTED}", writing(""));
    let mut seen = HashSet::new();
    let mut crashes = 0;
    host.into_recording().for_each_crash(Tears::None, |crash| {
        crashes += 1;
        let mut fs = FakeHost::from_world(crash.fs.world());
        if !seen.insert(["data", "cp"].map(|dir| fs.files_under(dir))) {
            return;
        }
        let out = stdout(&mut fs, &body);
        let (opened, read) = out.split_once('\n').expect("the open's line");
        assert_eq!(opened, "done", "after {}: {out}", crash.describe());
        assert!(
            ["a=-\nb=-\nc=-\n", "a=1\nb=-\nc=-\n", "a=1\nb=2\nc=-\n"].contains(&read),
            "after {}: {read}",
            crash.describe()
        );
    });
    assert!(crashes > 5, "{crashes}");
}
