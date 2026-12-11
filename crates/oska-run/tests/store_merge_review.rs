// SPDX-License-Identifier: Apache-2.0
//! Review fixes of the merge and of `verify` for `std.store` (spec #1045,
//! ADR 0054, "As built (review of spec #1045)"): the newest file of the log
//! is never a stale segment that a writer would remove; `verify` checks a
//! stale segment as open does and reads a store of many segments a line at a
//! time; a merge that wrote no skip line leaves the format as it was; and a
//! merge changes the order that `scan` gives, which the guide says. The
//! programs are Oska programs; they also run natively on Linux and must
//! print the same (`common/mod.rs`). The helpers are in
//! `common/store_segment_merge.rs`; what a merge does is in
//! `store_segment_merge.rs`.
#![expect(
    clippy::expect_used,
    reason = "test code: a failed expect fails the test"
)]

mod common;
#[path = "common/store_segment_merge.rs"]
mod merge_common;

use merge_common::*;

// ---- the newest file is never a stale one ------------------------------------------------

#[test]
fn a_stale_file_that_is_the_newest_segment_is_refused_and_nothing_is_removed() {
    // The active segment is gone and an older copy of a merged-away input is
    // put back in its place. The input is genuine and inside the merged
    // segment, so it would be "stale" and removed, and the next write would
    // go to the file that was just removed: every write after it lost.
    let before = segmented();
    let input = before.file(&format!("data/{SEG_7}")).expect("input");
    let mut host = copy(&without(&merged(), &[SEG_10])).with_file(&format!("data/{SEG_7}"), input);
    assert_eq!(segments(&host), [FIRST_SEGMENT, SEG_7]);
    let files = without_lock(&host);
    // A reader and a verify refuse it.
    let out = stdout(&mut host, &format!("{}\n{VERIFY}", read_old()));
    assert!(
        out.starts_with("S0002 ") && out.contains("the active segment is missing"),
        "{out}"
    );
    assert!(out.ends_with("verify S0002\n"), "{out}");
    // A writer refuses it, and removes and writes nothing.
    let out = stdout(&mut host, &writing(&put("k6", 1)));
    assert!(
        out.starts_with("S0002 ") && out.contains("the active segment is missing"),
        "{out}"
    );
    assert_eq!(without_lock(&host), files);
}

#[test]
fn verify_checks_a_stale_segment_as_open_does() {
    // `verify` used to skip a segment that lies inside the one before it
    // without checking it. A forged one is `S0002` there as it is for open,
    // and a genuine one is fine.
    let before = segmented();
    let input = lines(&before, SEG_7).remove(0);
    let forged = input.replacen("\"seq\":7,", "\"seq\":7,\"skip\":7,", 1);
    assert_ne!(forged, input);
    let mut host = copy(&merged()).with_file(&format!("data/{SEG_7}"), &format!("{forged}\n"));
    assert_eq!(stdout(&mut host, VERIFY), "verify S0002\n");
    let mut host = copy(&merged()).with_file(
        &format!("data/{SEG_7}"),
        before.file(&format!("data/{SEG_7}")).expect("input"),
    );
    assert_eq!(stdout(&mut host, VERIFY), "verify ok\n");
}

const REPORT: &str = r#"    match store.verify(read, key) {
        Ok(r) => io.println(json.encode(r.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("verify {code}")?
        }
    }"#;

