// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s log in segments (#1095, spec #1045, ADR 0054): a new store
//! writes the log in files, closes the active one when it passes a size
//! limit and starts the next, and open reads the segments in order as one
//! log and checks the signed checkpoint across all of them. A segment that
//! is missing, out of order, renamed or cut is refused with a typed error, a
//! cut at a segment boundary is refused by the checkpoint, a crash at each
//! step of closing a segment leaves a store that opens, and the format
//! version marks the segmented shape while a store of one `log` file still
//! opens. The programs are Oska programs; the ordinary tests also run
//! natively on Linux and must print the same (`common/mod.rs`), and the
//! crash sweep runs on the interpreter over `oska_run::CrashHost`.
//!
//! Signing is slow in the interpreter, so the crash sweep and most attacks
//! run on a store made before checkpoints (`fixtures/store_v0_log`: five
//! records of format 1, key "hardening key"), as `store_hardening.rs` does;
//! the protected attacks share one store that is built once.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, CrashHost, FakeHost, Tears};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

/// `main` with `io`, `read` and `dir` on `/data`, `key` and an untrusted
/// codec for `Item`; `body` runs inside it.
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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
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
    let key = {KEY}
    let cp = match capability(fs) {{
        Some(c) => c
        None => {{
            return Ok(())
        }}
    }}
    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

/// What a read prints: how the store opened is not shown, only the keys
/// `k1` to `k5` and the live count, or the error's code and message.
fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in ["k1", "k2", "k3", "k4", "k5"] {{
                show(io, rd, name)?
            }}
            let n = rd.len()
            io.println("len {{n}}")?
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn read_old() -> String {
    show_all("store.read(read, key, codec)")
}

fn read_protected() -> String {
    show_all("store.read_protected(read, key, codec, cp)")
}

/// Open a store made before checkpoints for writing and run `ops`.
fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
{ops}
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

/// `ops` for a protected store, which a new store needs.
fn writing_protected(ops: &str) -> String {
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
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

fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"{key}\", qty: {qty}))\n")
}

/// Close the active segment before every record after the first.
const TINY: &str = "        st.segment_after(1)\n";
const SNAPSHOT: &str = "        let _ = st.snapshot()\n";

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("{code}")?
        }
    }"#;

const VERIFY: &str = r#"    match store.verify(read, key) {
        Ok(r) => {
            let code = r.code
            if r.ok {
                io.println("verify ok")?
            } else {
                io.println("verify {code}")?
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("verify {code}")?
        }
    }"#;

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// A store made before checkpoints and before segments: five records of
/// format 1 in one `log` file. `k1` is 3 and `k3` is 4.
fn old_world() -> FakeHost {
    world().with_file("data/log", include_str!("fixtures/store_v0_log/log"))
}

const OLD_STATE: &str = "k1=3\nk2=-\nk3=4\nk4=-\nk5=-\nlen 2\n";

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

/// The names of the log's files in the store's directory.
fn segments(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("log"))
        .collect()
}

fn lines(host: &FakeHost, name: &str) -> Vec<String> {
    host.file(&format!("data/{name}"))
        .unwrap_or_else(|| panic!("data/{name} is missing"))
        .lines()
        .map(str::to_string)
        .collect()
}

const FIRST_SEGMENT: &str = "log";
const SEG_6: &str = "log.000000000006";
const SEG_7: &str = "log.000000000007";
const SEG_8: &str = "log.000000000008";

/// The old store, then three puts with a segment limit of one byte: each
/// record after the first goes to a new segment. The world is built once.
fn segmented() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!("{TINY}{}{}{}", put("k4", 10), put("k5", 11), put("k4", 12));
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        host.files_under("data")
    });
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

const SEGMENTED_STATE: &str = "k1=3\nk2=-\nk3=4\nk4=12\nk5=11\nlen 4\n";

// ---- writing and reading segments --------------------------------------------------------

