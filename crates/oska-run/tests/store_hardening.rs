// SPDX-License-Identifier: Apache-2.0
//! Four more attacks on `std.store` (spec #1043, tickets #1052 to #1055),
//! each from a different side, all on the interpreter over a `FakeHost`:
//!
//! - an I/O error injected at every file operation of a run: it ends in a
//!   typed error (`S0001`) and a store that holds every acknowledged write;
//! - a seeded model test: random puts, deletes, snapshots and reopens agree
//!   with a model of a map, and a failure prints its seed;
//! - a file fuzzer: random byte flips, cuts and splices of the log and the
//!   snapshot end in a typed error or in a store that holds a prefix of
//!   the history, never in a read that no history gives;
//! - a mutation of the directory sync: with the syncs left out, the crash
//!   sweep loses an acknowledged write, so the sweep can fail.
//!
//! Seeds: `OSKA_STORE_SEEDS=<n>` runs `n` seeds of the model and fuzz
//! tests (the defaults keep a test run short), and
//! `OSKA_STORE_SEED=<s>` runs only seed `s`, to replay a failure.
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

use oska_run::{run, CrashHost, FakeHost, Tears};

const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

const CAPABILITY: &str = r#"fn capability(fs: Fs) -> Option<store.CheckpointCapability> {
    let seed = Secret.new(Bytes.from_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap_or(Bytes.new()))
    let signer = ed25519.SigningKey.from_seed(seed)?
    Some(store.CheckpointCapability.new(fs.read_only().restrict_to("/cp"), fs.write_only().restrict_to("/cp"), signer))
}

"#;

/// `main` with `io`, `read` and `dir` on `/data`, `key` and an untrusted
/// codec for `Item`; `body` runs inside it.
///
/// The checkpoint capability `cp` costs an Ed25519 key derivation in the
/// interpreter each time a program runs, so it is made only for a body that
/// uses it (a `legacy` body does not).
fn program(body: &str) -> String {
    let uses_cp = body.contains(", cp");
    let ed25519 = if uses_cp { "use std.ed25519\n" } else { "" };
    let capability = if uses_cp { CAPABILITY } else { "" };
    let cp = if uses_cp {
        "    let cp = match capability(fs) {
        Some(c) => c
        None => {
            return Ok(())
        }
    }
"
    } else {
        ""
    };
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

{capability}fn main(io: Stdout, fs: Fs) -> Result<(), IoError> {{
    let read = fs.read_only().restrict_to("/data")
    let dir = fs.write_only().restrict_to("/data")
    let key = {KEY}
{cp}    let codec = store.Codec.new(to_value, from_value)
{body}
    Ok(())
}}
"#
    )
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

fn args() -> Vec<String> {
    vec!["prog.osk".to_string()]
}

fn printed(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &args());
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// One write of a history.
#[derive(Clone, Debug)]
enum Op {
    Put(usize, i64),
    Delete(usize),
    Snapshot,
}

const KEYS: usize = 5;

/// The statements of `ops` in a `store.open` body. Each acknowledged write
/// prints `ack`, a snapshot `snapshot`, a failure its code and the step, and
/// the first failure stops the rest, as a program that handles the error
/// would.
fn steps(ops: &[Op]) -> String {
    let mut text = String::from("        var alive = true\n");
    for (i, op) in ops.iter().enumerate() {
        let (call, ack) = match op {
            Op::Put(k, v) => (
                format!("st.put(\"k{k}\", Item(name: \"k{k}\", qty: {v}))"),
                "ack",
            ),
            Op::Delete(k) => (format!("st.delete(\"k{k}\")"), "ack"),
            Op::Snapshot => ("st.snapshot()".to_string(), "snapshot"),
        };
        text.push_str(&format!(
            "        if alive {{\n            match {call} {{\n                Ok(_) => {{\n                    let _ = io.println(\"{ack}\")\n                }}\n                Err(e) => {{\n                    alive = false\n                    let code = e.code()\n                    let _ = io.println(\"{i} {{code}}\")\n                }}\n            }}\n        }}\n"
        ));
    }
    text
}

