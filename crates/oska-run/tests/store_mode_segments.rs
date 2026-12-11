// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s modes meet the work of spec #1045 (ADR 0054, ADR 0055): an
//! Authenticated or a Plain store rolls its log into segments and takes a
//! snapshot of many lines, compressed or not, as a Sealed store does; a
//! compressed snapshot is one line for each unit and a store opened on demand
//! reads a record out of such a line; `merge` and the open on demand are
//! Sealed only, and a plaintext store is refused them with the typed error
//! `S0033` and nothing is written. The programs are Oska programs; each also
//! runs natively on Linux and must print the same (`common/mod.rs`).
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::run_differential;
use oska_run::{run, FakeHost};
use std::sync::Mutex;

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

fn capability(fs: Fs) -> Option<store.CheckpointCapability> {{
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}}

fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = Secret.new("segment key".to_bytes())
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

/// A session in `mode` that runs `ops` (statements on `st`) and prints
/// `done`, or the error's code.
fn session(mode: &str, ops: &str) -> String {
    program(&format!(
        r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.code())?
    }}"#
    ))
}

/// A session in `mode` whose closure ends in `last`, an expression of type
/// `String` over `st`, which it prints.
fn session_last(mode: &str, last: &str) -> String {
    program(&format!(
        r#"    let r = store.open_with_mode(read, dir, key, codec, cp, store.StoreMode.{mode}, |s: store.Store<Item>| {{
        var st = s
        {last}
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.code())?
    }}"#
    ))
}

/// A session of the open on demand, which only a Sealed store has.
fn session_large(ops: &str) -> String {
    program(&format!(
        r#"    let r = store.open_large(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{ops}
        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.code())?
    }}"#
    ))
}

/// `n` records `k1`.. each in a batch of its own (a batch is one record and
/// one signature, so the store is cheap to build, and each is one record to
/// roll a segment on).
fn batches(n: usize) -> String {
    let mut ops = String::new();
    for k in 1..=n {
        ops.push_str(&format!(
            "        let _ = st.batch([store.Write.put(\"k{k}\", Item(name: \"k{k}\", qty: {k}))])\n"
        ));
    }
    ops
}

const TINY: &str = "        st.segment_after(1)\n";
const SNAPSHOT: &str = "        let _ = st.snapshot()\n";
const PACKED: &str = "        let _ = st.snapshot_compressed()\n";
const NO_POLICY: &str = "        st.snapshot_after(0, 0)\n";

const READ_ALL: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            let n = rd.len()
            io.println("opened: {how} len {n}")?
            for name in ["k1", "k2", "k5", "k6"] {
                match rd.get(name) {
                    Some(item) => {
                        let q = item.qty
                        io.println("{name}={q}")?
                    }
                    None => io.println("{name}=-")?
                }
            }
        }
        Err(e) => io.println(e.code())?
    }"#;

const READ_LARGE: &str = r#"    match store.read_large_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            let n = rd.len()
            io.println("opened: {how} len {n}")?
            for name in ["k1", "k2", "k5", "k6"] {
                match rd.try_get(name) {
                    Ok(Some(item)) => {
                        let q = item.qty
                        io.println("{name}={q}")?
                    }
                    Ok(None) => io.println("{name}=-")?
                    Err(e) => io.println(e.code())?
                }
            }
        }
        Err(e) => io.println(e.code())?
    }"#;

const READ_MESSAGE: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            let how = rd.opened()
            io.println("opened: {how}")?
        }
        Err(e) => io.println(e.message())?
    }"#;

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => io.println(e.code())?
    }"#;

const VERIFY: &str = r#"    match store.verify(read, key) {
        Ok(report) => io.println(json.encode(report.to_json()))?
        Err(e) => io.println(e.code())?
    }"#;