#[test]
fn a_store_that_passes_the_limit_goes_on_in_a_new_segment_and_reads_back_as_one_log() {
    let host = segmented();
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8],
        "one file for each record after the fifth"
    );
    // The first file still holds the five old records, and the new ones are
    // one record each, named by the number of the record they start at.
    assert_eq!(lines(&host, FIRST_SEGMENT).len(), 5);
    for name in [SEG_6, SEG_7, SEG_8] {
        let seg = lines(&host, name);
        assert_eq!(seg.len(), 1, "{name}");
        assert!(seg[0].contains("\"format\":2,"), "{name}: {}", seg[0]);
    }
    assert!(!lines(&host, FIRST_SEGMENT)[0].contains("\"format\""));
    let mut host = host;
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    // The chain runs unbroken from one segment to the next, which `verify`
    // checks over all of them.
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    // A writer goes on from the last segment's chain, and a reopened store
    // keeps appending to the active segment until the limit.
    let ops = format!("{}{}", put("k1", 20), put("k2", 21));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8],
        "the default limit is 4 MiB, so a small store does not roll"
    );
    assert_eq!(lines(&host, SEG_8).len(), 3);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=20\nk2=21\nk3=4\nk4=12\nk5=11\nlen 5\n"
    );
}

#[test]
fn the_format_version_does_not_mark_segments_and_an_old_store_still_opens() {
    // A store of one `log` file with records of format 1: opened, read,
    // described as version 1, and it takes a write.
    let mut host = old_world();
    assert_eq!(stdout(&mut host, &read_old()), OLD_STATE);
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":1,"));
    assert_eq!(stdout(&mut host, &writing(&put("k4", 9))), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT]);
    // The record written now is format 2, as on a store that is one file:
    // only a batch, a many-line snapshot and a skip line name a higher version.
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":2,"));
    // Once a segment is closed, nothing in a version marks it: the first
    // record of the second segment is format 2 too.
    let ops = format!("{TINY}{}", put("k5", 8));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host).len(), 2);
    let second = segments(&host).remove(1);
    assert!(lines(&host, &second)[0].contains("\"format\":2,"));
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":2,"));
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=9\nk5=8\nlen 4\n"
    );
}

#[test]
fn a_snapshot_drops_the_closed_segments_and_open_reads_the_snapshot_and_the_active_one() {
    let mut host = segmented();
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    // The closed segments are gone; the active one stays whole, and its name
    // is still its first record.
    assert_eq!(segments(&host), [SEG_8]);
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
    // The store goes on from the snapshot, in segments, and snapshots again.
    let ops = format!(
        "{TINY}{}{}{SNAPSHOT}{}",
        put("k1", 30),
        put("k2", 31),
        put("k3", 32)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=30\nk2=31\nk3=32\nk4=12\nk5=11\nlen 5\n"
    );
    // With the snapshot gone the log starts after record 1 and is refused:
    // the dropped segments are not recoverable from what is left.
    let mut fresh = world_without_snapshot(&host);
    let out = stdout(&mut fresh, &read_old());
    assert!(out.starts_with("S0005 "), "{out}");
}

fn world_without_snapshot(host: &FakeHost) -> FakeHost {
    let mut fresh = world();
    for (name, text) in host.files_under("data") {
        if name.starts_with("log") {
            fresh = fresh.with_file(&format!("data/{name}"), &text);
        }
    }
    fresh
}

#[test]
fn files_that_are_not_segments_are_left_alone() {
    // `log.tmp` is the temporary file of a rewrite and is never read, and a
    // name that is not a segment's exact name is not a segment.
    let mut host = copy(&segmented())
        .with_file("data/log.tmp", "garbage")
        .with_file("data/log.7", "garbage\n")
        .with_file("data/log.0000000000012", "garbage\n")
        .with_file("data/log.", "garbage\n");
    assert_eq!(stdout(&mut host, &read_old()), SEGMENTED_STATE);
}

// ---- attacks on an unprotected store -----------------------------------------------------

fn replaced(host: &FakeHost, name: &str, text: &str) -> FakeHost {
    copy(host).with_file(&format!("data/{name}"), text)
}

fn without(host: &FakeHost, name: &str) -> FakeHost {
    let mut out = world();
    for (file, text) in host.files_under("data") {
        if file != name {
            out = out.with_file(&format!("data/{file}"), &text);
        }
    }
    out
}

fn assert_chain_error(out: &str, what: &str) {
    assert!(
        out.starts_with("S0002 store: corrupt log: line "),
        "{what}: {out}"
    );
}

