// SPDX-License-Identifier: Apache-2.0
//! `std.store`'s hint files (#1098, spec #1045, ADR 0054): beside each closed
//! segment the writer keeps `hint.<first record>`, sealed under the store's
//! key, with what the segment left of each key (where its record's line is,
//! its hash and its label) and no value, so that a store opened with
//! `open_large` or `read_large` need not read the segment. The hint is a
//! cache and never decides: open uses it only when it opens under the key,
//! is the segment's size and starts and ends with the segment's first and last
//! record (which open reads in full), and links to the log around it, and it is
//! otherwise ignored and rebuilt. These tests show:
//!
//! - what a hint holds: a fixed header and a seal, and no value, key or label
//!   in the clear in any form;
//! - what open does with it: a segment that a hint stands for is not read
//!   (damage in a record no key points at is not found by open, and is by a
//!   full read), and what is read is what a full replay gives, including the
//!   order of a scan;
//! - an attack on the hint (a byte flipped, a cut, a hint of another segment,
//!   of an older or another store's, an orphan, a line made up with the right
//!   shape) never changes what a read returns: the hint is ignored and the
//!   log read in full, or the read is refused by the check each read on
//!   demand makes of the line's hash;
//! - a hint does not let a cut or a rollback pass the checkpoint;
//! - a hint is rebuilt by the next writer, byte for byte as the writer made it,
//!   a snapshot removes the hints of the segments it removes, and a crash at
//!   each step of writing one leaves a store that opens.
//!
//! The slow and crash-prone cases are built without a checkpoint
//! (`open_unprotected`, as `store_segments.rs` does), over
//! `fixtures/store_v0_log`; the protected ones are the ones that need one. The
//! sweeps run on the interpreter; the others also run natively on Linux and
//! must print the same (`common/mod.rs`).
#![expect(clippy::panic, reason = "test code: a panic is a failed assertion")]
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;

use common::{run_differential, PROGRAM_PATH};
use oska_run::{run, run_with_limits, CrashHost, FakeHost, Limits, RunOutcome, Tears};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

const KEY: &str = "Secret.new(\"hardening key\".to_bytes())";

/// `main` with `io`, `read` and `dir` on `/data`, `key` and a codec for
/// `Item`; `body` runs inside it.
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
    match rd.try_get(key) {{
        Ok(Some(item)) => {{
            let n = item.qty
            let name = item.name
            io.println("{{key}}={{n}} {{name}}")?
        }}
        Ok(None) => io.println("{{key}}=-")?
        Err(e) => {{
            let code = e.code()
            io.println("{{key}}=ERR {{code}}")?
        }}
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

/// The keys every read prints.
const NAMES: &str =
    r#"["k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8", "k9", "customer-ledger-7"]"#;

/// What a read prints: each key's value or error, how many records are
/// live, and the keys in the order a scan gives them, or the error's code
/// and message.
fn show_all(open: &str) -> String {
    format!(
        r#"    match {open} {{
        Ok(rd) => {{
            for name in {NAMES} {{
                show(io, rd, name)?
            }}
            let n = rd.len()
            io.println("len {{n}}")?
            match rd.scan(store.Query.all(), 1000) {{
                Ok(rows) => {{
                    for row in rows {{
                        let k = row.key
                        io.println("row {{k}}")?
                    }}
                }}
                Err(e) => {{
                    let code = e.code()
                    io.println("scan {{code}}")?
                }}
            }}
        }}
        Err(e) => {{
            let code = e.code()
            let message = e.message()
            io.println("{{code}} {{message}}")?
        }}
    }}"#
    )
}

fn read_large() -> String {
    show_all("store.read_large(read, key, codec)")
}

/// The same store read the old way, every value in memory: what a full
/// replay gives.
fn read_full() -> String {
    show_all("store.read(read, key, codec)")
}

fn read_large_protected() -> String {
    show_all("store.read_large_protected(read, key, codec, cp)")
}

