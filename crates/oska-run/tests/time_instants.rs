// SPDX-License-Identifier: Apache-2.0
//! `std.time` instants, durations and fixed offsets (spec #937, ticket
//! #939): the fixed test clock, exact arithmetic, errors instead of
//! wrapped values, and use as keys of a `Map`, a `Set` and a `SortedSet`.
//! Every program also runs natively and must print the same.

mod common;

use common::{assert_refused, assert_runs, test_fake};
use oska_run::TestStatus;

const MIN_MILLIS: i64 = -62135596800000;
const MAX_MILLIS: i64 = 253402300799999;

fn main_with(body: &str) -> String {
    format!("use std.time\n\nfn main(io: Stdout, clock: Clock) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n")
}

#[test]
fn now_on_the_fixed_test_clock_is_the_same_every_run() {
    // `t.clock` is fixed at the Unix epoch, so a test of time-dependent
    // code gives the same instant on every run.
    let src = "use std.time\n\ntest \"now is the epoch\" {\n    let first = time.now(t.clock)\n    let second = time.now(t.clock)\n    t.assert_eq(first.to_millis(), 0)\n    t.assert_eq(second.to_millis(), 0)\n    t.assert_eq(first.to_rfc3339(), \"1970-01-01T00:00:00.000Z\")\n}\n";
    for _ in 0..2 {
        let report = test_fake(src);
        assert!(
            !report.tests.is_empty()
                && report.tests.iter().all(|t| t.status == TestStatus::Passed),
            "{report:#?}"
        );
    }
}

#[test]
fn the_ends_of_the_range_are_instants_and_one_past_them_is_an_error() {
    let src = main_with(&format!(
        r#"    let cases = [{}, {}, {}, {}]
    for ms in cases {{
        match time.instant_from_millis(ms) {{
            Ok(i) => {{
                let text = i.to_rfc3339()
                io.println("ok {{text}}")?
            }}
            Err(e) => io.println("{{e}}")?
        }}
    }}"#,
        MIN_MILLIS - 1,
        MIN_MILLIS,
        MAX_MILLIS,
        MAX_MILLIS + 1
    ));
    let out = format!(
        "time.range: an instant is from year 1 to year 9999 ({MIN_MILLIS} to {MAX_MILLIS} milliseconds); got {}\nok 0001-01-01T00:00:00.000Z\nok 9999-12-31T23:59:59.999Z\ntime.range: an instant is from year 1 to year 9999 ({MIN_MILLIS} to {MAX_MILLIS} milliseconds); got {}\n",
        MIN_MILLIS - 1,
        MAX_MILLIS + 1
    );
    assert_runs(&src, &[], &out);
}

#[test]
fn adding_past_either_end_is_an_error_and_never_wraps() {
    // The attack: a duration that would wrap an `Int` addition, or step
    // past year 9999, must be refused. Without the range check the sum
    // below wraps to a negative count of milliseconds.
    let src = main_with(
        r#"    let last = time.instant_from_millis(253402300799999).unwrap_or(time.Instant.epoch())
    let first = time.instant_from_millis(-62135596800000).unwrap_or(time.Instant.epoch())
    let huge = time.Duration.of_millis(9223372036854775807)
    let tiny = time.Duration.of_millis(1)
    let tests = [last.add(huge), last.add(tiny), first.sub(tiny), first.add(huge), last.sub(huge)]
    for r in tests {
        match r {
            Ok(i) => {
                let text = i.to_rfc3339()
                io.println("ok {text}")?
            }
            Err(e) => io.println("{e.code}")?
        }
    }
    match first.sub(time.Duration.of_millis(-9223372036854775807 - 1)) {
        Ok(i) => io.println("ok")?
        Err(e) => io.println("min: {e.code}")?
    }"#,
    );
    assert_runs(
        &src,
        &[],
        "time.range\ntime.range\ntime.range\ntime.range\ntime.range\nmin: time.range\n",
    );
}

#[test]
fn duration_arithmetic_is_exact_and_overflow_is_an_error() {
    let src = main_with(
        r#"    let day = time.Duration.of_days(1).unwrap_or(time.Duration.zero())
    let week = time.Duration.of_days(7).unwrap_or(time.Duration.zero())
    let hours = time.Duration.of_hours(25).unwrap_or(time.Duration.zero())
    let a = day.to_millis()
    let b = week.to_millis()
    let c = hours.to_millis()
    io.println("{a} {b} {c}")?
    match time.Duration.of_days(106751991167301) {
        Ok(d) => io.println("ok")?
        Err(e) => io.println("days: {e.code}")?
    }
    match time.Duration.of_seconds(9223372036854776) {
        Ok(d) => io.println("ok")?
        Err(e) => io.println("seconds: {e.code}")?
    }
    let big = time.Duration.of_millis(9223372036854775807)
    match big.add(time.Duration.of_millis(1)) {
        Ok(d) => io.println("ok")?
        Err(e) => io.println("add: {e.code}")?
    }
    let small = time.Duration.of_millis(-9223372036854775807 - 1)
    match small.add(time.Duration.of_millis(-1)) {
        Ok(d) => io.println("ok")?
        Err(e) => io.println("add low: {e.code}")?
    }
    match small.negate() {
        Ok(d) => io.println("ok")?
        Err(e) => io.println("negate: {e.code}")?
    }
    match small.sub(time.Duration.of_millis(1)) {
        Ok(d) => io.println("ok")?
        Err(e) => io.println("sub: {e.code}")?
    }
    let fine = big.sub(big).unwrap_or(big)
    let z = fine.to_millis()
    io.println("zero {z}")?"#,
    );
    assert_runs(
        &src,
        &[],
        "86400000 604800000 90000000\ndays: time.overflow\nseconds: time.overflow\nadd: time.overflow\nadd low: time.overflow\nnegate: time.overflow\nsub: time.overflow\nzero 0\n",
    );
}

