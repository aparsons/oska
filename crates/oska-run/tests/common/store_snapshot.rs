// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_snapshot` test files: the program they run, the worlds they build and the checks on files.
#![allow(
    dead_code,
    reason = "only some tests of a binary use each helper, so the rest read as dead code"
)]
#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "test code: a panic or a failed expect is a failed assertion"
)]

use crate::common::{run_differential, run_interpreted};
use oska_run::{run, FakeHost};

pub const KEY: &str = "Secret.new(\"snapshot key\".to_bytes())";

/// `main` with `io`, `read` and `dir` on `/data`, `key`, an untrusted
/// codec `codec` and a validating one `vcodec`; `body` runs inside it.
pub fn program(body: &str) -> String {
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

fn label_text(l: Option<store.Label>) -> String {{
    match l {{
        Some(label) => {{
            if label.is_trusted() {{ "trusted" }} else {{ "untrusted" }}
        }}
        None => "none"
    }}
}}

fn show(io: Stdout, rd: store.Reader<Item>, key: String) -> Result<(), IoError> {{
    let l = label_text(rd.label(key))
    match rd.get(key) {{
        Some(item) => {{
            let n = item.qty
            io.println("{{key}}={{n}} {{l}}")?
        }}
        None => io.println("{{key}}=-")?
    }}
    Ok(())
}}

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = {KEY}
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
    let vcodec = store.Codec.validated(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// Print how the store opened, then every key `k1` to `k4`, or the error.
pub const SHOW_ALL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
            show(io, rd, "k1")?
            show(io, rd, "k2")?
            show(io, rd, "k3")?
            show(io, rd, "k4")?
        }
        Err(e) => io.println(e.message())?
    }"#;

/// Open for writing under `codec` and run `ops`, then print "done" or the
/// error.
pub fn writing_with(codec: &str, ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, {codec}, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.message())?
    }}"#
    )
}

pub fn writing(ops: &str) -> String {
    writing_with("codec", ops)
}

pub fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

pub const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

pub fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// `body` for a store with no checkpoint: the calls that need no checkpoint
/// capability.
pub fn legacy(body: &str) -> String {
    body.replace(
        "store.read_protected(read, key, codec, cp)",
        "store.read(read, key, codec)",
    )
    .replace(
        "store.open(read, dir, key, codec, cp, ",
        "store.open_unprotected(read, dir, key, codec, ",
    )
}

/// A store with one record, `k0`, and no checkpoint, as one made before
/// checkpoints is. The crash sweeps below run on it: every commit of a
/// protected store signs and every open verifies, some 0.3 s each in the
/// interpreter, and a sweep opens the store after every crash. What they
/// check, that a crash at any write of a snapshot recovers to a prefix of the
/// acknowledged writes, does not depend on the checkpoint; the checkpoint has
/// its own tests in `store_checkpoint.rs`. `k0` is not one of the keys that
/// `SHOW_ALL` prints.
pub fn old_world() -> FakeHost {
    let mut built = world();
    assert_eq!(
        stdout(&mut built, &writing(&put("k0", 0))),
        "done\n",
        "building the old store"
    );
    let log = built.file("data/log").expect("log").to_string();
    world().with_file("data/log", &log)
}