/// Open a store made before checkpoints for writing, with reads on demand,
/// and run `ops`.
fn writing(ops: &str) -> String {
    format!(
        r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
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
        r#"    let r = store.open_large(read, dir, key, codec, cp, |s: store.Store<Item>| {{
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

/// A record whose value names its key, so that a value in a hint file is
/// easy to find.
fn put(key: &str, qty: i64) -> String {
    format!("        let _ = st.put(\"{key}\", Item(name: \"SECRET-VALUE-{key}\", qty: {qty}))\n")
}

fn delete(key: &str) -> String {
    format!("        let _ = st.delete(\"{key}\")\n")
}

const NOTHING: &str = "";
const SNAPSHOT: &str = "        let _ = st.snapshot()\n";
const NO_POLICY: &str = "        st.snapshot_after(0, 0)\n";

fn limit(bytes: usize) -> String {
    format!("        st.segment_after({bytes})\n")
}

fn world() -> FakeHost {
    FakeHost::new().with_dir("data").with_dir("cp")
}

/// A store made before checkpoints and before segments: five records of
/// format 1 in one `log` file. `k1` is 3 and `k3` is 4.
fn old_world() -> FakeHost {
    world().with_file("data/log", include_str!("fixtures/store_v0_log/log"))
}

fn stdout(host: &mut FakeHost, body: &str) -> String {
    let out = run_differential(host, &program(body), &[]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

/// As `stdout`, on the interpreter only: for the sweeps.
fn quick(host: &mut FakeHost, body: &str) -> String {
    let out = run(&program(body), host, &["prog.osk".to_string()]);
    assert!(
        out.diagnostics.is_empty() && out.panic.is_none() && out.exit_code == 0,
        "{body}: {out:#?}"
    );
    out.stdout
}

fn copy(host: &FakeHost) -> FakeHost {
    FakeHost::from_world(host.world())
}

fn from_files(files: &BTreeMap<String, String>) -> FakeHost {
    let mut host = world();
    for (name, text) in files {
        host = host.with_file(&format!("data/{name}"), text);
    }
    host
}

fn without(host: &FakeHost, gone: impl Fn(&str) -> bool) -> FakeHost {
    let mut out = world();
    for (name, text) in host.files_under("data") {
        if !gone(&name) {
            out = out.with_file(&format!("data/{name}"), &text);
        }
    }
    out
}

fn replaced(host: &FakeHost, name: &str, text: &str) -> FakeHost {
    copy(host).with_file(&format!("data/{name}"), text)
}

fn hints(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("hint."))
        .collect()
}

fn segments(host: &FakeHost) -> Vec<String> {
    host.files_under("data")
        .into_keys()
        .filter(|name| name.starts_with("log"))
        .collect()
}

fn text(host: &FakeHost, name: &str) -> String {
    host.file(&format!("data/{name}"))
        .unwrap_or_else(|| panic!("data/{name} is missing"))
        .to_string()
}

/// A world with `text`'s character at byte `at` changed.
fn flipped(host: &FakeHost, name: &str, at: usize) -> FakeHost {
    let mut bytes = text(host, name).into_bytes();
    bytes[at] = if bytes[at] == b'0' { b'1' } else { b'0' };
    replaced(host, name, &String::from_utf8(bytes).expect("ascii"))
}

fn truncated(host: &FakeHost, name: &str, len: usize) -> FakeHost {
    let whole = text(host, name);
    replaced(host, name, &whole[..len.min(whole.len())])
}

/// The old store, then a session that closes a segment every few records,
/// puts and deletes, so that a segment holds records that a later one
/// overwrote or deleted. The writer notes the records of the segments it
/// closes, so most of the hint files come from it; the first opening after
/// it makes the rest (the file `log`, which the session found already
/// there). Built once.
fn multi() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{NO_POLICY}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}",
            limit(700),
            put("k4", 10),
            put("k5", 11),
            put("k4", 12),
            put("customer-ledger-7", 13),
            delete("k5"),
            put("k6", 14),
            put("k5", 15),
            put("k4", 16),
            put("k7", 17),
            put("k6", 18),
            put("k8", 19),
            delete("k7"),
            put("k4", 20),
            put("k9", 21),
            put("k7", 22),
            put("k8", 23),
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        // The next writer makes the hint of the file `log`.
        assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

/// What a full replay gives for `multi()`.
fn reference() -> String {
    static OUT: OnceLock<String> = OnceLock::new();
    OUT.get_or_init(|| {
        let mut host = multi();
        let out = stdout(&mut host, &read_full());
        assert!(out.contains("k4=20 SECRET-VALUE-k4"), "{out}");
        assert!(out.contains("customer-ledger-7=13"), "{out}");
        out
    })
    .clone()
}

fn lines(host: &FakeHost, name: &str) -> Vec<String> {
    text(host, name).lines().map(str::to_string).collect()
}

// ---- what a hint is -----------------------------------------------------------------------

#[test]
fn every_closed_segment_has_a_hint_and_the_active_one_has_none() {
    let host = multi();
    let segs = segments(&host);
    assert!(segs.len() >= 5, "{segs:?}");
    let closed = &segs[..segs.len() - 1];
    // One hint for each closed segment, named by the segment's first record.
    let mut firsts: Vec<String> = Vec::new();
    for name in closed {
        let first = if name == "log" {
            "000000000001".to_string()
        } else {
            name.trim_start_matches("log.").to_string()
        };
        firsts.push(format!("hint.{first}"));
    }
    assert_eq!(hints(&host), firsts);
    // Some segment holds several records, so a hint stands for records that
    // no key points at.
    assert!(
        closed.iter().any(|name| lines(&host, name).len() >= 3),
        "{segs:?}"
    );
}

#[test]
fn a_hint_file_holds_no_value_no_key_and_no_label() {
    let host = multi();
    assert!(hints(&host).len() >= 4);
    for name in hints(&host) {
        let hint = text(&host, &name);
        for secret in [
            "SECRET",
            "VALUE",
            "customer",
            "ledger",
            "k4",
            "k5",
            "k6",
            "qty",
            "name",
            "put",
            "delete",
            "trusted",
            "untrusted",
            "Public",
            "class",
        ] {
            assert!(!hint.contains(secret), "{name} holds `{secret}`:\n{hint}");
        }
        // Every line is a hash, a header and a seal, as a snapshot's are.
        for line in hint.lines() {
            let (id, rest) = line.split_once(' ').expect("a hash");
            assert_eq!(id.len(), 64, "{line}");
            assert!(rest.starts_with("{\"kind\":\"hint\","), "{rest}");
        }
    }
}

/// `text` as base64 (standard alphabet, or the url-safe one), without padding.
fn base64(bytes: &[u8], url: bool) -> String {
    let alphabet: &[u8; 64] = if url {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    };
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(char::from(alphabet[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn from_hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "odd hex: {text}");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// What the hint says about itself in the clear, as a list of `(name, value)`
/// of its header, checked to be exactly what a hint line has.
fn header_of(header: &str) -> Vec<(String, String)> {
    let inner = header
        .strip_prefix('{')
        .and_then(|h| h.strip_suffix('}'))
        .expect("a JSON object");
    inner
        .split(',')
        .map(|member| {
            let (name, value) = member.split_once(':').expect("a member");
            (
                name.trim_matches('"').to_string(),
                value.trim_matches('"').to_string(),
            )
        })
        .collect()
}

#[test]
fn a_hint_file_is_a_fixed_header_and_a_seal_and_the_seal_hides_every_record_content() {
    let host = multi();
    let names = hints(&host);
    assert!(names.len() >= 4, "{names:?}");
    // What the records hold or are named: a key, a value, a label.
    let needles = [
        "customer-ledger-7",
        "SECRET-VALUE-customer-ledger-7",
        "SECRET-VALUE-k4",
        "SECRET-VALUE",
        "ledger",
        "classification",
        "untrusted",
        "Untrusted",
        "Public",
        "public",
    ];
    for name in names {
        let hint = text(&host, &name);
        let whole = hint.as_bytes();
        let lines: Vec<&str> = hint.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            // A line is `<64 hex> <header> <hex of nonce and seal>`.
            let parts: Vec<&str> = line.split(' ').collect();
            assert_eq!(parts.len(), 3, "{name} line {}: {line}", i + 1);
            assert_eq!(parts[0].len(), 64, "{line}");
            assert!(parts[0].bytes().all(|b| b.is_ascii_hexdigit()), "{line}");
            let header = header_of(parts[1]);
            let keys: Vec<&str> = header.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(keys, ["kind", "first", "line", "lines", "link"], "{line}");
            assert_eq!(header[0].1, "hint");
            for (k, v) in &header[1..4] {
                assert!(
                    !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()),
                    "{k}={v}"
                );
            }
            assert_eq!(header[2].1, (i + 1).to_string(), "{line}");
            assert_eq!(header[3].1, lines.len().to_string(), "{line}");
            assert_eq!(header[4].1.len(), 64, "{line}");
            assert!(header[4].1.bytes().all(|b| b.is_ascii_hexdigit()), "{line}");
            assert!(
                !parts[2].is_empty() && parts[2].bytes().all(|b| b.is_ascii_hexdigit()),
                "{line}"
            );
            // Nonce and seal, decoded: the bytes hold none of it either.
            let sealed = from_hex(parts[2]);
            for needle in needles {
                assert!(
                    !sealed.windows(needle.len()).any(|w| w == needle.as_bytes()),
                    "{name} line {} holds `{needle}` once decoded",
                    i + 1
                );
            }
        }
        for needle in needles {
            let bytes = needle.as_bytes();
            let mut forms: Vec<(String, String)> = vec![
                ("utf-8".into(), needle.to_string()),
                (
                    "hex".into(),
                    bytes.iter().map(|b| format!("{b:02x}")).collect(),
                ),
                (
                    "HEX".into(),
                    bytes.iter().map(|b| format!("{b:02X}")).collect(),
                ),
            ];
            // Base64 of the needle at each of the three alignments: with
            // 0, 1 or 2 bytes before it, the characters that depend on only
            // the needle's bytes.
            for pad in 0..3 {
                for url in [false, true] {
                    let mut shifted = vec![b'#'; pad];
                    shifted.extend_from_slice(bytes);
                    let all = base64(&shifted, url);
                    let skip = (pad * 8).div_ceil(6);
                    let end = all.len() - 1;
                    assert!(skip < end);
                    forms.push((
                        format!("base64 +{pad} url={url}"),
                        all[skip..end].to_string(),
                    ));
                }
            }
            for (form, want) in forms {
                assert!(
                    !whole.windows(want.len()).any(|w| w == want.as_bytes()),
                    "{name} holds `{needle}` as {form}"
                );
            }
        }
    }
}

// ---- what open does with it -----------------------------------------------------------------

#[test]
fn a_store_opened_on_demand_with_hints_reads_what_a_full_replay_reads() {
    let mut host = multi();
    assert_eq!(stdout(&mut host, &read_large()), reference());
    // Without the hints, the same.
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &read_large()), reference());
    // A writer opened on demand goes on from the same state, and what it
    // writes is read back through the hints by the next open.
    let ops = format!("{}{}", put("k1", 31), delete("k6"));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let after = stdout(&mut host, &read_large());
    let full = stdout(&mut host, &read_full());
    assert_eq!(after, full);
    assert!(after.contains("k1=31 "), "{after}");
    assert!(after.contains("k6=-"), "{after}");
}

#[test]
fn open_does_not_read_the_records_of_a_hinted_segment() {
    // A record in the middle of a closed segment that no key points at is
    // changed. A full read, which reads every record, refuses the store;
    // open on demand with the hint does not read the record, and what it
    // reads is right. Without the hint the same open refuses the store. A
    // record a key points at is refused when it is read (see the attacks).
    let host = multi();
    let want = reference();
    let mut found = 0;
    for name in segments(&host) {
        let n = lines(&host, &name).len();
        for i in 1..n.saturating_sub(1) {
            let mut seg: Vec<String> = lines(&host, &name);
            let flip = seg[i].len() - 3;
            let mut bytes = seg[i].clone().into_bytes();
            bytes[flip] = if bytes[flip] == b'0' { b'1' } else { b'0' };
            seg[i] = String::from_utf8(bytes).expect("ascii");
            let mut damaged = replaced(&host, &name, &format!("{}\n", seg.join("\n")));
            if quick(&mut copy(&damaged), &read_large()) != want {
                continue;
            }
            found += 1;
            assert!(
                quick(&mut copy(&damaged), &read_full()).starts_with("S0002 "),
                "{name} line {i}"
            );
            let mut bare = without(&damaged, |file| file.starts_with("hint."));
            assert!(
                quick(&mut bare, &read_large()).starts_with("S0002 "),
                "{name} line {i}"
            );
            // `verify` reads every record, hints or not, and finds it.
            let verified = quick(&mut damaged, VERIFY);
            assert_eq!(verified, "verify S0002\n", "{name} line {i}");
        }
    }
    assert!(found >= 2, "{found} records that no key points at");
}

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

// ---- attacks on the hint ----------------------------------------------------------------------

/// What a read of `host` through `read_large` prints, which must be the
/// reference whenever the hint is ignored.
fn through(host: &FakeHost) -> String {
    quick(&mut copy(host), &read_large())
}

#[test]
fn a_byte_flipped_anywhere_in_a_hint_never_changes_what_a_read_returns() {
    let host = multi();
    let want = reference();
    let mut runs = 0;
    for name in hints(&host) {
        let len = text(&host, &name).len();
        let mut at: Vec<usize> = vec![
            0,
            10,
            64,
            65,
            70,
            len / 4,
            len / 2,
            3 * len / 4,
            len - 2,
            len - 1,
        ];
        at.sort_unstable();
        at.dedup();
        for pos in at {
            let attacked = flipped(&host, &name, pos);
            assert_eq!(through(&attacked), want, "{name} byte {pos}");
            runs += 1;
        }
    }
    assert!(runs >= 40, "{runs}");
}

#[test]
fn a_hint_that_is_cut_short_or_added_to_is_ignored() {
    let host = multi();
    let want = reference();
    for name in hints(&host) {
        let whole = text(&host, &name);
        let len = whole.len();
        for keep in [0, 1, 64, len / 2, len - 1] {
            assert_eq!(
                through(&truncated(&host, &name, keep)),
                want,
                "{name} {keep}"
            );
        }
        // The last line dropped whole, a line repeated, garbage after it.
        let mut lines: Vec<&str> = whole.lines().collect();
        if lines.len() > 1 {
            let dropped = format!("{}\n", lines[..lines.len() - 1].join("\n"));
            assert_eq!(through(&replaced(&host, &name, &dropped)), want, "{name}");
            let last = lines[lines.len() - 1];
            lines.push(last);
            let repeated = format!("{}\n", lines.join("\n"));
            assert_eq!(through(&replaced(&host, &name, &repeated)), want, "{name}");
        }
        let long = format!("{whole}garbage\n");
        assert_eq!(through(&replaced(&host, &name, &long)), want, "{name}");
        assert_eq!(through(&replaced(&host, &name, "")), want, "{name}");
        assert_eq!(
            through(&replaced(&host, &name, "not a hint\n")),
            want,
            "{name}"
        );
    }
}

#[test]
fn a_hint_of_another_segment_is_ignored() {
    let host = multi();
    let want = reference();
    let names = hints(&host);
    for from in &names {
        for to in &names {
            if from == to {
                continue;
            }
            let attacked = replaced(&host, to, &text(&host, from));
            assert_eq!(through(&attacked), want, "{from} over {to}");
        }
    }
    // A hint for the active segment, and for a segment that is not there.
    let active = segments(&host).pop().expect("a segment");
    let first = active.trim_start_matches("log.");
    let any = text(&host, &names[0]);
    let attacked = replaced(&host, &format!("hint.{first}"), &any);
    assert_eq!(through(&attacked), want, "a hint for the active segment");
    let attacked = replaced(&host, "hint.000000009999", &any);
    assert_eq!(through(&attacked), want, "a hint for no segment");
}

/// `multi()` with a different value in every record (the same lengths), so
/// that its segments have the names, the sizes and the shape of the first
/// one's and other hashes: another store under the same key.
fn other_store() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = old_world();
        let ops = format!(
            "{NO_POLICY}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}",
            limit(700),
            put("k4", 90),
            put("k5", 91),
            put("k4", 92),
            put("customer-ledger-7", 93),
            delete("k5"),
            put("k6", 94),
            put("k5", 95),
            put("k4", 96),
            put("k7", 97),
            put("k6", 98),
            put("k8", 99),
            delete("k7"),
            put("k4", 80),
            put("k9", 81),
            put("k7", 82),
            put("k8", 83),
        );
        assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
        assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

#[test]
fn the_hints_of_an_older_or_another_store_are_ignored() {
    // The same key, the same segment names and sizes, other records.
    let host = multi();
    let other = other_store();
    let want = reference();
    assert_eq!(segments(&host), segments(&other));
    assert_eq!(hints(&host), hints(&other));
    let mut attacked = copy(&host);
    for name in hints(&other) {
        attacked = replaced(&attacked, &name, &text(&other, &name));
    }
    assert_eq!(through(&attacked), want);
    // One at a time, too.
    for name in hints(&other) {
        let attacked = replaced(&host, &name, &text(&other, &name));
        assert_eq!(through(&attacked), want, "{name}");
    }
    // And the other way round: the other store's hints name its records.
    let mut other = other;
    let theirs = stdout(&mut copy(&other), &read_full());
    assert_eq!(through(&other), theirs);
    for name in hints(&host) {
        let attacked = replaced(&other, &name, &text(&host, &name));
        assert_eq!(through(&attacked), theirs, "{name}");
    }
    assert_ne!(theirs, want);
    let _ = &mut other;
}

#[test]
fn a_hint_of_a_shorter_history_of_the_same_segment_is_ignored() {
    // The segment `log.<n>` as it was when it held fewer records (a stale
    // copy of the file and of its hint, as a restore would bring back), put
    // beside the longer segment: the hint is not the segment's.
    let host = multi();
    let want = reference();
    let mut early = old_world();
    let ops = format!(
        "{NO_POLICY}{}{}{}",
        limit(700),
        put("k4", 10),
        put("k5", 11)
    );
    assert_eq!(quick(&mut early, &writing(&ops)), "done\n");
    assert_eq!(quick(&mut early, &writing(NOTHING)), "done\n");
    let mut hint_files = hints(&early);
    assert!(!hint_files.is_empty());
    hint_files.retain(|name| hints(&host).contains(name));
    assert!(
        !hint_files.is_empty(),
        "{:?} {:?}",
        hints(&early),
        hints(&host)
    );
    for name in hint_files {
        let attacked = replaced(&host, &name, &text(&early, &name));
        assert_eq!(through(&attacked), want, "{name}");
    }
}

#[test]
fn a_hint_that_points_at_the_wrong_place_gives_an_error_and_never_another_value() {
    // Two lines of a hinted segment that are as long as each other are
    // swapped. The hint, which the line's own changes cannot touch, still
    // opens (the segment's first and last record are where it says) and says
    // where each key's record is, and the line there is another record's: a
    // read of the key that points at it is refused by the line's hash, and a
    // read of any other key is right. No read returns the other record's value.
    let host = multi();
    let want = reference();
    let mut swapped = 0;
    let mut refused = 0;
    for name in segments(&host) {
        let seg = lines(&host, &name);
        let n = seg.len();
        for i in 1..n.saturating_sub(1) {
            for j in i + 1..n.saturating_sub(1) {
                if seg[i].len() != seg[j].len() {
                    continue;
                }
                let mut changed = seg.clone();
                changed.swap(i, j);
                let attacked = replaced(&host, &name, &format!("{}\n", changed.join("\n")));
                let out = through(&attacked);
                swapped += 1;
                let wanted: Vec<&str> = want.lines().collect();
                let got: Vec<&str> = out.lines().collect();
                if out == want {
                    continue;
                }
                // The rows may be a scan's error instead (a swapped line is
                // read by a scan too): compare the keys and the count.
                let keys = 11;
                assert!(got.len() > keys, "{out}");
                assert!(
                    got[keys..] == wanted[keys..] || got[keys].starts_with("scan S000"),
                    "{out}"
                );
                for (line_want, line_got) in wanted.iter().zip(&got).take(keys) {
                    if line_want != line_got {
                        assert!(
                            line_got.contains("=ERR S0002") || line_got.contains("=ERR S0003"),
                            "{name} {i} {j}: wanted `{line_want}`, got `{line_got}`"
                        );
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(
        swapped >= 1,
        "no two lines of a segment are as long as each other"
    );
    assert!(
        refused >= 1,
        "{swapped} swaps and none read a swapped record"
    );
}

#[test]
fn the_first_or_last_record_of_a_hinted_segment_changed_is_found_by_open() {
    // A hint vouches for a segment only if the segment's first and last
    // record are the ones it names, read and checked in full: a change to
    // either makes the hint be ignored, so the full read finds the change.
    let host = multi();
    for name in segments(&host) {
        if name == *segments(&host).last().expect("a segment") {
            continue;
        }
        let seg = lines(&host, &name);
        for i in [0, seg.len() - 1] {
            let mut changed = seg.clone();
            let mut bytes = changed[i].clone().into_bytes();
            let at = bytes.len() - 3;
            bytes[at] = if bytes[at] == b'0' { b'1' } else { b'0' };
            changed[i] = String::from_utf8(bytes).expect("ascii");
            let attacked = replaced(&host, &name, &format!("{}\n", changed.join("\n")));
            let out = through(&attacked);
            assert!(out.starts_with("S0002 "), "{name} line {i}: {out}");
        }
    }
}

#[test]
fn a_hinted_segment_that_is_longer_or_shorter_than_its_hint_says_is_not_trusted() {
    let host = multi();
    for name in segments(&host) {
        if name == *segments(&host).last().expect("a segment") {
            continue;
        }
        let seg = text(&host, &name);
        // A line added at the end breaks the chain into the next segment; a
        // line cut at the start breaks the name. Open finds both, not the
        // hint's word.
        let longer = format!("{seg}{}\n", seg.lines().next().expect("a line"));
        let out = through(&replaced(&host, &name, &longer));
        assert!(out.starts_with("S0002 "), "{name}: {out}");
        let shorter: Vec<&str> = seg.lines().collect();
        if shorter.len() > 1 {
            let cut = format!("{}\n", shorter[1..].join("\n"));
            let out = through(&replaced(&host, &name, &cut));
            assert!(
                out.starts_with("S0002 ") || out.starts_with("S0005 "),
                "{name}: {out}"
            );
        }
    }
}

#[test]
fn a_missing_or_damaged_hint_is_rebuilt_by_the_next_writer_as_the_writer_made_it() {
    let host = multi();
    let originals: BTreeMap<String, String> = hints(&host)
        .into_iter()
        .map(|name| (name.clone(), text(&host, &name)))
        .collect();
    for name in originals.keys() {
        // Missing.
        let mut gone = without(&host, |file| file == name);
        assert_eq!(hints(&gone).len(), originals.len() - 1);
        assert_eq!(stdout(&mut gone, &writing(NOTHING)), "done\n");
        assert_eq!(text(&gone, name), originals[name], "{name} rebuilt");
        // Damaged.
        let mut damaged = flipped(&host, name, 80);
        assert_eq!(stdout(&mut damaged, &writing(NOTHING)), "done\n");
        assert_eq!(text(&damaged, name), originals[name], "{name} rebuilt");
        // Cut short.
        let mut cut = truncated(&host, name, 100);
        assert_eq!(stdout(&mut cut, &writing(NOTHING)), "done\n");
        assert_eq!(text(&cut, name), originals[name], "{name} rebuilt");
        assert_eq!(stdout(&mut cut, &read_large()), reference());
    }
    // All of them missing: every one comes back.
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &writing(NOTHING)), "done\n");
    let rebuilt: BTreeMap<String, String> = hints(&bare)
        .into_iter()
        .map(|name| (name.clone(), text(&bare, &name)))
        .collect();
    assert_eq!(rebuilt, originals);
    // A reader never writes one.
    let mut reader = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut reader, &read_large()), reference());
    assert!(hints(&reader).is_empty());
    // A hint for no segment, and the leftover of a cut write, are removed.
    let mut orphans = copy(&host)
        .with_file("data/hint.000000009999", "x\n")
        .with_file("data/hint.tmp", "x\n");
    assert_eq!(stdout(&mut orphans, &writing(NOTHING)), "done\n");
    assert_eq!(hints(&orphans), hints(&host));
}

#[test]
fn a_writer_removes_only_the_hint_files_it_makes_and_no_other_file_of_the_directory() {
    let mut host = multi();
    let before = hints(&host);
    // Not ours: a user's file that starts with `hint.`, and names that are
    // near ours but not the name of a hint file.
    let theirs = [
        "hint.notes",
        "hint.1",
        "hint.0000000000001",
        "hint.00000000000a",
        "hint.",
        "hint.000000000001.bak",
    ];
    for name in theirs {
        host = host.with_file(&format!("data/{name}"), "mine\n");
    }
    // Ours and not wanted: a hint of no segment, and a left-over temporary.
    host = host
        .with_file("data/hint.000000000999", "stale\n")
        .with_file("data/hint.tmp", "half\n");
    assert_eq!(stdout(&mut host, &writing(&put("k1", 5))), "done\n");
    let after = hints(&host);
    for name in theirs {
        assert_eq!(text(&host, name), "mine\n", "{name} was changed");
    }
    assert!(
        !after.contains(&"hint.000000000999".to_string()),
        "{after:?}"
    );
    assert!(!after.contains(&"hint.tmp".to_string()), "{after:?}");
    for name in &before {
        assert!(after.contains(name), "{name} is gone: {after:?}");
    }
    // And a read still gives what it gave.
    let out = stdout(&mut host, &read_large());
    assert!(out.contains("k1=5 "), "{out}");
}

#[test]
fn a_hint_of_a_segment_of_keys_too_long_for_one_line_is_written_in_lines_that_fit() {
    // 14 keys of 40,000 bytes, segments of about five of them. A line of a hint may not pass
    // json.MAX_LENGTH (8 MiB), and the writer groups entries by what their
    // keys can take (a line holds up to 256 KiB of that), so a segment of 256
    // such keys, whose entries are over 10 MiB, is written in lines that fit.
    // Building that segment takes the interpreter, in a debug build, over
    // twenty minutes (about six seconds a key); 14 keys show the grouping
    // (one line for all of a segment's keys before the cap) in a minute.
    let ops = format!(
        "{NO_POLICY}{}{}",
        limit(500_000),
        r#"        let pad = "k".repeat(40000)
        for i in 0..14 {
            let _ = st.put("{pad}{i}", Item(name: "v", qty: i))
        }
        let _ = st.put("after", Item(name: "v", qty: 1))
"#
    );
    let mut host = world().with_file("data/log", "");
    assert_eq!(quick(&mut host, &writing(&ops)), "done\n");
    let names = hints(&host);
    assert!(!names.is_empty(), "{:?}", segments(&host));
    let hint = lines(&host, &names[0]);
    // The first line and a line for each key (a key counts for 240,000 bytes
    // against the 262,144 of a line, so no two share one).
    assert!(hint.len() > 3, "{} lines", hint.len());
    let longest = hint.iter().map(String::len).max().expect("lines");
    assert!(longest < 1_000_000, "a line of {longest} bytes");
    let show = r#"    match store.read_large(read, key, codec) {
        Ok(rd) => {
            let n = rd.len()
            io.println("len {n}")?
            let pad = "k".repeat(40000)
            for i in [0, 7, 13] {
                match rd.try_get("{pad}{i}") {
                    Ok(Some(item)) => {
                        let q = item.qty
                        io.println("{i}={q}")?
                    }
                    _ => io.println("{i}=-")?
                }
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("ERR {code}")?
        }
    }"#;
    let want = "len 15\n0=0\n7=7\n13=13\n";
    assert_eq!(quick(&mut copy(&host), show), want);
    // It is used: with its first line made unreadable the store still opens
    // the same, by reading the log in full.
    let mut damaged = flipped(&host, &names[0], 20);
    assert_eq!(quick(&mut damaged, show), want);
}

/// Run `body` under `--max-memory=limit`, on the interpreter, the one with
/// the meter.
fn under_limit(host: &mut FakeHost, body: &str, limit: u64) -> RunOutcome {
    let limits = Limits {
        max_memory: Some(limit),
        ..Limits::NONE
    };
    run_with_limits(&program(body), host, &[PROGRAM_PATH.to_string()], limits)
}

#[test]
fn what_a_writer_notes_for_the_hint_costs_about_a_kilobyte_for_each_key_of_the_segment() {
    // 200 keys in one segment on demand: the writer holds an entry for each
    // until the segment closes. Compared with the same puts in segments of a
    // few records, which hold a few entries at a time, the difference is what
    // the notes take. Measured by the interpreter's meter at 400 keys when
    // this was written: 1,450,000 bytes in one segment, 1,050,000 in small
    // ones, so about 1,000 bytes a key; a store read in memory notes nothing.
    let n = 200;
    let puts = format!(
        r#"        for i in 0..{n} {{
            let _ = st.put("key-{{i}}", Item(name: "v", qty: i))
        }}
        st.len()
"#
    );
    let need = |segment: &str| {
        let body = format!(
            r#"    let r = store.open_large_unprotected(read, dir, key, codec, |s: store.Store<Item>| {{
        var st = s
        st.snapshot_after(0, 0)
{segment}
{puts}
    }})
    match r {{
        Ok(n) => io.println("{{n}}")?
        Err(e) => io.println(e.message())?
    }}"#
        );
        // The smallest limit, to 25,000, that the puts fit (a search by
        // halving: the puts that fit one limit fit every larger one).
        let fits = |k: u64| {
            let mut host = world().with_file("data/log", "");
            let out = under_limit(&mut host, &body, k * 25_000);
            out.panic.is_none() && out.exit_code == 0 && out.stdout == format!("{n}\n")
        };
        let (mut lo, mut hi) = (1, 128);
        assert!(fits(hi), "the puts fit no limit up to {}", hi * 25_000);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if fits(mid) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        lo * 25_000
    };
    let one_segment = need("");
    let many_segments = need("        st.segment_after(2000)");
    // 200 keys at about 1,000 bytes: 200,000, and a step of the search.
    assert!(
        one_segment <= many_segments + 300_000,
        "one segment {one_segment}, many {many_segments}"
    );
}

