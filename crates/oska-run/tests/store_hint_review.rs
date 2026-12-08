// SPDX-License-Identifier: Apache-2.0
//! Review fixes of the hint files of `std.store` (spec #1045, ADR 0054, "As
//! built (review of spec #1045)"): a hint file with a line longer than any
//! the store writes is ignored and never read whole; `open_unprotected` (and
//! `open`) make no hint file, at open or when a segment closes, because they
//! read every record and use none; and `store.upgrade` (with `replace_key` and
//! `recover_key`, which share its reading) reads the interior of a hinted
//! segment, which open on demand skips, before it signs a checkpoint at the
//! head. The slow cases are built without a checkpoint over
//! `fixtures/store_v0_log`; each program also runs natively on Linux and must
//! print the same (`common/mod.rs`) unless it is a `quick` one. The helpers
//! are in `common/store_hint_files.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_hint_files.rs"]
mod hint_common;

use hint_common::*;

#[test]
fn a_plain_writer_makes_no_hint_at_open_or_when_a_segment_closes() {
    // `open_unprotected` (like `open`) reads every record and uses no hint, so
    // a hint made at its open would be a second read of each closed segment
    // for a file that open ignores. Only the writers on demand make them.
    let mut host = without(&multi(), |file| file.starts_with("hint."));
    assert!(hints(&host).is_empty());
    assert_eq!(stdout(&mut host, &writing_plain(NOTHING)), "done\n");
    assert!(
        hints(&host).is_empty(),
        "a plain open made hints: {:?}",
        hints(&host)
    );
    // The writer on demand makes them, so the check above could fail.
    assert_eq!(stdout(&mut host, &writing(NOTHING)), "done\n");
    assert!(hints(&host).len() >= 4, "{:?}", hints(&host));
    // A plain writer keeps the hints that are there (they stand for closed
    // segments), and makes none for the segments it closes; the writer on
    // demand makes one for each.
    let ops = format!(
        "{NO_POLICY}{}{}{}{}",
        limit(300),
        put("k1", 1),
        put("k2", 2),
        put("k3", 3)
    );
    let before = hints(&host);
    assert_eq!(stdout(&mut host, &writing_plain(&ops)), "done\n");
    assert_eq!(hints(&host), before);
    let mut plain = old_world();
    assert_eq!(stdout(&mut plain, &writing_plain(&ops)), "done\n");
    assert!(segments(&plain).len() >= 3, "{:?}", segments(&plain));
    assert!(hints(&plain).is_empty(), "{:?}", hints(&plain));
    let mut large = old_world();
    assert_eq!(stdout(&mut large, &writing(&ops)), "done\n");
    assert_eq!(segments(&large), segments(&plain));
    assert!(hints(&large).len() >= 2, "{:?}", hints(&large));
}

#[test]
fn a_hint_file_with_no_line_break_longer_than_any_line_is_ignored() {
    // The chunked reader stops at the longest line a store writes
    // (16,781,312 bytes), so a hint file of any size with no line break is
    // read no further than that, and the segment is read in full.
    let host = multi();
    let want = reference();
    let name = hints(&host).into_iter().next().expect("a hint");
    let attacked = replaced(&host, &name, &"a".repeat(17_000_000));
    assert_eq!(through(&attacked), want);
}

#[test]
fn upgrade_reads_the_interior_of_a_hinted_segment_that_open_on_demand_skips() {
    // `upgrade` signs a checkpoint at the head, so it must check every record
    // as `open` does, hint files or not: a record that no key points at, in
    // the interior of a hinted segment, is read by it. (`replace_key` and
    // `recover_key` share the code and need a protected store, which is slow
    // to build here.)
    let host = multi();
    let want = reference();
    let mut damaged = None;
    'search: for name in segments(&host) {
        let n = lines(&host, &name).len();
        for i in 1..n.saturating_sub(1) {
            let mut seg: Vec<String> = lines(&host, &name);
            let flip = seg[i].len() - 3;
            let mut bytes = seg[i].clone().into_bytes();
            bytes[flip] = if bytes[flip] == b'0' { b'1' } else { b'0' };
            seg[i] = String::from_utf8(bytes).expect("ascii");
            let world = replaced(&host, &name, &format!("{}\n", seg.join("\n")));
            if quick(&mut copy(&world), &read_large()) == want {
                damaged = Some(world);
                break 'search;
            }
        }
    }
    let damaged = damaged.expect("a record that no key points at, in a hinted segment");
    let mut refused = copy(&damaged);
    assert_eq!(quick(&mut refused, UPGRADE), "upgrade S0002\n");
    assert!(
        refused.file("data/protected").is_none(),
        "a marker was written"
    );
    assert!(
        refused.file("cp/checkpoint").is_none(),
        "a checkpoint was signed"
    );
    // The same store, undamaged, is upgraded.
    let mut sound = copy(&host);
    assert_eq!(quick(&mut sound, UPGRADE), "upgraded\n");
    assert!(sound.file("data/protected").is_some());
}

const UPGRADE: &str = r#"    match store.upgrade(read, dir, key, codec, cp) {
        Ok(_) => io.println("upgraded")?
        Err(e) => {
            let code = e.code()
            io.println("upgrade {code}")?
        }
    }"#;