#[test]
fn a_missing_middle_segment_is_refused() {
    let mut host = without(&segmented(), SEG_7);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a missing segment");
    assert!(out.contains("line 7:"), "{out}");
    assert!(
        out.contains("a segment is missing or out of order"),
        "{out}"
    );
    // A writer refuses it too, and writes nothing.
    let before = host.files_under("data");
    let out = stdout(&mut host, &writing(&put("k1", 1)));
    assert_chain_error(&out, "a writer");
    assert_eq!(host.files_under("data"), before);
    // `verify` finds it, too, with the code of the chain.
    assert_eq!(stdout(&mut host, VERIFY), "verify S0002\n");
}

#[test]
fn a_missing_first_segment_is_refused() {
    // The log would start at record 6 with no snapshot to cover the front.
    let mut host = without(&segmented(), FIRST_SEGMENT);
    let out = stdout(&mut host, &read_old());
    assert!(out.starts_with("S0005 "), "{out}");
    assert!(
        out.contains("the log starts at record 6 and the snapshot is missing"),
        "{out}"
    );
}

#[test]
fn segments_swapped_or_renamed_are_refused() {
    let base = segmented();
    let six = base
        .file(&format!("data/{SEG_6}"))
        .expect("segment")
        .to_string();
    let seven = base
        .file(&format!("data/{SEG_7}"))
        .expect("segment")
        .to_string();
    // Two segments with their contents exchanged: each name is a lie.
    let mut host = replaced(&replaced(&base, SEG_6, &seven), SEG_7, &six);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "swapped");
    assert!(out.contains("renamed or moved"), "{out}");
    // A segment copied under another name.
    let mut host = replaced(&without(&base, SEG_7), "log.000000000009", &seven);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "renamed");
    // A record moved from one segment to the next: the second no longer
    // starts where its name says.
    let moved = format!("{seven}{}\n", lines(&base, SEG_8)[0]);
    let mut host = replaced(&without(&base, SEG_8), SEG_7, &moved);
    assert_eq!(
        stdout(&mut host, &read_old()),
        SEGMENTED_STATE,
        "a longer segment 7 holds what segment 8 held, and reads the same"
    );
    // The same record put in segment 6 instead is out of its chain.
    let moved = format!("{six}{}\n", lines(&base, SEG_8)[0]);
    let mut host = replaced(&without(&base, SEG_8), SEG_6, &moved);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a record moved to the wrong segment");
}

#[test]
fn a_closed_segment_that_is_empty_or_cut_is_refused() {
    let base = segmented();
    // Emptied.
    let mut host = replaced(&base, SEG_7, "");
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "an empty closed segment");
    assert!(out.contains("holds no record"), "{out}");
    // Cut in the middle of its last line: a torn tail is a crash's mark on
    // the active segment only.
    let seven = base.file(&format!("data/{SEG_7}")).expect("segment");
    let cut = &seven[..seven.len() - 20];
    let mut host = replaced(&base, SEG_7, cut);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a cut closed segment");
    assert!(out.contains("ends in a cut line"), "{out}");
    // A record of the first segment cut off: the next segment no longer
    // follows it.
    let first = lines(&base, FIRST_SEGMENT);
    let text = format!("{}\n", first[..4].join("\n"));
    let mut host = replaced(&base, FIRST_SEGMENT, &text);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "a record cut from a closed segment");
}

#[test]
fn a_segment_edited_inside_is_refused() {
    let base = segmented();
    let seven = base
        .file(&format!("data/{SEG_7}"))
        .expect("segment")
        .to_string();
    // Flip the last hex digit of the record's seal.
    let (head, last) = seven.trim_end().split_at(seven.trim_end().len() - 1);
    let flipped = format!("{head}{}\n", if last == "0" { "1" } else { "0" });
    let mut host = replaced(&base, SEG_7, &flipped);
    let out = stdout(&mut host, &read_old());
    assert_chain_error(&out, "an edited record");
}