#[test]
fn a_writer_that_made_the_store_makes_the_hints_of_the_segments_it_closes() {
    // No file at all: open_large makes the store, and its first
    // segments close in the same session, with a hint each and no later open.
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}",
        limit(300),
        put("a", 1),
        put("b", 2),
        put("a", 3),
        put("c", 4)
    );
    let mut host = world();
    assert_eq!(quick(&mut host, &writing_protected(&ops)), "done\n");
    assert!(segments(&host).len() >= 3, "{:?}", segments(&host));
    assert_eq!(
        hints(&host).len(),
        segments(&host).len() - 1,
        "{:?}",
        hints(&host)
    );
}

#[test]
fn a_store_whose_hint_files_are_all_garbage_still_takes_writes() {
    let host = multi();
    let mut attacked = host;
    for name in hints(&attacked) {
        attacked = replaced(&attacked, &name, "garbage\n");
    }
    let ops = put("k1", 77);
    assert_eq!(stdout(&mut attacked, &writing(&ops)), "done\n");
    let out = stdout(&mut attacked, &read_large());
    assert!(out.contains("k1=77 "), "{out}");
    assert_eq!(out, stdout(&mut attacked, &read_full()));
}

// ---- a snapshot ---------------------------------------------------------------------------------

#[test]
fn a_snapshot_removes_the_hints_of_the_segments_it_removes_and_hints_after_it_are_used() {
    let mut host = multi();
    assert_eq!(stdout(&mut host, &writing(SNAPSHOT)), "done\n");
    // The closed segments and their hints are gone, the active segment stays.
    assert_eq!(segments(&host).len(), 1, "{:?}", segments(&host));
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    let after_snapshot = stdout(&mut host, &read_large());
    assert_eq!(after_snapshot, reference());
    // More records, closing segments after the snapshot; then a read that
    // goes through the snapshot and through the hints of the new segments.
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}{}{}{}{}{}",
        limit(500),
        put("k1", 40),
        put("k2", 41),
        put("k3", 42),
        delete("k4"),
        put("k5", 43),
        put("k2", 44),
        put("k9", 45),
        put("k1", 46),
        put("customer-ledger-7", 47),
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert!(segments(&host).len() >= 3, "{:?}", segments(&host));
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    assert!(!hints(&host).is_empty());
    let large = stdout(&mut host, &read_large());
    assert_eq!(large, stdout(&mut host, &read_full()));
    assert!(large.contains("k1=46 "), "{large}");
    assert!(large.contains("k4=-"), "{large}");
    // The same store with its hints removed reads the same.
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &read_large()), large);
    // A hint of a segment before the snapshot's record is never trusted: the
    // files a snapshot would remove, put back with their hints, are read as
    // the snapshot covers them.
    let before = multi();
    let mut old = copy(&host);
    for name in segments(&before) {
        if !segments(&host).contains(&name) && name != "log" {
            old = replaced(&old, &name, &text(&before, &name));
        }
    }
    for name in hints(&before) {
        old = replaced(&old, &name, &text(&before, &name));
    }
    let out = through(&old);
    assert_eq!(
        out, large,
        "stale segments and hints under a newer snapshot"
    );
}