/// A program that opens for writing and runs `ops`, printing what `steps`
/// says, and the error of the open itself.
fn writer(ops: &[Op]) -> String {
    let steps = if ops.is_empty() {
        String::new()
    } else {
        steps(ops)
    };
    format!(
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {{
        var st = s
{steps}        "done"
    }})
    match r {{
        Ok(text) => io.println(text)?
        Err(e) => {{
            let code = e.code()
            io.println("open {{code}}")?
        }}
    }}"#
    )
}

/// What the store holds, as the keys `k0` to `k4` and the scan order,
/// one line each, or the error code.
const SHOW: &str = r#"    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            match rd.scan(store.Query.all(), 1000) {
                Ok(rows) => {
                    for row in rows {
                        let q = row.value.qty
                        io.println("{row.key}={q}")?
                    }
                    let n = rd.len()
                    io.println("len {n}")?
                }
                Err(e) => {
                    let code = e.code()
                    io.println("scan {code}")?
                }
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("read {code}")?
        }
    }"#;

/// A model of the store: the live records in the order they were first
/// written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Model {
    rows: Vec<(usize, i64)>,
}

impl Model {
    fn apply(&mut self, op: &Op) {
        match op {
            Op::Put(k, v) => match self.rows.iter_mut().find(|(key, _)| key == k) {
                Some(row) => row.1 = *v,
                None => self.rows.push((*k, *v)),
            },
            Op::Delete(k) => self.rows.retain(|(key, _)| key != k),
            Op::Snapshot => {}
        }
    }

    /// What `SHOW` prints for this model.
    fn shown(&self) -> String {
        let mut out: String = self
            .rows
            .iter()
            .map(|(k, v)| format!("k{k}={v}\n"))
            .collect();
        out.push_str(&format!("len {}\n", self.rows.len()));
        out
    }
}

/// The model after each prefix of the writes in `ops`: `[0]` is empty.
fn prefixes(ops: &[Op]) -> Vec<Model> {
    prefixes_from(&Model::default(), ops)
}

/// The same, from a store that already holds `base`.
fn prefixes_from(base: &Model, ops: &[Op]) -> Vec<Model> {
    let mut model = base.clone();
    let mut out = vec![model.clone()];
    for op in ops {
        if !matches!(op, Op::Snapshot) {
            model.apply(op);
            out.push(model.clone());
        }
    }
    out
}

