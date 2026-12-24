// SPDX-License-Identifier: Apache-2.0
//! Helpers shared by the `store_hardening` test files: the program they run, the worlds they build and the checks on files.
#![allow(
    dead_code,
    reason = "only some tests of a binary use each helper, so the rest read as dead code"
)]
#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "test code: a panic or a failed expect is a failed assertion"
)]

use oska_run::{run, CrashHost, FakeHost, Tears};

pub const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

pub const CAPABILITY: &str = r#"fn capability(fs: Fs) -> Option<store.CheckpointCapability> {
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
pub fn program(body: &str) -> String {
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

pub fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

pub fn args() -> Vec<String> {
    vec!["prog.osk".to_string()]
}

pub fn printed(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &args());
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// One write of a history.
#[derive(Clone, Debug)]
pub enum Op {
    Put(usize, i64),
    Delete(usize),
    Snapshot,
}

pub const KEYS: usize = 5;

/// The statements of `ops` in a `store.open` body. Each acknowledged write
/// prints `ack`, a snapshot `snapshot`, a failure its code and the step, and
/// the first failure stops the rest, as a program that handles the error
/// would.
pub fn steps(ops: &[Op]) -> String {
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
pub fn writer(ops: &[Op]) -> String {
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
pub const SHOW: &str = r#"    match store.read_protected(read, key, codec, cp) {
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
pub struct Model {
    pub rows: Vec<(usize, i64)>,
}

impl Model {
    pub fn apply(&mut self, op: &Op) {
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
    pub fn shown(&self) -> String {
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
pub fn prefixes(ops: &[Op]) -> Vec<Model> {
    prefixes_from(&Model::default(), ops)
}

/// The same, from a store that already holds `base`.
pub fn prefixes_from(base: &Model, ops: &[Op]) -> Vec<Model> {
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
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// The seeds to run: `OSKA_STORE_SEED`, else `0..OSKA_STORE_SEEDS`, else
/// `0..default`.
pub fn seeds(default: u64) -> std::ops::Range<u64> {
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

pub fn random_op(rng: &mut Rng) -> Op {
    match rng.below(10) {
        0..=4 => Op::Put(rng.below(KEYS), (rng.below(90) + 1) as i64),
        5..=7 => Op::Delete(rng.below(KEYS)),
        _ => Op::Snapshot,
    }
}

/// Two puts, a delete, a snapshot and a put: every kind of write.
pub fn io_history() -> Vec<Op> {
    vec![
        Op::Put(1, 1),
        Op::Put(2, 2),
        Op::Delete(1),
        Op::Snapshot,
        Op::Put(3, 3),
    ]
}

/// Print the verify report's code and the read: what each says.
pub const VERIFY_AND_SHOW: &str = r#"    match store.verify(read, key) {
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

/// `body` for a store made before checkpoints: the calls that need no
/// checkpoint capability.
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

/// A store made before checkpoints, with five records.
pub fn old_world() -> FakeHost {
    FakeHost::new()
        .with_dir("data")
        .with_dir("cp")
        .with_file("data/log", include_str!("../fixtures/store_v0_log/log"))
}

/// What `old_world` holds: k1 put 1, k2 put 2, k1 put 3, delete k2, k3 put 4.
pub fn old_model() -> Model {
    Model {
        rows: vec![(1, 3), (3, 4)],
    }
}

/// The crash sweep: run `ops` on a store, crash after every step, recover,
/// and count the crashes that recover to a store that lost an acknowledged
/// write or holds one that no prefix gives. `protected` runs it on a new
/// store with a checkpoint, otherwise on `old_world` (see above).
pub fn crashes_that_lose_a_write(
    ops: &[Op],
    skip_dir_sync: bool,
    protected: bool,
) -> (usize, usize) {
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