#[test]
fn without_a_checkpoint_a_cut_at_a_segment_boundary_reads_as_a_shorter_history() {
    // The gap that a signed checkpoint closes, as for a log cut at a record
    // boundary (`store_hardening.rs`): the store without one has no way to
    // know the later segments were there.
    let mut host = without(&without(&segmented(), SEG_8), SEG_7);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=10\nk5=-\nlen 3\n",
        "records 1 to 6 are what is left"
    );
}

// ---- the checkpoint across segments ----------------------------------------------------

/// A protected store of three records, each in its own segment, with the
/// store's first segment named `log`: built once, as signing is slow. The
/// files of the store and of its checkpoint, by their path from the root.
fn protected_files() -> &'static BTreeMap<String, String> {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!("{TINY}{}{}{}", put("k1", 1), put("k2", 2), put("k3", 3));
        assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
        let mut files = BTreeMap::new();
        for dir in ["data", "cp"] {
            for (name, text) in host.files_under(dir) {
                files.insert(format!("{dir}/{name}"), text);
            }
        }
        files
    })
}

const P_STATE: &str = "k1=1\nk2=2\nk3=3\nk4=-\nk5=-\nlen 3\n";

/// The protected store, without the store files named in `gone`.
fn protected_without(gone: &[&str]) -> FakeHost {
    let mut host = world();
    for (path, text) in protected_files() {
        if !gone.iter().any(|name| *path == format!("data/{name}")) {
            host = host.with_file(path, text);
        }
    }
    host
}

const P_SEG_2: &str = "log.000000000002";
const P_SEG_3: &str = "log.000000000003";

#[test]
fn a_protected_store_in_segments_opens_and_takes_writes() {
    let mut host = protected_without(&[]);
    assert_eq!(
        segments(&host),
        [FIRST_SEGMENT, P_SEG_2, P_SEG_3],
        "{:?}",
        host.files_under("data").keys().collect::<Vec<_>>()
    );
    assert_eq!(stdout(&mut host, &read_protected()), P_STATE);
}

#[test]
fn a_cut_at_a_segment_boundary_is_refused_by_the_checkpoint() {
    // The last segment, or the last two, taken away: the chain of what is
    // left is valid, and only the checkpoint knows records were there.
    for gone in [vec![P_SEG_3], vec![P_SEG_3, P_SEG_2]] {
        let mut host = protected_without(&gone);
        let out = stdout(&mut host, &read_protected());
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        assert!(out.contains("the log was cut short"), "{gone:?}: {out}");
        // A writer is refused too, and writes nothing.
        let before = host.files_under("data");
        let out = stdout(&mut host, &writing_protected(&put("k9", 9)));
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        assert_eq!(host.files_under("data"), before);
    }
}

#[test]
fn a_missing_segment_is_refused_with_a_checkpoint() {
    // The middle segment: the chain breaks before the checkpoint is looked at.
    let mut host = protected_without(&[P_SEG_2]);
    let out = stdout(&mut host, &read_protected());
    assert_chain_error(&out, "a missing middle segment");
    // The first: the log starts after record 1.
    let mut host = protected_without(&[FIRST_SEGMENT]);
    let out = stdout(&mut host, &read_protected());
    assert!(out.starts_with("S0005 "), "{out}");
    assert!(
        out.contains("the log starts at record 2 and the snapshot is missing"),
        "{out}"
    );
}

// ---- crash -----------------------------------------------------------------------------

/// What the store holds after the first `n` of the crash program's puts,
/// over the old store (`k1=3`, `k3=4`).
fn state_after(n: usize) -> String {
    let puts = [("k4", 10), ("k5", 11), ("k4", 12), ("k2", 13)];
    let mut state: BTreeMap<&str, i64> = BTreeMap::from([("k1", 3), ("k3", 4)]);
    for (key, qty) in &puts[..n] {
        state.insert(key, *qty);
    }
    let mut text = String::new();
    for key in ["k1", "k2", "k3", "k4", "k5"] {
        match state.get(key) {
            Some(qty) => text.push_str(&format!("{key}={qty}\n")),
            None => text.push_str(&format!("{key}=-\n")),
        }
    }
    format!("{text}len {}\n", state.len())
}