#[test]
fn instants_and_durations_order_and_compare() {
    let src = main_with(
        r#"    let a = time.Instant.of_millis(1000).unwrap_or(time.Instant.epoch())
    let b = time.Instant.of_millis(5000).unwrap_or(time.Instant.epoch())
    let gap = b.since(a).to_millis()
    let back = a.since(b).to_millis()
    io.println("{gap} {back}")?
    let order = match a.cmp(b) {
        Ordering.Less => "less"
        Ordering.Equal => "equal"
        Ordering.Greater => "greater"
    }
    if order == "less" && a == a && a != b {
        io.println("ordered")?
    }
    if a.is_before(b) && b.is_after(a) {
        io.println("before and after")?
    }
    let secs = b.to_seconds()
    let neg = time.Instant.of_millis(-1).unwrap_or(a).to_seconds()
    io.println("{secs} {neg}")?
    let d1 = time.Duration.of_millis(3)
    let d2 = time.Duration.of_millis(-3)
    let shorter = match d2.cmp(d1) {
        Ordering.Less => true
        _ => false
    }
    if shorter && d2.is_negative() {
        io.println("durations")?
    }"#,
    );
    assert_runs(
        &src,
        &[],
        "4000 -4000\nordered\nbefore and after\n5 -1\ndurations\n",
    );
}

#[test]
fn instants_and_durations_are_keys_of_maps_and_sets() {
    let src = main_with(
        r#"    var seen: Map<time.Instant, Int> = Map.new()
    seen.put(time.Instant.of_millis(30).unwrap_or(time.Instant.epoch()), 3)
    seen.put(time.Instant.of_millis(10).unwrap_or(time.Instant.epoch()), 1)
    seen.put(time.Instant.of_millis(30).unwrap_or(time.Instant.epoch()), 33)
    let n = seen.len()
    let v = seen.get(time.Instant.of_millis(30).unwrap_or(time.Instant.epoch())).unwrap_or(0)
    io.println("{n} {v}")?
    var lengths: Set<time.Duration> = Set.new()
    lengths.add(time.Duration.of_millis(5))
    lengths.add(time.Duration.of_millis(5))
    lengths.add(time.Duration.of_millis(6))
    let m = lengths.len()
    io.println("{m}")?
    var sorted: SortedSet<time.Instant> = SortedSet.new()
    sorted.add(time.Instant.of_millis(300).unwrap_or(time.Instant.epoch()))
    sorted.add(time.Instant.of_millis(-5).unwrap_or(time.Instant.epoch()))
    sorted.add(time.Instant.of_millis(100).unwrap_or(time.Instant.epoch()))
    for i in sorted.to_list() {
        let ms = i.to_millis()
        io.println("{ms}")?
    }
    var by_date: SortedMap<time.Date, String> = SortedMap.new()
    by_date.put(time.Date.of(2026, 3, 1).unwrap_or(time.Date.epoch()), "march")
    by_date.put(time.Date.of(2025, 12, 31).unwrap_or(time.Date.epoch()), "new year's eve")
    for e in by_date.to_list() {
        let day = e.key.to_iso()
        let what = e.value
        io.println("{day} {what}")?
    }"#,
    );
    assert_runs(
        &src,
        &[],
        "2 33\n2\n-5\n100\n300\n2025-12-31 new year's eve\n2026-03-01 march\n",
    );
}

#[test]
fn offsets_are_whole_seconds_within_eighteen_hours() {
    let src = main_with(
        r#"    let cases = [64800, -64800, 64801, -64801, 0, 19800]
    for s in cases {
        match time.Offset.of_seconds(s) {
            Ok(o) => {
                let n = o.seconds()
                io.println("ok {n}")?
            }
            Err(e) => io.println("{e.code}")?
        }
    }
    match time.Offset.of_hours_minutes(5, 30) {
        Ok(o) => {
            let n = o.seconds()
            io.println("5:30 is {n}")?
        }
        Err(e) => io.println("{e.code}")?
    }
    match time.Offset.of_hours_minutes(-3, -30) {
        Ok(o) => {
            let n = o.seconds()
            io.println("-3:30 is {n}")?
        }
        Err(e) => io.println("{e.code}")?
    }
    match time.Offset.of_hours_minutes(19, 0) {
        Ok(o) => io.println("ok")?
        Err(e) => io.println("19h {e.code}")?
    }"#,
    );
    assert_runs(
        &src,
        &[],
        "ok 64800\nok -64800\ntime.offset\ntime.offset\nok 0\nok 19800\n5:30 is 19800\n-3:30 is -12600\n19h time.offset\n",
    );
}

#[test]
fn a_time_value_is_not_made_from_a_bare_int_outside_the_module() {
    // The fields are private, so a program cannot build an instant that
    // skips the range check.
    assert_refused(
        &main_with("    let i = time.Instant(millis: 99999999999999999)\n    let ms = i.to_millis()\n    io.println(\"{ms}\")?"),
        "E0360",
    );
}