/// A small, fast, seeded generator (SplitMix64), so a failing seed replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The seeds to run: `OSKA_STORE_SEED`, else `0..OSKA_STORE_SEEDS`, else
/// `0..default`.
fn seeds(default: u64) -> std::ops::Range<u64> {
    if let Some(seed) = std::env::var("OSKA_STORE_SEED")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
    {
        return seed..seed + 1;
    }
    let n = std::env::var("OSKA_STORE_SEEDS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(default);
    0..n
}

fn random_op(rng: &mut Rng) -> Op {
    match rng.below(10) {
        0..=4 => Op::Put(rng.below(KEYS), (rng.below(90) + 1) as i64),
        5..=7 => Op::Delete(rng.below(KEYS)),
        _ => Op::Snapshot,
    }
}

// ---- #1052: an I/O error at every file operation --------------------------------------

/// Two puts, a delete, a snapshot and a put: every kind of write.
fn io_history() -> Vec<Op> {
    vec![
        Op::Put(1, 1),
        Op::Put(2, 2),
        Op::Delete(1),
        Op::Snapshot,
        Op::Put(3, 3),
    ]
}

/// How many acknowledged writes a printed run shows (a snapshot is not a
/// write), and the failure it shows, if any: the step and the code.
fn outcome(stdout: &str) -> (usize, Option<String>) {
    let acked = stdout.lines().filter(|l| *l == "ack").count();
    let failure = stdout
        .lines()
        .find(|l| l.starts_with("open ") || l.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string);
    (acked, failure)
}

#[test]
fn an_io_error_at_every_file_operation_ends_in_a_typed_error_and_no_lost_write() {
    let ops = io_history();
    let history = prefixes_from(&old_model(), &ops);
    let body = legacy(&writer(&ops));

    // The run with no failure: how many file operations it makes.
    let mut clean = CrashHost::new(old_world());
    let out = run(&program(&body), &mut clean, &args());
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let total = clean.operations();
    assert!(total > 15, "the run makes many file operations: {total}");

    let mut typed = 0;
    let mut shown_after = std::collections::HashMap::new();
    for n in 0..total {
        let mut host = CrashHost::new(old_world()).failing_at(n);
        let out = run(&program(&body), &mut host, &args());
        assert!(
            out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
            "failing operation {n}: {out:#?}"
        );
        let (acked, failure) = outcome(&out.stdout);
        // The error is typed: an `S0001`, never a panic or a lost message.
        let failure =
            failure.unwrap_or_else(|| panic!("operation {n} failed silently:\n{}", out.stdout));
        assert!(failure.ends_with("S0001"), "operation {n}: {failure}");
        typed += 1;
        // No acknowledged write is lost, and nothing else appears: the
        // store holds what was acknowledged, or that and the write that
        // failed (it may or may not have reached the file).
        // The read depends only on the files, and many failures leave the
        // same ones: each distinct set is read once.
        let mut after = FakeHost::from_world(host.fs().world());
        let files = (after.files_under("data"), after.files_under("cp"));
        let shown = shown_after
            .entry(files)
            .or_insert_with(|| printed(&mut after, &legacy(SHOW)))
            .clone();
        // The failed write is the next one, unless the failure was in the
        // open, or in the snapshot (which writes no record).
        let step = failure
            .split_once(' ')
            .and_then(|(i, _)| i.parse::<usize>().ok());
        let may_have_landed = step.is_some_and(|i| !matches!(ops[i], Op::Snapshot));
        let allowed = if may_have_landed {
            vec![&history[acked], &history[acked + 1]]
        } else {
            vec![&history[acked]]
        };
        assert!(
            allowed.iter().any(|m| m.shown() == shown),
            "operation {n}: acknowledged {acked}, but the store holds\n{shown}\nafter:\n{}",
            out.stdout
        );
    }
    assert_eq!(typed, total);
}

/// The same for reads: an error while opening a store that has a log and a
/// snapshot is a typed error, or an open that still gives the right store
/// (an unreadable snapshot falls back to a log that starts at record 1).
#[test]
fn an_io_error_at_every_file_operation_of_a_read_is_typed_or_harmless() {
    let ops = [Op::Put(1, 1), Op::Put(2, 2), Op::Snapshot, Op::Put(3, 3)];
    let mut built = world();
    assert_eq!(
        printed(&mut built, &writer(&ops)),
        "ack\nack\nsnapshot\nack\ndone\n"
    );
    let full = prefixes(&ops).last().expect("a model").shown();
    let mut clean = CrashHost::new(FakeHost::from_world(built.world()));
    run(&program(SHOW), &mut clean, &args());
    let total = clean.operations();
    assert!(total >= 3, "{total}");
    for n in 0..total {
        let mut host = CrashHost::new(FakeHost::from_world(built.world())).failing_at(n);
        let out = run(&program(SHOW), &mut host, &args());
        assert!(
            out.panic.is_none() && out.exit_code == 0,
            "failing read {n}: {out:#?}"
        );
        let typed = out.stdout.starts_with("read S000") || out.stdout.starts_with("scan S000");
        assert!(
            typed || out.stdout == full,
            "failing read {n} gave a wrong store:\n{}",
            out.stdout
        );
    }
}

// ---- #1055: a directory sync left out ---------------------------------------------------

/// The crash sweep: run `ops` on a store, crash after every step, recover,
/// and count the crashes that recover to a store that lost an acknowledged
/// write or holds one that no prefix gives. `protected` runs it on a new
/// store with a checkpoint, otherwise on `old_world` (see above).
fn crashes_that_lose_a_write(ops: &[Op], skip_dir_sync: bool, protected: bool) -> (usize, usize) {
    let (start, base) = if protected {
        (world(), Model::default())
    } else {
        (old_world(), old_model())
    };
    let shape = |body: &str| {
        if protected {
            body.to_string()
        } else {
            legacy(body)
        }
    };
    let history = prefixes_from(&base, ops);
    let body = shape(&writer(ops));
    let mut host = CrashHost::new(start);
    if skip_dir_sync {
        host = host.without_dir_sync();
    }
    let out = run(&program(&body), &mut host, &args());
    assert_eq!(out.exit_code, 0, "{out:#?}");
    let recording = host.into_recording();
    let mut crashes = 0;
    let mut lost = 0;
    let mut seen = std::collections::HashSet::new();
    recording.for_each_crash(Tears::Half, |crash| {
        crashes += 1;
        let acked = crash.printed.iter().filter(|l| l.trim() == "ack").count();
        let mut fs = FakeHost::from_world(crash.fs.world());
        // Crash points that leave the same files and the same acknowledged
        // writes recover alike: one case each.
        if !seen.insert((acked, fs.files_under("data"), fs.files_under("cp"))) {
            return;
        }
        // Recover as a writer would, then read: one program, so the
        // program is checked and the checkpoint key derived once.
        let both = printed(&mut fs, &shape(&format!("{}\n{SHOW}", writer(&[]))));
        let (reopened, shown) = both.split_once('\n').expect("the reopen's line");
        let ok =
            !reopened.starts_with("open ") && history[acked..].iter().any(|m| m.shown() == shown);
        if !ok {
            lost += 1;
        }
    });
    (crashes, lost)
}

#[test]
fn the_crash_sweep_passes_with_the_directory_syncs_and_fails_without_them() {
    let ops = io_history();
    let (crashes, lost) = crashes_that_lose_a_write(&ops, false, false);
    assert!(crashes > 20, "{crashes}");
    assert_eq!(
        lost, 0,
        "with the syncs, no crash loses an acknowledged write"
    );

    let (crashes, lost) = crashes_that_lose_a_write(&ops, true, false);
    assert!(crashes > 20, "{crashes}");
    assert!(
        lost > 0,
        "with every directory sync left out, some crash must lose an acknowledged \
         write, or the sweep cannot tell that the syncs are there ({crashes} crashes)"
    );
}

/// The same sweep on a new store with a checkpoint, over two puts: a crash
/// anywhere, creation and both commits included, recovers to a store that
/// holds every acknowledged write and, once a writer has reopened it, reads
/// under the checkpoint. A short history, because every step signs and
/// verifies.
#[test]
fn the_crash_sweep_on_a_store_with_a_checkpoint_loses_no_acknowledged_write() {
    let ops = [Op::Put(1, 1), Op::Put(2, 2)];
    let (crashes, lost) = crashes_that_lose_a_write(&ops, false, true);
    assert!(crashes > 10, "{crashes}");
    assert_eq!(lost, 0, "no crash loses an acknowledged write");
}

// ---- #1053: a seeded model test ---------------------------------------------------------

#[test]
fn random_puts_deletes_snapshots_and_reopens_agree_with_a_model() {
    for seed in seeds(8) {
        let mut rng = Rng(seed);
        let mut host = old_world();
        let mut model = old_model();
        let mut history: Vec<Op> = Vec::new();
        for session in 0..4 {
            let ops: Vec<Op> = (0..rng.below(8) + 2).map(|_| random_op(&mut rng)).collect();
            // The session and the reopen's read are one program: the files
            // the session leaves are what the read starts from.
            let both = printed(&mut host, &legacy(&format!("{}\n{SHOW}", writer(&ops))));
            let expected: String = ops
                .iter()
                .map(|op| match op {
                    Op::Snapshot => "snapshot\n",
                    _ => "ack\n",
                })
                .collect::<String>()
                + "done\n";
            history.extend(ops.iter().cloned());
            let (out, shown) = both.split_at(expected.len().min(both.len()));
            assert_eq!(out, expected, "seed {seed}, session {session}: {history:?}");
            for op in &ops {
                model.apply(op);
            }
            assert_eq!(
                shown,
                model.shown(),
                "seed {seed}, session {session}: the store differs from the model after {history:?} \
                 (replay with OSKA_STORE_SEED={seed})"
            );
        }
    }
}

// ---- #1054: a file fuzzer ---------------------------------------------------------------

/// The history that the fuzzer damages: it has a snapshot in the middle, so
/// both files matter.
fn fuzz_history() -> Vec<Op> {
    vec![
        Op::Put(1, 1),
        Op::Put(2, 2),
        Op::Put(3, 3),
        Op::Delete(1),
        Op::Snapshot,
        Op::Put(4, 4),
        Op::Put(2, 22),
    ]
}

/// A damaged copy of `text`: bytes flipped, the text cut, or a stretch
/// removed or copied to another place (a splice).
fn damaged(rng: &mut Rng, text: &str, other: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    if bytes.is_empty() {
        return String::new();
    }
    match rng.below(5) {
        0 => {
            // Flip one bit of one byte.
            let at = rng.below(bytes.len());
            bytes[at] ^= 1 << rng.below(7);
        }
        1 => {
            // Replace one byte with another hex digit or a letter.
            let at = rng.below(bytes.len());
            bytes[at] = b"0123456789abcdefxyz \n"[rng.below(21)];
        }
        2 => {
            // Cut at a random place.
            bytes.truncate(rng.below(bytes.len()));
        }
        3 => {
            // Remove a stretch.
            let from = rng.below(bytes.len());
            let to = (from + 1 + rng.below(40)).min(bytes.len());
            bytes.drain(from..to);
        }
        _ => {
            // Splice in a stretch of the other file at a random place.
            let src = other.as_bytes();
            if !src.is_empty() {
                let from = rng.below(src.len());
                let to = (from + 1 + rng.below(60)).min(src.len());
                let at = rng.below(bytes.len() + 1);
                let piece = src[from..to].to_vec();
                bytes.splice(at..at, piece);
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Print the verify report's code and the read: what each says.
const VERIFY_AND_SHOW: &str = r#"    match store.verify(read, key) {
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
    }
    match store.read_protected(read, key, codec, cp) {
        Ok(rd) => {
            match rd.scan(store.Query.all(), 1000) {
                Ok(rows) => {
                    for row in rows {
                        let q = row.value.qty
                        io.println("{row.key}={q}")?
                    }
                    let n = rd.len()
                    io.println("len {n}")?
                }
                Err(e) => {
                    let code = e.code()
                    io.println("scan {code}")?
                }
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("read {code}")?
        }
    }"#;

#[test]
fn damaged_files_end_in_a_typed_error_or_a_store_that_some_history_gives() {
    let ops = fuzz_history();
    let history = prefixes(&ops);
    // Built with a checkpoint, then run as a store made before checkpoints:
    // a cut at a record boundary is a valid shorter history there, which
    // the fuzz accepts as a prefix; the checkpoint refuses it in
    // `a_log_cut_at_a_record_boundary_is_refused_with_a_checkpoint`.
    let mut protected = world();
    assert_eq!(printed(&mut protected, &writer(&ops)).lines().count(), 8);
    let log = protected.file("data/log").expect("log").to_string();
    let snapshot = protected
        .file("data/snapshot")
        .expect("snapshot")
        .to_string();
    let built = world()
        .with_file("data/log", &log)
        .with_file("data/snapshot", &snapshot);
    let mut typed = 0;
    let mut good = 0;
    let rounds = seeds(40);
    for seed in rounds {
        let mut rng = Rng(seed ^ 0xF00D);
        let mut host = FakeHost::from_world(built.world());
        let which = rng.below(3);
        if which != 1 {
            let bad = damaged(&mut rng, &log, &snapshot);
            host = host.with_file("data/log", &bad);
        }
        if which != 0 {
            let bad = damaged(&mut rng, &snapshot, &log);
            host = host.with_file("data/snapshot", &bad);
        }
        let out = printed(&mut host, &legacy(VERIFY_AND_SHOW));
        let (verify, read) = out.split_once('\n').expect("two parts");
        let context = format!("seed {seed} (replay with OSKA_STORE_SEED={seed}):\n{out}");
        if read.starts_with("read S00") || read.starts_with("scan S00") {
            // A typed error, with the code of a damage.
            assert!(
                read.starts_with("read S0002")
                    || read.starts_with("read S0003")
                    || read.starts_with("read S0004")
                    || read.starts_with("read S0005"),
                "{context}"
            );
            typed += 1;
            // `verify` agrees that something is wrong.
            assert!(verify != "verify ok", "{context}");
        } else {
            // A read that worked shows a store that some prefix of the
            // history gives, never a mixture.
            assert!(
                history.iter().any(|m| m.shown() == read),
                "{context}wrong read, no prefix of the history gives it"
            );
            good += 1;
        }
        // A store that verifies is a store that reads.
        if verify == "verify ok" {
            assert!(
                history.iter().any(|m| m.shown() == read),
                "{context}verified, but does not read as a prefix"
            );
        } else {
            assert!(
                verify.starts_with("verify S000"),
                "{context}verify gave no code"
            );
        }
    }
    if std::env::var("OSKA_STORE_SEED").is_err() {
        assert!(typed > 0 && good > 0, "typed {typed}, good {good}");
    }
}

// ---- a record over the limit ------------------------------------------------------------

/// A record too large for `json.parse` to read back is refused when it is
/// written, not found unreadable on the next open (`S0008`).
#[test]
fn a_record_over_the_read_limit_is_refused_before_it_is_written() {
    let mut host = world();
    let out = printed(
        &mut host,
        r#"    let r = store.open(read, dir, key, codec, cp, |s: store.Store<Item>| {
        var st = s
        let _ = st.put("small", Item(name: "ok", qty: 1))
        let big = "x".repeat(9000000)
        var said = ""
        match st.put("big", Item(name: big, qty: 2)) {
            Ok(_) => {
                said = "big stored"
            }
            Err(e) => {
                let code = e.code()
                let text = e.message()
                said = "{code} {text}"
            }
        }
        match st.snapshot() {
            Ok(_) => "{said}\nsnapshot ok"
            Err(e) => e.code()
        }
    })
    match r {
        Ok(text) => io.println(text)?
        Err(e) => io.println(e.code())?
    }"#,
    );
    assert!(
        out.starts_with("S0008 store: too large to read back: "),
        "{out}"
    );
    assert!(out.ends_with("snapshot ok\n"), "{out}");
    // The log holds the small record and nothing of the big one, and it
    // opens.
    let shown = printed(&mut host, SHOW);
    assert_eq!(shown, "small=1\nlen 1\n");
}

/// The gap that a signed checkpoint closes (spec #1044, ADR 0053): a log cut
/// exactly at a line break is a valid shorter history, so `verify`, which has
/// no checkpoint, calls it ok, but a reader that presents the checkpoint
/// capability refuses it. The store without a checkpoint still reads the
/// shorter history, as the guide says ("Crashes and damage").
#[test]
fn a_log_cut_at_a_record_boundary_is_refused_with_a_checkpoint() {
    let ops = [Op::Put(1, 1), Op::Put(2, 2), Op::Put(3, 3)];
    let mut built = world();
    printed(&mut built, &writer(&ops));
    let log = built.file("data/log").expect("log").to_string();
    let lines: Vec<&str> = log.lines().collect();
    for keep in 1..lines.len() {
        let cut = format!("{}\n", lines[..keep].join("\n"));
        let mut host = FakeHost::from_world(built.world()).with_file("data/log", &cut);
        let out = printed(&mut host, VERIFY_AND_SHOW);
        let (verify, read) = out.split_once('\n').expect("two parts");
        assert_eq!(verify, "verify ok", "verify has no checkpoint: {out}");
        assert_eq!(
            read, "read S0010\n",
            "the checkpoint refuses the cut {keep}: {out}"
        );
    }
}

/// `body` for a store made before checkpoints: the calls that need no
/// checkpoint capability.
fn legacy(body: &str) -> String {
    body.replace(
        "store.read_protected(read, key, codec, cp)",
        "store.read(read, key, codec)",
    )
    .replace(
        "store.open(read, dir, key, codec, cp, ",
        "store.open_unprotected(read, dir, key, codec, ",
    )
}

// ---- the sweeps run on a store with no checkpoint ---------------------------------------

// Every commit of a protected store signs a checkpoint and every open
// verifies one, which the interpreter does in some 0.3 s each. A sweep that
// recovers from hundreds of crashes would take an hour, and what it checks
// (a crash never loses an acknowledged write, an I/O error is typed, the
// store agrees with a model) does not depend on the checkpoint. These tests
// run on a store made before checkpoints (`fixtures/store_v0_log`: five
// records, key "hardening key") through `legacy`; the checkpoint has its own
// attacks and crash tests in `store_checkpoint.rs`, and one protected sweep
// below.

/// A store made before checkpoints, with five records.
fn old_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", include_str!("fixtures/store_v0_log/log"))
}

/// What `old_world` holds: k1 put 1, k2 put 2, k1 put 3, delete k2, k3 put 4.
fn old_model() -> Model {
    Model {
        rows: vec![(1, 3), (3, 4)],
    }
}

// ---- files written before the key schedule was cached (#1049) ---------------------------

/// Stores written by the build before spec #1043 (`dfe643f5`, which derived
/// every key from a fresh HKDF extract) open under this one, verify, and take
/// a write. The files are `fixtures/store_v0` (a snapshot at record 3 and the
/// log from record 4) and `fixtures/store_v0_log` (five records, no snapshot),
/// both under the key "hardening key". Caching the extract changes no byte.
#[test]
fn stores_written_before_the_cached_key_schedule_open_and_verify() {
    let with_snapshot = FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", include_str!("fixtures/store_v0/log"))
        .with_file("data/snapshot", include_str!("fixtures/store_v0/snapshot"));
    let log_only = FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", include_str!("fixtures/store_v0_log/log"));
    // k1 put 1, k2 put 2, k1 put 3, delete k2, (snapshot), k3 put 4.
    let expected = "k1=3\nk3=4\nlen 2\n";
    for (name, mut host) in [("snapshot", with_snapshot), ("log", log_only)] {
        let out = printed(&mut host, &legacy(VERIFY_AND_SHOW));
        assert_eq!(out, format!("verify ok\n{expected}"), "{name}: {out}");
        // The old store takes a write and reads it back.
        let wrote = printed(&mut host, &legacy(&writer(&[Op::Put(4, 9)])));
        assert_eq!(wrote, "ack\ndone\n", "{name}: {wrote}");
        let out = printed(&mut host, &legacy(VERIFY_AND_SHOW));
        assert_eq!(out, "verify ok\nk1=3\nk3=4\nk4=9\nlen 3\n", "{name}: {out}");
    }
}