// ---- the checkpoint ---------------------------------------------------------------------------

/// A protected store of segments of one record each, made once with the
/// hints it has: the checkpoint is signed on every record, and signing is
/// slow in the interpreter.
fn protected() -> FakeHost {
    static FILES: OnceLock<(BTreeMap<String, String>, BTreeMap<String, String>)> = OnceLock::new();
    let (data, cp) = FILES.get_or_init(|| {
        let mut host = world();
        let ops = format!(
            "{NO_POLICY}{}{}{}{}{}{}",
            limit(1),
            put("k1", 1),
            put("k2", 2),
            put("k1", 3),
            put("k3", 4),
            delete("k2"),
        );
        assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
        (host.files_under("data"), host.files_under("cp"))
    });
    let mut host = world();
    for (name, text) in data {
        host = host.with_file(&format!("data/{name}"), text);
    }
    for (name, text) in cp {
        host = host.with_file(&format!("cp/{name}"), text);
    }
    host
}

fn protected_state() -> &'static str {
    "k1=3 SECRET-VALUE-k1\nk2=-\nk3=4 SECRET-VALUE-k3\nk4=-\nk5=-\nk6=-\nk7=-\nk8=-\nk9=-\ncustomer-ledger-7=-\nlen 2\nrow k1\nrow k3\n"
}