/// What a program prints, run on the interpreter.
fn stdout(host: &mut FakeHost, src: &str) -> String {
    let out = run(src, host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout
}

/// What a program prints, run on the interpreter and natively: the two must
/// print the same.
fn stdout_both(host: &mut FakeHost, src: &str) -> String {
    let out = run_differential(host, src, &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{out:#?}"
    );
    out.stdout
}

/// What a body of statements (`READ_ALL` and the others) prints.
fn show(host: &mut FakeHost, body: &str) -> String {
    stdout(host, &program(body))
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// The files of the store of a host: every file under `data`, sorted by
/// name, with its text.
fn files(host: &FakeHost) -> Vec<(String, String)> {
    host.files_under("data").into_iter().collect()
}

fn segments(host: &FakeHost) -> Vec<String> {
    files(host)
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| name == "log" || name.starts_with("log."))
        .filter(|name| !name.ends_with(".tmp"))
        .collect()
}

/// A store of `mode` written by `ops`, built once per distinct (mode, ops):
/// every commit signs, which is slow in the interpreter, so the files are
/// copied into a fresh host for every test that starts from it.
fn built(mode: &str, ops: &str) -> FakeHost {
    type Files = Vec<(String, String)>;
    static BUILT: Mutex<Vec<((String, String), Files)>> = Mutex::new(Vec::new());
    let mut cache = BUILT.lock().expect("the cache");
    let want = (mode.to_string(), ops.to_string());
    let found = cache
        .iter()
        .find(|(made, _)| *made == want)
        .map(|(_, f)| f.clone());
    let made = found.unwrap_or_else(|| {
        let mut host = world();
        assert_eq!(stdout(&mut host, &session(mode, ops)), "done\n");
        let mut all = files(&host);
        all.push((
            "../cp/checkpoint".to_string(),
            host.file("cp/checkpoint")
                .expect("the checkpoint")
                .to_string(),
        ));
        cache.push((want, all.clone()));
        all
    });
    drop(cache);
    let mut host = world();
    for (name, text) in made {
        let path = match name.strip_prefix("../") {
            Some(rest) => rest.to_string(),
            None => format!("data/{name}"),
        };
        host = host.with_file(&path, &text);
    }
    host
}

// ---- segments ------------------------------------------------------------------------------

#[test]
fn an_authenticated_and_a_plain_store_roll_into_segments_and_read_back_as_one_log() {
    for mode in ["Authenticated", "Plain"] {
        let ops = format!("{TINY}{NO_POLICY}{}", batches(6));
        let mut host = built(mode, &ops);
        let segs = segments(&host);
        assert!(segs.len() >= 4, "{mode}: {segs:?}");
        // Every segment is in the clear: a record is JSON after its header.
        for (name, text) in files(&host) {
            if segs.contains(&name) {
                assert!(text.contains("\"op\":\"batch\"") || text.contains("\"op\":\"tag\""));
                assert!(text.contains(&format!("\"mode\":\"{}\"", mode.to_lowercase())));
            }
        }
        let both = stdout_both(&mut host, &program(READ_ALL));
        assert_eq!(
            both, "opened: log len 6\nk1=1\nk2=2\nk5=5\nk6=6\n",
            "{mode}"
        );
        let report = show(&mut host, VERIFY);
        assert!(report.contains("\"ok\":true"), "{mode}: {report}");
        // A writer goes on from the last segment's chain.
        assert_eq!(
            stdout(&mut host, &session(mode, &batches(1))),
            "done\n",
            "{mode}"
        );
        let described = show(&mut host, DESCRIBE);
        assert!(
            described.contains(&format!("\"mode\":\"{}\"", mode.to_lowercase())),
            "{described}"
        );
    }
}

#[test]
fn an_authenticated_store_ends_a_session_with_a_tag_in_the_last_segment() {
    let ops = format!("{TINY}{NO_POLICY}{}", batches(4));
    let host = built("Authenticated", &ops);
    let segs = segments(&host);
    assert!(segs.len() >= 3, "{segs:?}");
    let last = files(&host)
        .into_iter()
        .find(|(name, _)| name == segs.last().expect("a segment"))
        .expect("the last segment")
        .1;
    assert!(last.contains("\"op\":\"tag\""), "{last}");
}

// ---- merge and the open on demand are Sealed only ----------------------------------------------

#[test]
fn merge_of_a_plaintext_store_is_refused_with_a_typed_error_and_writes_nothing() {
    for mode in ["Authenticated", "Plain"] {
        let ops = format!("{TINY}{NO_POLICY}{}", batches(6));
        let mut host = built(mode, &ops);
        let before = files(&host);
        let last = "match st.merge() {\n            Ok(_) => \"merged\"\n            Err(e) => e.code()\n        }";
        let out = stdout(&mut host, &session_last(mode, last));
        assert_eq!(out, "S0033\n", "{mode}");
        // Nothing was written but what a session that wrote nothing writes:
        // the segments are as they were. (An Authenticated store appends no
        // tag, as the session wrote no record.)
        assert_eq!(files(&host), before, "{mode}");
    }
}

#[test]
fn the_open_on_demand_refuses_a_plaintext_store_with_a_typed_error() {
    for mode in ["Authenticated", "Plain"] {
        let ops = format!("{TINY}{NO_POLICY}{}", batches(3));
        let mut host = built(mode, &ops);
        let before = files(&host);
        assert_eq!(stdout(&mut host, &session_large("")), "S0033\n", "{mode}");
        assert_eq!(show(&mut host, READ_LARGE), "S0033\n", "{mode}");
        assert_eq!(files(&host), before, "{mode}");
        // `open` still reads it.
        assert!(show(&mut host, READ_ALL).starts_with("opened: log len 3\n"));
    }
}

#[test]
fn a_skip_line_in_the_log_of_a_plaintext_store_is_corrupt() {
    // A skip line is written by a merge and sealed; in a plaintext log it is
    // an edit. Name a skip in a record's header: the log is refused.
    let ops = format!("{TINY}{NO_POLICY}{}", batches(3));
    let host = built("Plain", &ops);
    let segs = segments(&host);
    let last = segs.last().expect("a segment").clone();
    let text = host.file(&format!("data/{last}")).expect("segment");
    let forged = text.replacen("\"seq\":", "\"skip\":9,\"seq\":", 1);
    assert_ne!(forged, text);
    let mut changed =
        FakeHost::from_world(host.world()).with_file(&format!("data/{last}"), &forged);
    let out = show(&mut changed, READ_ALL);
    assert!(
        out.starts_with("S0002") || out.starts_with("S0003"),
        "{out}"
    );
}

// ---- the snapshot of many lines, in every mode ------------------------------------------------

#[test]
fn a_plaintext_store_takes_a_snapshot_of_many_lines_and_opens_from_it() {
    for mode in ["Authenticated", "Plain"] {
        let ops = format!("{TINY}{NO_POLICY}{}{SNAPSHOT}{}", batches(6), batches(1));
        let mut host = built(mode, &ops);
        // The snapshot is sealed whatever the mode: its lines hold no key in
        // the clear. It is a line for the count and one for each record.
        let snap = host.file("data/snapshot").expect("the snapshot");
        assert_eq!(snap.lines().count(), 1 + 6, "{mode}");
        assert!(!snap.contains("\"qty\""), "{mode}");
        assert!(
            show(&mut host, READ_ALL).starts_with("opened: snapshot len 6\nk1=1\n"),
            "{mode}"
        );
        let report = show(&mut host, VERIFY);
        assert!(report.contains("\"ok\":true"), "{mode}: {report}");
    }
}

#[test]
fn a_compressed_snapshot_is_one_line_for_each_unit_in_every_mode() {
    for mode in ["Sealed", "Authenticated", "Plain"] {
        let ops = format!("{NO_POLICY}{}{PACKED}", batches(6));
        let mut host = built(mode, &ops);
        // The records have one label, so one unit: the count line and the
        // unit's line.
        let snap = host.file("data/snapshot").expect("the snapshot");
        assert_eq!(snap.lines().count(), 2, "{mode}: {snap}");
        assert_eq!(
            show(&mut host, READ_ALL),
            "opened: snapshot len 6\nk1=1\nk2=2\nk5=5\nk6=6\n",
            "{mode}"
        );
        let report = show(&mut host, VERIFY);
        assert!(report.contains("\"ok\":true"), "{mode}: {report}");
        // A later plain snapshot replaces it.
        assert_eq!(stdout(&mut host, &session(mode, SNAPSHOT)), "done\n");
        let snap = host.file("data/snapshot").expect("the snapshot");
        assert_eq!(snap.lines().count(), 1 + 6, "{mode}");
    }
}

#[test]
fn a_unit_line_that_is_changed_damages_the_snapshot_at_its_line() {
    let ops = format!("{NO_POLICY}{}{PACKED}", batches(6));
    let host = built("Sealed", &ops);
    let snap = host.file("data/snapshot").expect("the snapshot");
    let mut lines: Vec<String> = snap.lines().map(str::to_string).collect();
    // Change a character of the unit line (line 2), so its hash fails.
    let flipped = if lines[1].ends_with('0') { '1' } else { '0' };
    let len = lines[1].len();
    lines[1].replace_range(len - 1.., &flipped.to_string());
    let mut damaged = FakeHost::from_world(host.world())
        .with_file("data/snapshot", &format!("{}\n", lines.join("\n")));
    // The snapshot is damaged at its unit line, and the log, whose front the
    // snapshot dropped, cannot stand in for it: a typed error that names the
    // line.
    let out = show(&mut damaged, READ_MESSAGE);
    assert!(
        out.starts_with("store: corrupt snapshot: line 2: "),
        "{out}"
    );
    assert_eq!(show(&mut damaged, READ_ALL), "S0032\n");
}

#[test]
fn a_compressed_snapshot_is_read_on_demand_one_unit_line_for_a_record() {
    let ops = format!("{NO_POLICY}{}{PACKED}", batches(6));
    let mut host = built("Sealed", &ops);
    assert_eq!(
        show(&mut host, READ_LARGE),
        "opened: snapshot len 6\nk1=1\nk2=2\nk5=5\nk6=6\n"
    );
    // An open on demand that writes: a record and a compressed snapshot, and
    // the records read from the new unit lines.
    let ops = "        let _ = st.put(\"k7\", Item(name: \"k7\", qty: 7))\n        let _ = st.snapshot_compressed()\n";
    assert_eq!(stdout(&mut host, &session_large(ops)), "done\n");
    let snap = host.file("data/snapshot").expect("the snapshot");
    assert_eq!(snap.lines().count(), 2);
    assert_eq!(
        show(&mut host, READ_LARGE),
        "opened: snapshot len 7\nk1=1\nk2=2\nk5=5\nk6=6\n"
    );
}
