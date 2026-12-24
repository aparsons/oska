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
//!
//! This file: what a hint holds, what open does with it, and a snapshot. The
//! attacks on a hint are in `store_hint_attacks.rs`, the checkpoint and the
//! crash sweeps in `store_hint_sweeps.rs`, and a merge in
//! `store_hint_merge.rs`; the helpers are in `common/store_hint_files.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use hint_common::*;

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
    // The one test that also builds natively: the read through the hints, and
    // the full replay it is compared with.
    assert_eq!(stdout_differential(&mut host, &read_large()), reference());
    // Without the hints, the same.
    let mut bare = without(&host, |name| name.starts_with("hint."));
    assert_eq!(stdout(&mut bare, &read_large()), reference());
    // A writer opened on demand goes on from the same state, and what it
    // writes is read back through the hints by the next open.
    let ops = format!("{}{}", put("k1", 31), delete("k6"));
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let after = stdout(&mut host, &read_large());
    let full = stdout_differential(&mut host, &read_full());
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