#[test]
fn a_protected_store_opens_through_its_hints_and_its_checkpoint() {
    let mut host = protected();
    assert_eq!(segments(&host).len(), 5, "{:?}", segments(&host));
    // The writer made the hints of the segments it closed; the file `log` is
    // one record, closed by the first put, and was made by the first open of
    // a writer that found it, so it has none until another opens.
    assert_eq!(
        stdout(&mut host, &read_large_protected()),
        protected_state()
    );
    assert_eq!(stdout(&mut host, &writing_protected(NOTHING)), "done\n");
    assert_eq!(hints(&host).len(), 4, "{:?}", hints(&host));
    assert_eq!(
        stdout(&mut host, &read_large_protected()),
        protected_state()
    );
    let ops = put("k4", 8);
    assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
    assert!(stdout(&mut host, &read_large_protected()).contains("k4=8 "));
}

fn in_world(
    host: &FakeHost,
    data: &BTreeMap<String, String>,
    cp: &BTreeMap<String, String>,
) -> FakeHost {
    let _ = host;
    let mut out = world();
    for (name, text) in data {
        out = out.with_file(&format!("data/{name}"), text);
    }
    for (name, text) in cp {
        out = out.with_file(&format!("cp/{name}"), text);
    }
    out
}

#[test]
fn a_hint_does_not_let_a_cut_or_a_rollback_pass_the_checkpoint() {
    let mut host = protected();
    // Hints for every closed segment.
    assert_eq!(stdout(&mut host, &writing_protected(NOTHING)), "done\n");
    let data = host.files_under("data");
    let cp = host.files_under("cp");
    let last = segments(&host).pop().expect("a segment");
    let before_last = segments(&host).len() - 2;
    let before_last = segments(&host)[before_last].clone();
    // The last segment gone, with its hint, and the one before it: a valid
    // chain of what is left, with every hint in order.
    for gone in [vec![last.clone()], vec![last.clone(), before_last.clone()]] {
        let mut cut = without(&host, |name| gone.contains(&name.to_string()));
        cut = in_world(&cut, &cut.files_under("data"), &cp);
        let out = stdout(&mut cut, &read_large_protected());
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        let before = cut.files_under("data");
        let out = stdout(&mut cut, &writing_protected(&put("k9", 9)));
        assert!(out.starts_with("S0010 "), "{gone:?}: {out}");
        assert_eq!(
            cut.files_under("data"),
            before,
            "a refused open writes nothing"
        );
    }
    // An older copy of the whole directory, hints and all, with the newer
    // checkpoint: a store as it was after fewer records.
    let mut older = protected_prefix(3);
    older = in_world(&older, &older.files_under("data"), &cp);
    let out = stdout(&mut older, &read_large_protected());
    assert!(out.starts_with("S0010 "), "{out}");
    // The newer store's hints over the older store: they name other records.
    let mut mixed = in_world(&older, &older.files_under("data"), &cp);
    for name in hints(&host) {
        mixed = mixed.with_file(&format!("data/{name}"), &text(&host, &name));
    }
    let out = stdout(&mut mixed, &read_large_protected());
    assert!(
        out.starts_with("S0010 ") || out.starts_with("S0002 "),
        "{out}"
    );
    // The last record changed: the last segment is never skipped.
    let mut tampered = flipped(&host, &last, text(&host, &last).len() - 3);
    tampered = in_world(&tampered, &tampered.files_under("data"), &cp);
    let out = stdout(&mut tampered, &read_large_protected());
    assert!(out.starts_with("S0002 "), "{out}");
    let _ = data;
}