#[test]
fn verify_reads_a_store_of_many_segments_a_line_at_a_time_and_names_the_bad_record() {
    // A segment for each of 40 records. Verify no longer joins the log into
    // one text, and says what it said: how many lines checked and the first
    // bad record.
    let mut host = old_world();
    let mut ops = String::from(TINY);
    for i in 0..40 {
        ops.push_str(&put(&format!("k{}", 1 + i % 6), 100 + i));
    }
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    assert_eq!(segments(&host).len(), 41);
    assert_eq!(
        stdout(&mut host, REPORT),
        "{\"ok\":true,\"lines\":45,\"torn\":false,\"snapshot\":\"none\",\"bad_seq\":0,\"code\":\"\",\"why\":\"\",\"redacted\":0}\n"
    );
    // A byte changed in the record of segment 30 (record 30).
    let name = "log.000000000030";
    let mut line = lines(&host, name).remove(0).into_bytes();
    let at = line.len() - 3;
    line[at] = if line[at] == b'0' { b'1' } else { b'0' };
    let mut damaged = copy(&host).with_file(
        &format!("data/{name}"),
        &format!("{}\n", String::from_utf8(line).expect("ascii")),
    );
    let out = stdout(&mut damaged, REPORT);
    assert!(
        out.starts_with("{\"ok\":false,\"lines\":29,\"torn\":false,\"snapshot\":\"none\",\"bad_seq\":30,\"code\":\"S0002\""),
        "{out}"
    );
    // A segment taken out of the middle.
    let mut missing = without(&host, &["log.000000000030"]);
    let out = stdout(&mut missing, REPORT);
    assert!(
        out.starts_with("{\"ok\":false,\"lines\":29,\"torn\":false,\"snapshot\":\"none\",\"bad_seq\":30,\"code\":\"S0002\""),
        "{out}"
    );
}

// ---- a merge and the format, and the order of a scan ------------------------------------------

#[test]
fn a_merge_that_wrote_no_skip_line_leaves_the_format_as_it_was() {
    // A snapshot leaves the one record the snapshot ends at; three more keys
    // are written, one to a segment, and the closed segments are all live: a
    // merge writes no skip line, so the store is not in version 5.
    let mut host = old_world();
    let ops = format!(
        "{SNAPSHOT}{TINY}{}{}{}{MERGE}{}",
        put("k7", 1),
        put("k8", 2),
        put("k9", 3),
        DESCRIBE_FORMAT
    );
    let out = stdout(&mut host, &writing(&ops));
    assert!(out.starts_with("merged 3 3 0\n"), "{out}");
    assert!(out.contains("\nformat 2\n"), "{out}");
    assert!(
        lines(&host, FIRST_SEGMENT).iter().all(|l| !is_skip(l)),
        "a skip line was written"
    );
    let described = stdout(&mut host, DESCRIBE);
    assert!(described.starts_with("{\"format\":2,"), "{described}");
    // A merge that does drop records is version 5, in the session and after.
    let mut host = segmented();
    let out = stdout(&mut host, &writing(&format!("{MERGE}{DESCRIBE_FORMAT}")));
    assert!(out.contains("\nformat 5\n"), "{out}");
    assert!(stdout(&mut host, DESCRIBE).starts_with("{\"format\":5,"));
}

const DESCRIBE: &str = r#"    match store.describe(read, key, codec) {
        Ok(d) => io.println(json.encode(d.to_json()))?
        Err(e) => {
            let code = e.code()
            io.println("{code}")?
        }
    }"#;

const DESCRIBE_FORMAT: &str = r#"        let d = st.describe()
        let f = d.format
        let _ = io.println("format {f}")
"#;

const ORDER: &str = r#"    match store.read(read, key, codec) {
        Ok(rd) => {
            match rd.scan(store.Query.all(), 100) {
                Ok(rows) => {
                    for row in rows {
                        let k = row.key
                        io.println("row {k}")?
                    }
                }
                Err(e) => {
                    let code = e.code()
                    io.println("scan {code}")?
                }
            }
        }
        Err(e) => {
            let code = e.code()
            io.println("{code}")?
        }
    }"#;