/// The program on the interpreter alone: Ed25519 is slow there, and a native
/// build of each distinct program is slower still, so only the first test
/// also builds natively.
pub fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// The same on the interpreter and the native build, which must agree.
pub fn stdout_differential(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

pub fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

pub fn lines_of(host: &FakeHost, path: &str) -> Vec<String> {
    host.file(path)
        .unwrap_or_else(|| panic!("{path} is missing"))
        .lines()
        .map(str::to_string)
        .collect()
}

pub fn log(host: &FakeHost) -> Vec<String> {
    lines_of(host, "data/log")
}

pub fn flip(text: &str) -> String {
    let (head, last) = text.split_at(text.len() - 1);
    format!("{head}{}", if last == "0" { "1" } else { "0" })
}

pub fn sha256_hex(text: &str) -> String {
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

/// A line with its body changed and its hash made to match: what an
/// attacker without the key can do.
pub fn rehash(body: &str) -> String {
    format!("{} {body}", sha256_hex(body))
}

pub fn body_of(line: &str) -> &str {
    line.split_once(' ').expect("hash and body").1
}

/// A world made of the files that `build` leaves, built once for the file:
/// every commit signs a checkpoint, which the interpreter does slowly, and
/// the tests only read or damage what the build wrote.
pub fn built_once(
    cell: &'static std::sync::OnceLock<Vec<(&'static str, String)>>,
    build: impl FnOnce() -> FakeHost,
) -> FakeHost {
    let files = cell.get_or_init(|| {
        let host = build();
        [
            "data/log",
            "data/snapshot",
            "data/protected",
            "cp/checkpoint",
        ]
        .into_iter()
        .filter_map(|name| host.file(name).map(|text| (name, text.to_string())))
        .collect()
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(name, text);
    }
    host
}

/// Three puts, then a snapshot, then a fourth put: the log is the record
/// the snapshot ends at, and the one after it.
pub fn snapshotted() -> FakeHost {
    static CELL: std::sync::OnceLock<Vec<(&'static str, String)>> = std::sync::OnceLock::new();
    built_once(&CELL, || {
        let mut host = world();
        let ops = format!(
            "{}{}{}{SNAPSHOT}{}",
            put("k1", 1),
            put("k2", 2),
            put("k3", 3),
            put("k4", 4)
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host
    })
}

/// A world that holds the snapshot of `snapshotted` and the whole log
/// that a crash before the log was trimmed leaves.
pub fn untrimmed() -> FakeHost {
    static CELL: std::sync::OnceLock<Vec<(&'static str, String)>> = std::sync::OnceLock::new();
    built_once(&CELL, || {
        let mut host = world();
        let ops = format!("{}{}{}", put("k1", 1), put("k2", 2), put("k3", 3));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        let full = host.file("data/log").expect("log").to_string();
        let ops = format!("{SNAPSHOT}{}", put("k4", 4));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        let snap = host.file("data/snapshot").expect("snapshot").to_string();
        let tail = log(&host);
        let all = format!("{full}{}\n", tail.last().expect("record 4"));
        // The marker and the checkpoint of the store that wrote it: the
        // crash left them as they were.
        let marker = host.file("data/protected").expect("marker").to_string();
        let checkpoint = host.file("cp/checkpoint").expect("checkpoint").to_string();
        world()
            .with_file("data/log", &all)
            .with_file("data/snapshot", &snap)
            .with_file("data/protected", &marker)
            .with_file("cp/checkpoint", &checkpoint)
    })
}

pub const ALL_FOUR: &str =
    "opened: snapshot\nk1=1 untrusted\nk2=2 untrusted\nk3=3 untrusted\nk4=4 untrusted\n";

// ---- crash -----------------------------------------------------------------------------

/// What the store holds after the first `n` of the crash program's puts.
pub fn state_after(n: usize) -> String {
    let states = [
        "k1=-\nk2=-\nk3=-\nk4=-\n",
        "k1=1\nk2=-\nk3=-\nk4=-\n",
        "k1=1\nk2=2\nk3=-\nk4=-\n",
        "k1=1\nk2=2\nk3=3\nk4=-\n",
        "k1=1\nk2=2\nk3=3\nk4=4\n",
    ];
    states[n].to_string()
}

/// Four puts with two snapshots between them, each put acknowledged by a
/// printed line once `put` returned.
pub fn crash_program() -> String {
    let ops = r#"        let _ = st.put("k1", Item(name: "a", qty: 1))
        let _ = io.println("ack 1")
        let _ = st.put("k2", Item(name: "b", qty: 2))
        let _ = io.println("ack 2")
        let _ = st.snapshot()
        let _ = io.println("snapshot")
        let _ = st.put("k3", Item(name: "c", qty: 3))
        let _ = io.println("ack 3")
        let _ = st.snapshot()
        let _ = st.put("k4", Item(name: "d", qty: 4))
        let _ = io.println("ack 4")"#;
    program(&legacy(&writing(ops)))
}

/// The files of the store's directories, to tell one crash state from another.
pub fn files_of(fs: &FakeHost) -> Vec<Option<String>> {
    [
        "data/log",
        "data/log.tmp",
        "data/snapshot",
        "data/snapshot.tmp",
    ]
    .into_iter()
    .map(|name| fs.file(name).map(str::to_string))
    .collect()
}

pub fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// Recover from `fs`: open for writing, then read. What the read printed,
/// without the `opened` line, and that line.
pub fn recovered(fs: FakeHost) -> (String, String) {
    let mut host = fs;
    // The open and the read are one program: it is checked once.
    let both = run_interpreted(
        &mut host,
        &program(&legacy(&format!("{}\n{SHOW_ALL}", writing("")))),
        &[],
    );
    assert_eq!(both.exit_code, 0, "{both:#?}");
    let (open, shown_text) = both.stdout.split_once('\n').expect("the open's line");
    assert_eq!(open, "done", "recovery open: {both:#?}");
    let (opened, rest) = shown_text.split_once('\n').expect("opened line");
    // The text before the colon, and a store never shows its labels here.
    let rest = rest
        .lines()
        .map(|l| l.trim_end_matches(" untrusted"))
        .map(|l| format!("{l}\n"))
        .collect();
    (rest, opened.to_string())
}