/// The protected store as it was after its first `n` records: a copy of
/// the directory, hints included, built by a shorter session.
fn protected_prefix(n: usize) -> FakeHost {
    let mut host = world();
    let puts = [
        put("k1", 1),
        put("k2", 2),
        put("k1", 3),
        put("k3", 4),
        delete("k2"),
    ];
    let ops = format!("{NO_POLICY}{}{}", limit(1), puts[..n].concat());
    assert_eq!(stdout(&mut host, &writing_protected(&ops)), "done\n");
    assert_eq!(stdout(&mut host, &writing_protected(NOTHING)), "done\n");
    host
}

// ---- a crash ----------------------------------------------------------------------------------

/// What the store holds after the first `n` of the crash program's puts,
/// over the old store (`k1=3`, `k3=4`).
fn state_after(n: usize) -> String {
    let puts = [("k4", 10), ("k5", 11), ("k4", 12), ("k2", 13)];
    let mut state: BTreeMap<&str, i64> = BTreeMap::from([("k1", 3), ("k3", 4)]);
    for (key, qty) in &puts[..n] {
        state.insert(key, *qty);
    }
    let mut keys: Vec<&str> = Vec::new();
    for key in ["k1", "k2", "k3", "k4", "k5"] {
        if state.contains_key(key) {
            keys.push(key);
        }
    }
    let mut out = String::new();
    for key in [
        "k1",
        "k2",
        "k3",
        "k4",
        "k5",
        "k6",
        "k7",
        "k8",
        "k9",
        "customer-ledger-7",
    ] {
        match state.get(key) {
            Some(qty) => {
                let name = if key == "k1" || key == "k3" {
                    // The old records' own names.
                    format!(" {key}")
                } else {
                    format!(" SECRET-VALUE-{key}")
                };
                out.push_str(&format!("{key}={qty}{name}\n"));
            }
            None => out.push_str(&format!("{key}=-\n")),
        }
    }
    out.push_str(&format!("len {}\n", state.len()));
    out
}