/// The old store, then puts that each close the segment before them, with a
/// snapshot between, each acknowledged by a printed line.
fn crash_program() -> String {
    let ops = r#"        st.segment_after(1)
        let _ = st.put("k4", Item(name: "k4", qty: 10))
        let _ = io.println("ack 1")
        let _ = st.put("k5", Item(name: "k5", qty: 11))
        let _ = io.println("ack 2")
        let _ = st.put("k4", Item(name: "k4", qty: 12))
        let _ = io.println("ack 3")
        let _ = st.snapshot()
        let _ = io.println("snapshot")
        let _ = st.put("k2", Item(name: "k2", qty: 13))
        let _ = io.println("ack 4")"#;
    program(&writing(ops))
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

/// Recover from `fs`: open for writing with a limit of one byte, so that
/// the first write closes a segment, put `k5`, then read. What the read
/// printed.
fn recovered(fs: FakeHost) -> String {
    let mut host = fs;
    let ops = format!("{TINY}{}", put("k5", 99));
    let open = run(
        &program(&writing(&ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(open.stdout, "done\n", "recovery open: {open:#?}");
    let shown = run(&program(&read_old()), &mut host, &["prog.osk".to_string()]);
    assert_eq!(shown.exit_code, 0, "{shown:#?}");
    shown.stdout
}

/// The state with `k5` put to 99 on top.
fn with_k5(state: &str) -> String {
    let mut out = String::new();
    let mut live = 0;
    for line in state.lines() {
        if line.starts_with("len ") {
            continue;
        }
        if line.starts_with("k5=") {
            out.push_str("k5=99\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
        if !line.ends_with('-') {
            live += 1;
        }
    }
    if !state.contains("k5=-") {
        // `k5` was live already: it is counted once.
    } else {
        live += 1;
    }
    format!("{out}len {live}\n")
}

#[test]
fn a_crash_at_each_step_of_closing_a_segment_leaves_a_store_that_opens() {
    let mut host = CrashHost::new(old_world());
    let out = run(&crash_program(), &mut host, &["prog.osk".to_string()]);
    assert_eq!(
        acked(&out.stdout.lines().map(str::to_string).collect::<Vec<_>>()),
        4,
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut closing = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        let n = acked(&crash.printed);
        let files = crash.fs.files_under("data");
        if !seen.insert((n, files.clone())) {
            return;
        }
        crashes += 1;
        // A crash between the new segment's creation and its first record's
        // sync leaves an empty or a cut segment beside the full one.
        if segments(&crash.fs).len() > 1 {
            closing += 1;
        }
        let state = recovered(copy(&crash.fs));
        let allowed: Vec<String> = (n..=4).map(|j| with_k5(&state_after(j))).collect();
        assert!(
            allowed.contains(&state),
            "after {}: acknowledged {n}, recovered\n{state}\nfiles: {:?}",
            crash.describe(),
            files.keys().collect::<Vec<_>>()
        );
    });
    assert!(crashes > 20, "{crashes}");
    assert!(closing > 5, "{closing}");
}

#[test]
fn a_crash_that_leaves_an_empty_or_cut_new_segment_opens_and_the_store_goes_on() {
    // The two files that a crash can leave when it falls between creating a
    // segment and finishing its first record: the new segment is empty, or
    // holds a cut line. Neither was acknowledged, and open drops the cut.
    let base = segmented();
    let eight = lines(&base, SEG_8)[0].clone();
    for text in [String::new(), eight[..eight.len() / 2].to_string()] {
        let mut host = replaced(&base, SEG_8, &text);
        assert_eq!(
            stdout(&mut host, &read_old()),
            "k1=3\nk2=-\nk3=4\nk4=10\nk5=11\nlen 4\n",
            "{text:?}"
        );
        // The writer cuts the torn tail, goes on in the same file and the
        // chain stays unbroken.
        assert_eq!(stdout(&mut host, &writing(&put("k2", 7))), "done\n");
        assert_eq!(
            stdout(&mut host, &read_old()),
            "k1=3\nk2=7\nk3=4\nk4=10\nk5=11\nlen 5\n"
        );
        assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8]);
        assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    }
}

// ---- what an older build sees, and a lost new file ---------------------------------------

#[test]
fn an_older_build_that_reads_only_the_file_log_sees_a_shorter_history_after_a_roll() {
    // The claim the guide makes and no more. An older build reads only the
    // file `log`, and segments are not marked by a version. A store that
    // rolls leaves `log` as it was: the older build reads it as a valid
    // shorter history, with no error, and only a checkpoint could tell. (The
    // fixture's records are version 1.)
    let mut host = old_world();
    let ops = format!("{TINY}{}", put("k4", 10));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_6]);
    let log = host.file("data/log").expect("log").to_string();
    assert_eq!(
        log,
        include_str!("fixtures/store_v0_log/log"),
        "the roll leaves `log` untouched"
    );
    assert!(
        !log.contains("\"format\":"),
        "a record of version 1 stays as it was"
    );
    let mut old_view = world().with_file("data/log", &log);
    assert_eq!(stdout(&mut old_view, &read_old()), OLD_STATE);
    // A record appended to `log` itself (no roll yet) is version 2, which an
    // older build reads: nothing is refused for a store that segments only.
    let mut host = old_world();
    assert_eq!(stdout(&mut host, &writing(&put("k4", 10))), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT]);
    let last = lines(&host, FIRST_SEGMENT).pop().expect("record");
    assert!(last.contains("\"format\":2,"), "{last}");
}