#[test]
fn a_merge_moves_a_key_to_the_place_of_its_surviving_record_in_a_scan() {
    // Documented (the store guide, "Merging segments"): `scan` gives keys in
    // the order of their first write among the records that are left. `k7`
    // is written first (record 6), then `k8` (7), then `k7` again (8): before
    // a merge the scan has `k7` before `k8`, after it record 6 is gone and
    // `k7` stands where record 8 is, after `k8`. `k1` kept its first record
    // and keeps its place.
    let mut host = old_world();
    let ops = format!(
        "{TINY}{}{}{}{}",
        put("k7", 1),
        put("k8", 1),
        put("k7", 2),
        put("k9", 1)
    );
    assert_eq!(stdout(&mut host, &writing(&ops)), "done\n");
    let unmerged = stdout(&mut host, ORDER);
    let out = stdout(&mut host, &writing(MERGE));
    assert!(out.starts_with("merged 4 "), "{out}");
    let merged_order = stdout(&mut host, ORDER);
    let keys = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| ["row k7", "row k8", "row k9"].contains(l))
            .map(str::to_string)
            .collect()
    };
    assert_eq!(
        keys(&unmerged),
        ["row k7", "row k8", "row k9"],
        "{unmerged}"
    );
    assert_eq!(
        keys(&merged_order),
        ["row k8", "row k7", "row k9"],
        "{merged_order}"
    );
    // The same keys, and the old ones where they were.
    let mut a: Vec<&str> = unmerged.lines().collect();
    let mut b: Vec<&str> = merged_order.lines().collect();
    assert_eq!(a.first(), b.first());
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b);
}

fn seq_of(line: &str) -> usize {
    let rest = line.split("\"seq\":").nth(1).expect("a header with a seq");
    rest.split(',')
        .next()
        .expect("a number")
        .parse()
        .expect("a whole number")
}

#[test]
fn the_line_of_an_error_counts_records_past_a_skip_line() {
    // A skip line stands for several records, so the n-th line of a merged
    // segment is not record n. An error names the record's number (the
    // store guide, "Crashes and damage"): it did name the line, and drifted.
    let host = merged();
    let all = lines(&host, FIRST_SEGMENT);
    let at = all
        .iter()
        .rposition(|l| !is_skip(l))
        .expect("a live record");
    assert!(all[..at].iter().any(|l| is_skip(l)), "{all:?}");
    let seq = seq_of(&all[at]);
    assert!(seq > at + 1, "the segment's lines do not drift: {seq} {at}");
    let mut bytes = all[at].clone().into_bytes();
    let flip = bytes.len() - 3;
    bytes[flip] = if bytes[flip] == b'0' { b'1' } else { b'0' };
    let mut changed = all.clone();
    changed[at] = String::from_utf8(bytes).expect("ascii");
    let mut damaged = copy(&host).with_file("data/log", &format!("{}\n", changed.join("\n")));
    let out = stdout(&mut damaged, &read_old());
    assert!(
        out.starts_with("S0002 ") && out.contains(&format!("line {seq}:")),
        "wanted line {seq}: {out}"
    );
}

#[test]
fn a_reader_made_before_a_merge_fails_with_s0001_or_s0002_and_never_another_value() {
    // The merged segment keeps the name of the first input (`log`), and the
    // other inputs are removed. A reader from `read_only` of a store on
    // demand reads each value from the place it had: a record of a removed
    // segment is `S0001` (a file that is gone), a record of the first input
    // finds other bytes at its old place (`S0002`, the hash is not the one the
    // open saw), and a record of the active segment, which a merge never
    // touches, reads. No read gives another record's value (the guide says
    // so in "Merging segments").
    let mut host = segmented();
    let ops = format!(
        r#"        let rd = st.read_only()
{MERGE}
        for name in ["k1", "k2", "k3", "k4", "k5"] {{
            match rd.try_get(name) {{
                Ok(Some(item)) => {{
                    let n = item.qty
                    let _ = io.println("{{name}}={{n}}")
                }}
                Ok(None) => {{
                    let _ = io.println("{{name}}=-")
                }}
                Err(e) => {{
                    let code = e.code()
                    let _ = io.println("{{name}} ERR {{code}}")
                }}
            }}
        }}
"#
    );
    let out = stdout(&mut host, &writing_large(&ops));
    assert!(out.starts_with("merged 5 "), "{out}");
    let reads: Vec<&str> = out.lines().filter(|l| l.starts_with('k')).collect();
    assert_eq!(
        reads,
        [
            "k1 ERR S0002",
            "k2=14",
            "k3 ERR S0002",
            "k4 ERR S0001",
            "k5 ERR S0001"
        ],
        "{out}"
    );
}