fn acked(printed: &[String]) -> usize {
    printed.iter().filter(|l| l.starts_with("ack ")).count()
}

#[test]
fn a_crash_at_each_step_of_writing_a_hint_leaves_a_store_that_opens() {
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}{}",
        limit(1),
        "        let _ = st.put(\"k4\", Item(name: \"SECRET-VALUE-k4\", qty: 10))\n        let _ = io.println(\"ack 1\")\n",
        "        let _ = st.put(\"k5\", Item(name: \"SECRET-VALUE-k5\", qty: 11))\n        let _ = io.println(\"ack 2\")\n",
        "        let _ = st.put(\"k4\", Item(name: \"SECRET-VALUE-k4\", qty: 12))\n        let _ = io.println(\"ack 3\")\n",
        "        let _ = st.put(\"k2\", Item(name: \"SECRET-VALUE-k2\", qty: 13))\n        let _ = io.println(\"ack 4\")\n",
        NOTHING,
    );
    let mut host = CrashHost::new(old_world());
    let out = run(
        &program(&writing(&ops)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(
        acked(&out.stdout.lines().map(str::to_string).collect::<Vec<_>>()),
        4,
        "{out:#?}"
    );
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut with_hint_tmp = 0;
    recording.for_each_crash(Tears::Half, |crash| {
        let n = acked(&crash.printed);
        let files = crash.fs.files_under("data");
        if !seen.insert((n, files.clone())) {
            return;
        }
        crashes += 1;
        if files.contains_key("hint.tmp") {
            with_hint_tmp += 1;
        }
        // Recover: a writer on demand opens (making the hints that are
        // missing), then the store is read on demand and the old way.
        let mut fs = copy(&crash.fs);
        let open = run(
            &program(&writing(NOTHING)),
            &mut fs,
            &["prog.osk".to_string()],
        );
        assert_eq!(open.stdout, "done\n", "{}: {open:#?}", crash.describe());
        let large = run(&program(&read_large()), &mut fs, &["prog.osk".to_string()]);
        let full = run(&program(&read_full()), &mut fs, &["prog.osk".to_string()]);
        assert_eq!(large.stdout, full.stdout, "{}", crash.describe());
        let allowed: Vec<String> = (n..=4).map(state_after_scan).collect();
        assert!(
            allowed.contains(&large.stdout),
            "after {}: acknowledged {n}, recovered\n{}\nfiles: {:?}",
            crash.describe(),
            large.stdout,
            files.keys().collect::<Vec<_>>()
        );
        // And what it left is a store whose hints check: a second open
        // rebuilds nothing and leaves every file as it was.
        let before = fs.files_under("data");
        let again = run(
            &program(&writing(NOTHING)),
            &mut fs,
            &["prog.osk".to_string()],
        );
        assert_eq!(again.stdout, "done\n");
        assert_eq!(fs.files_under("data"), before, "{}", crash.describe());
    });
    assert!(crashes > 20, "{crashes}");
    assert!(with_hint_tmp >= 1, "no crash fell inside a hint's writing");
}

/// `state_after` with the rows of a scan: the keys in the order of their
/// first write.
fn state_after_scan(n: usize) -> String {
    let base = state_after(n);
    let mut order: Vec<&str> = vec!["k1", "k3"];
    for key in ["k4", "k5", "k4", "k2"].iter().take(n) {
        if !order.contains(key) {
            order.push(key);
        }
    }
    let mut out = base;
    for key in order {
        out.push_str(&format!("row {key}\n"));
    }
    out
}

// ---- hint files and a merge (#1097) -----------------------------------------------------------

const MERGE: &str = "        let _ = st.merge()\n";

fn is_skip(line: &str) -> bool {
    line.contains("\"skip\":")
}

/// `multi()` after a writer merged its closed segments.
fn merged_multi() -> FakeHost {
    static FILES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let mut host = multi();
        assert!(hints(&host).len() >= 4);
        assert_eq!(stdout(&mut host, &writing(MERGE)), "done\n");
        host.files_under("data")
    });
    from_files(files)
}

/// What a full replay gives for `merged_multi()`: the same values, and the
/// scan in the order of the records the merge kept.
fn merged_reference() -> String {
    static OUT: OnceLock<String> = OnceLock::new();
    OUT.get_or_init(|| {
        let mut host = merged_multi();
        stdout(&mut host, &read_full())
    })
    .clone()
}

#[test]
fn a_merge_removes_the_hints_of_the_segments_it_replaces_and_makes_none_for_the_merged_one() {
    let mut host = merged_multi();
    // One closed segment (the merged one, which holds skip lines) and the
    // active one; no hint stands for either.
    let segs = segments(&host);
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(lines(&host, &segs[0]).iter().any(|l| is_skip(l)));
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    assert_eq!(stdout(&mut host, &read_large()), merged_reference());
    // A writer's open does not make one for it either, and what it reads is
    // the same.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    assert_eq!(stdout(&mut host, &read_large()), merged_reference());
    assert_eq!(stdout(&mut host, &read_full()), merged_reference());
}