#[test]
fn a_new_segment_whose_name_a_crash_lost_leaves_a_store_that_opens_and_goes_on() {
    // `CrashHost` makes a new file's name durable at once, so it cannot lose
    // one; this is the state it would be: the closed segment's end, with the
    // new segment's file missing (the roll syncs the directory before the
    // write is acknowledged, so nothing acknowledged was in it).
    let mut host = without(&segmented(), SEG_8);
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=-\nk3=4\nk4=10\nk5=11\nlen 4\n"
    );
    let ops = format!("{TINY}{}", put("k2", 7));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_6, SEG_7, SEG_8]);
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
    assert_eq!(
        stdout(&mut host, &read_old()),
        "k1=3\nk2=7\nk3=4\nk4=10\nk5=11\nlen 5\n"
    );
}

#[test]
fn a_crash_around_the_checkpoint_write_after_a_roll_leaves_a_protected_store_that_opens() {
    // A protected store of three records, one put more that rolls to a new
    // segment and signs the checkpoint, and a crash at every step of both.
    // Between the roll and the checkpoint the store is one record ahead of
    // its checkpoint, which open allows; it never refuses a store that only
    // crashed.
    let ops = format!(
        "{TINY}{}        let _ = io.println(\"ack 1\")\n",
        put("k4", 4)
    );
    let mut crashing = CrashHost::new(protected_without(&[]));
    let out = run(
        &program(&writing_protected(&ops)),
        &mut crashing,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "ack 1\ndone\n", "{out:#?}");
    let mut seen = HashSet::new();
    let mut checked = 0;
    crashing
        .into_recording()
        .for_each_crash(Tears::Half, |crash| {
            let n = acked(&crash.printed);
            let mut files = crash.fs.files_under("data");
            files.extend(
                crash
                    .fs
                    .files_under("cp")
                    .into_iter()
                    .map(|(k, v)| (format!("cp/{k}"), v)),
            );
            if !seen.insert((n, files)) {
                return;
            }
            checked += 1;
            let mut host = copy(&crash.fs);
            let read = run(
                &program(&read_protected()),
                &mut host,
                &["prog.osk".to_string()],
            );
            let state = read.stdout;
            let before = P_STATE.to_string();
            let after = "k1=1\nk2=2\nk3=3\nk4=4\nk5=-\nlen 4\n".to_string();
            let allowed = if n == 1 {
                vec![after]
            } else {
                vec![before, after]
            };
            assert!(
                allowed.contains(&state),
                "after {}: acknowledged {n}, read\n{state}",
                crash.describe()
            );
            // The writer opens it too, and takes the next write.
            let wrote = run(
                &program(&writing_protected(&put("k5", 5))),
                &mut host,
                &["prog.osk".to_string()],
            );
            assert_eq!(
                wrote.stdout,
                "done\n",
                "after {}: {wrote:#?}",
                crash.describe()
            );
        });
    assert!(checked >= 5, "{checked}");
}