#[test]
fn a_hint_from_before_a_merge_is_ignored_and_removed_with_the_merged_segment() {
    // The hints of the segments a merge replaced, put back (a restore, or a
    // merge cut short before it removed them): the merged segment has the
    // first replaced segment's name, so its old hint sits beside it.
    let before = multi();
    let merged = merged_multi();
    let mut host = copy(&merged);
    for name in hints(&before) {
        host = replaced(&host, &name, &text(&before, &name));
    }
    assert!(!hints(&host).is_empty());
    assert_eq!(through(&host), merged_reference());
    // A writer's open removes them all: the merged segment holds skip lines
    // and has no hint, the others stand for no segment.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    assert!(hints(&host).is_empty(), "{:?}", hints(&host));
    assert_eq!(stdout(&mut host, &read_large()), merged_reference());
}

#[test]
fn a_hint_never_stands_for_a_segment_with_a_skip_line_whatever_its_name_or_content() {
    // Every hint of the old store planted over every name, beside a merged
    // store: none is used for the merged segment (a skip line is its first
    // or last line, or inside it), and a read is the reference.
    let before = multi();
    let merged = merged_multi();
    let any: Vec<String> = hints(&before);
    for from in &any {
        for to in &any {
            let attacked = replaced(&merged, to, &text(&before, from));
            assert_eq!(through(&attacked), merged_reference(), "{from} over {to}");
        }
    }
    // A merged store whose merged segment is cut or extended is refused
    // as it is without hints.
    let segs = segments(&merged);
    let mut cut = lines(&merged, &segs[0]);
    cut.pop();
    let attacked = replaced(&merged, &segs[0], &format!("{}\n", cut.join("\n")));
    let with = through(&attacked);
    let bare = through(&without(&attacked, |name| name.starts_with("hint.")));
    assert_eq!(with, bare);
    assert!(
        with.starts_with("S0002 ") || with.starts_with("S0005 "),
        "{with}"
    );
}

#[test]
fn hints_are_rebuilt_after_a_merge_for_the_segments_that_are_not_merged() {
    let mut host = merged_multi();
    // More records, closing new segments after the merge; the writer notes
    // them and keeps their hints, and a later open makes any that are
    // missing, but never one for the merged segment.
    let ops = format!(
        "{NO_POLICY}{}{}{}{}{}{}{}{}",
        limit(500),
        put("k4", 40),
        put("k5", 41),
        put("k6", 42),
        delete("k7"),
        put("k8", 43),
        put("k9", 44),
        put("k4", 45),
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    // The first segment the session closed was already there when it opened,
    // so its hint is made by the next writer's open.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    let segs = segments(&host);
    assert!(segs.len() >= 4, "{segs:?}");
    // The merged segment (the first) and the active one have no hint.
    let made = hints(&host);
    assert!(!made.is_empty());
    assert!(!made.contains(&"hint.000000000001".to_string()), "{made:?}");
    let want = stdout(&mut host, &read_full());
    assert_eq!(stdout(&mut host, &read_large()), want);
    // Every hint removed: the next writer makes the same ones again.
    let originals: BTreeMap<String, String> = made
        .iter()
        .map(|name| (name.clone(), text(&host, name)))
        .collect();
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &writing(NOTHING)), "done\n");
    let rebuilt: BTreeMap<String, String> = hints(&bare)
        .into_iter()
        .map(|name| (name.clone(), text(&bare, &name)))
        .collect();
    assert_eq!(rebuilt, originals);
    assert_eq!(stdout(&mut bare, &read_large()), want);
    // A merge again: the new segments go into the merged one, and their
    // hints go with them.
    let mut again = copy(&host);
    assert_eq!(stdout(&mut again, &writing(MERGE)), "done\n");
    assert!(hints(&again).is_empty(), "{:?}", hints(&again));
    // The values are the same; the scan is in the order of the kept records.
    let after = stdout(&mut again, &read_full());
    assert_eq!(stdout(&mut again, &read_large()), after);
    assert_eq!(
        after.lines().take(11).collect::<Vec<_>>(),
        want.lines().take(11).collect::<Vec<_>>()
    );
}

#[test]
fn a_crash_at_each_step_of_a_merge_leaves_a_store_that_opens_with_hints_or_without() {
    let mut host = CrashHost::new(multi());
    let out = run(
        &program(&writing(MERGE)),
        &mut host,
        &["prog.osk".to_string()],
    );
    assert_eq!(out.stdout, "done\n", "{out:#?}");
    let recording = host.into_recording();
    let mut seen = HashSet::new();
    let mut crashes = 0;
    let mut half = 0;
    // A crash before the rename leaves the store as it was; after it, the
    // merged one, whose scan is in the order of the records it kept.
    let allowed = [reference(), merged_reference()];
    recording.for_each_crash(Tears::Half, |crash| {
        let files = crash.fs.files_under("data");
        if !seen.insert(files.clone()) {
            return;
        }
        crashes += 1;
        let present = files.keys().any(|name| name.starts_with("hint."));
        let has_merge_tmp = files.contains_key("merge.tmp");
        let stale = segments(&crash.fs).len() > 2 && present;
        if has_merge_tmp || stale {
            half += 1;
        }
        // The store as the crash left it, and with its hints taken away.
        for bare in [false, true] {
            let mut fs = copy(&crash.fs);
            if bare {
                fs = without(&fs, |name| name.starts_with("hint."));
            }
            let read = run(&program(&read_large()), &mut fs, &["prog.osk".to_string()]);
            assert!(
                allowed.contains(&read.stdout),
                "{} bare={bare}",
                crash.describe()
            );
            let open = run(
                &program(&writing(NOTHING)),
                &mut fs,
                &["prog.osk".to_string()],
            );
            assert_eq!(open.stdout, "done\n", "{} bare={bare}", crash.describe());
            let read = run(&program(&read_large()), &mut fs, &["prog.osk".to_string()]);
            assert!(
                allowed.contains(&read.stdout),
                "{} bare={bare}",
                crash.describe()
            );
            let full = run(&program(&read_full()), &mut fs, &["prog.osk".to_string()]);
            assert!(
                allowed.contains(&full.stdout),
                "{} bare={bare}",
                crash.describe()
            );
            // No hint is left for a segment that is not there, or for a
            // merged one.
            for name in hints(&fs) {
                let first = name.trim_start_matches("hint.");
                let seg = if first == "000000000001" {
                    "log".to_string()
                } else {
                    format!("log.{first}")
                };
                let kept = segments(&fs).contains(&seg);
                let skipping = kept && lines(&fs, &seg).iter().any(|l| is_skip(l));
                assert!(kept && !skipping, "{} left {name}", crash.describe());
            }
        }
    });
    assert!(crashes > 10, "{crashes}");
    assert!(half >= 1, "no crash fell inside a merge");
}
