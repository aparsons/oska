// SPDX-License-Identifier: Apache-2.0
//! `std.time` civil dates, times of day and date-times, and calendar
//! arithmetic (spec #937, ticket #940). The expected values come from a
//! second implementation in this file, which counts days by year and month
//! tables (the ordinal-date method), where `std.time` uses the
//! civil-days algorithm. Every program also runs natively.

mod common;

use common::assert_runs;

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn month_days(y: i64, m: i64) -> i64 {
    [
        31,
        if is_leap(y) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][(m - 1) as usize]
}

/// Days since 1970-01-01 by the ordinal-date method.
fn epoch_day(y: i64, m: i64, d: i64) -> i64 {
    let before_year = 365 * (y - 1) + (y - 1) / 4 - (y - 1) / 100 + (y - 1) / 400;
    let before_month: i64 = (1..m).map(|k| month_days(y, k)).sum();
    before_year + before_month + d - 719163
}

fn weekday(epoch: i64) -> i64 {
    (epoch + 3).rem_euclid(7) + 1
}

fn main_with(body: &str) -> String {
    format!(
        "use std.time\n\nfn main(io: Stdout) -> Result<(), IoError> {{\n{body}\n    Ok(())\n}}\n"
    )
}

/// The dates the tests walk: both ends, the leap and non-leap centuries,
/// leap days, month ends, and the days around 1970.
const DATES: &[(i64, i64, i64)] = &[
    (1, 1, 1),
    (1, 12, 31),
    (4, 2, 29),
    (100, 2, 28),
    (100, 3, 1),
    (1582, 10, 15),
    (1899, 12, 31),
    (1900, 2, 28),
    (1900, 3, 1),
    (1969, 12, 31),
    (1970, 1, 1),
    (1970, 1, 2),
    (2000, 2, 29),
    (2000, 12, 31),
    (2024, 2, 29),
    (2026, 11, 29),
    (2100, 2, 28),
    (2100, 3, 1),
    (2400, 2, 29),
    (9999, 2, 28),
    (9999, 12, 30),
    (9999, 12, 31),
];

#[test]
fn dates_agree_with_the_ordinal_date_method() {
    let rows: Vec<String> = DATES
        .iter()
        .map(|(y, m, d)| format!("({y}, {m}, {d})"))
        .collect();
    let body = format!(
        r#"    let dates = [{}]
    for d in dates {{
        match time.Date.of(d.at(0), d.at(1), d.at(2)) {{
            Ok(date) => {{
                let e = date.to_epoch_day()
                let w = date.weekday()
                let o = date.day_of_year()
                let text = date.to_iso()
                let back = match time.Date.of_epoch_day(e) {{
                    Ok(b) => b.to_iso()
                    Err(x) => x.code
                }}
                io.println("{{text}} {{e}} {{w}} {{o}} {{back}}")?
            }}
            Err(x) => io.println("{{x.code}}")?
        }}
    }}"#,
        DATES
            .iter()
            .map(|(y, m, d)| format!("[{y}, {m}, {d}]"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = rows;
    let mut expected = String::new();
    for &(y, m, d) in DATES {
        let e = epoch_day(y, m, d);
        let ordinal: i64 = (1..m).map(|k| month_days(y, k)).sum::<i64>() + d;
        let text = format!("{y:04}-{m:02}-{d:02}");
        expected += &format!("{text} {e} {} {ordinal} {text}\n", weekday(e));
    }
    assert_runs(&main_with(&body), &[], &expected);
}

#[test]
fn every_day_of_a_stride_round_trips_through_the_epoch_day() {
    // Every 4999th epoch day over the whole range, and the last days.
    let body = r#"    var day = -719162
    var bad = 0
    var count = 0
    while day <= 2932896 {
        match time.Date.of_epoch_day(day) {
            Ok(date) => {
                if date.to_epoch_day() != day {
                    bad = bad + 1
                }
                let y = date.year()
                let m = date.month()
                let d = date.day()
                match time.Date.of(y, m, d) {
                    Ok(again) => {
                        if again.to_epoch_day() != day {
                            bad = bad + 1
                        }
                    }
                    Err(x) => {
                        bad = bad + 1
                    }
                }
            }
            Err(x) => {
                bad = bad + 1
            }
        }
        count = count + 1
        day = day + 4999
    }
    io.println("{count} {bad}")?"#;
    let count = (2932896 - (-719162)) / 4999 + 1;
    assert_runs(&main_with(body), &[], &format!("{count} 0\n"));
}

#[test]
fn the_epoch_days_of_the_ends_and_one_past_them() {
    let body = r#"    let days = [-719163, -719162, 2932896, 2932897]
    for n in days {
        match time.Date.of_epoch_day(n) {
            Ok(d) => io.println("ok {d.to_iso()}")?
            Err(x) => io.println("{x.code}")?
        }
    }"#
    .replace("{d.to_iso()}", "{t}")
    .replace("Ok(d) => io.println(\"ok {t}\")?", "Ok(d) => {\n                let t = d.to_iso()\n                io.println(\"ok {t}\")?\n            }");
    assert_runs(
        &main_with(&body),
        &[],
        "time.range\nok 0001-01-01\nok 9999-12-31\ntime.range\n",
    );
}

#[test]
fn leap_years_follow_the_gregorian_rule_and_invalid_dates_are_errors() {
    let body = r#"    let years = [1900, 2000, 2024, 2100, 2400, 1, 4, 9999]
    for y in years {
        let leap = if time.is_leap_year(y) { "true" } else { "false" }
        io.println("{y} {leap}")?
    }
    let bad = [[2025, 2, 29], [1900, 2, 29], [2100, 2, 29], [2026, 4, 31], [2026, 13, 1], [2026, 0, 1], [2026, 1, 0], [0, 1, 1], [10000, 1, 1], [-5, 1, 1]]
    for b in bad {
        match time.Date.of(b.at(0), b.at(1), b.at(2)) {
            Ok(d) => io.println("ok")?
            Err(x) => io.println("{x.code}")?
        }
    }
    match time.Date.of(2000, 2, 30) {
        Ok(d) => io.println("ok")?
        Err(x) => io.println("{x.message}")?
    }
    match time.days_in_month(2024, 2) {
        Ok(n) => io.println("feb 2024 {n}")?
        Err(x) => io.println("{x.code}")?
    }
    match time.days_in_month(2024, 13) {
        Ok(n) => io.println("{n}")?
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "1900 false\n2000 true\n2024 true\n2100 false\n2400 true\n1 false\n4 true\n9999 false\n\
         time.date\ntime.date\ntime.date\ntime.date\ntime.date\ntime.date\ntime.date\ntime.range\ntime.range\ntime.range\n\
         month 2 of 2000 has 29 days; got day 30\nfeb 2024 29\ntime.date\n",
    );
}

#[test]
fn one_month_after_31_january_is_the_last_day_of_february() {
    // The documented rule: the day stays unless the month is shorter, and
    // then it is the month's last day.
    // (year, month, day, months to add, the date expected)
    type Case = (i64, i64, i64, i64, (i64, i64, i64));
    let cases: &[Case] = &[
        (2026, 1, 31, 1, (2026, 2, 28)),
        (2024, 1, 31, 1, (2024, 2, 29)),
        (2026, 3, 30, 1, (2026, 4, 30)),
        (2026, 3, 31, 1, (2026, 4, 30)),
        (2026, 3, 31, -1, (2026, 2, 28)),
        (2026, 1, 31, 13, (2027, 2, 28)),
        (2026, 12, 15, 1, (2027, 1, 15)),
        (2026, 1, 15, -1, (2025, 12, 15)),
        (2026, 1, 31, 0, (2026, 1, 31)),
        (2000, 2, 29, 12, (2001, 2, 28)),
        (2000, 2, 29, 48, (2004, 2, 29)),
        (2000, 2, 29, -12, (1999, 2, 28)),
        (2026, 6, 15, -300, (2001, 6, 15)),
    ];
    let list: Vec<String> = cases
        .iter()
        .map(|(y, m, d, n, _)| format!("[{y}, {m}, {d}, {n}]"))
        .collect();
    let body = format!(
        r#"    let cases = [{}]
    for c in cases {{
        let start = time.Date.of(c.at(0), c.at(1), c.at(2)).unwrap_or(time.Date.epoch())
        match start.add_months(c.at(3)) {{
            Ok(d) => {{
                let t = d.to_iso()
                io.println("{{t}}")?
            }}
            Err(x) => io.println("{{x.code}}")?
        }}
    }}"#,
        list.join(", ")
    );
    let mut expected = String::new();
    for (_, _, _, _, (y, m, d)) in cases {
        expected += &format!("{y:04}-{m:02}-{d:02}\n");
    }
    assert_runs(&main_with(&body), &[], &expected);
}

#[test]
fn month_and_year_steps_stop_at_the_ends_of_the_range() {
    let body = r#"    let last = time.Date.of(9999, 12, 31).unwrap_or(time.Date.epoch())
    let first = time.Date.of(1, 1, 1).unwrap_or(time.Date.epoch())
    let results = [last.add_months(1), first.add_months(-1), last.add_years(1), first.add_years(-1), last.add_days(1), first.add_days(-1), last.add_months(1000000000), first.add_days(9223372036854775807), last.add_years(-9998), first.add_years(9998)]
    for r in results {
        match r {
            Ok(d) => {
                let t = d.to_iso()
                io.println("ok {t}")?
            }
            Err(x) => io.println("{x.code}")?
        }
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "time.range\ntime.range\ntime.range\ntime.range\ntime.range\ntime.range\ntime.range\ntime.range\nok 0001-12-31\nok 9999-01-01\n",
    );
}

#[test]
fn end_and_start_of_month_and_days_between_dates() {
    let body = r#"    let d = time.Date.of(2024, 2, 10).unwrap_or(time.Date.epoch())
    let e = d.end_of_month().to_iso()
    let s = d.start_of_month().to_iso()
    let other = time.Date.of(2024, 3, 1).unwrap_or(time.Date.epoch())
    let n = d.days_until(other)
    let m = other.days_until(d)
    io.println("{e} {s} {n} {m}")?
    let plus = d.add_days(20).unwrap_or(d).to_iso()
    let minus = d.add_days(-10).unwrap_or(d).to_iso()
    io.println("{plus} {minus}")?"#;
    assert_runs(
        &main_with(body),
        &[],
        "2024-02-29 2024-02-01 20 -20\n2024-03-01 2024-01-31\n",
    );
}

#[test]
fn times_of_day_reject_every_out_of_range_field() {
    let body = r#"    let cases = [[0, 0, 0, 0], [23, 59, 59, 999], [24, 0, 0, 0], [-1, 0, 0, 0], [0, 60, 0, 0], [0, 0, 60, 0], [0, 0, 0, 1000], [0, 0, 0, -1]]
    for c in cases {
        match time.TimeOfDay.of(c.at(0), c.at(1), c.at(2), c.at(3)) {
            Ok(t) => {
                let text = t.to_iso()
                let ms = t.to_millis_of_day()
                io.println("{text} {ms}")?
            }
            Err(x) => io.println("{x.code}")?
        }
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "00:00:00.000 0\n23:59:59.999 86399999\ntime.time\ntime.time\ntime.time\ntime.time\ntime.time\ntime.time\n",
    );
}

#[test]
fn date_times_convert_to_and_from_instants_at_fixed_offsets() {
    let body = r#"    let date = time.Date.of(2026, 11, 29).unwrap_or(time.Date.epoch())
    let clock_time = time.TimeOfDay.of(1, 6, 4, 500).unwrap_or(time.TimeOfDay.midnight())
    let local = time.DateTime.of(date, clock_time)
    let minus6 = time.Offset.of_hours_minutes(-6, 0).unwrap_or(time.Offset.utc())
    match local.to_instant(minus6) {
        Ok(i) => {
            let ms = i.to_millis()
            let utc = i.to_rfc3339()
            io.println("{ms} {utc}")?
            match i.to_datetime(minus6) {
                Ok(back) => {
                    let t = back.to_iso()
                    io.println("{t}")?
                }
                Err(x) => io.println("{x.code}")?
            }
        }
        Err(x) => io.println("{x.code}")?
    }
    let epoch = time.DateTime.of(time.Date.epoch(), time.TimeOfDay.midnight())
    let ahead = time.Offset.of_hours_minutes(5, 45).unwrap_or(time.Offset.utc())
    match epoch.to_instant(ahead) {
        Ok(i) => {
            let ms = i.to_millis()
            io.println("{ms}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    let first = time.DateTime.of(time.Date.of(1, 1, 1).unwrap_or(time.Date.epoch()), time.TimeOfDay.midnight())
    match first.to_instant(minus6) {
        Ok(i) => io.println("ok")?
        Err(x) => io.println("first {x.code}")?
    }
    match first.to_instant(ahead) {
        Ok(i) => io.println("ok")?
        Err(x) => io.println("first ahead {x.code}")?
    }
    let last_instant = time.instant_from_millis(253402300799999).unwrap_or(time.Instant.epoch())
    match last_instant.to_datetime(ahead) {
        Ok(d) => io.println("ok")?
        Err(x) => io.println("last {x.code}")?
    }"#;
    let local_ms = (epoch_day(2026, 11, 29) * 86400 + 3600 + 6 * 60 + 4) * 1000 + 500;
    let instant = local_ms + 6 * 3600 * 1000;
    assert_runs(
        &main_with(body),
        &[],
        &format!(
            "{instant} 2026-11-29T07:06:04.500Z\n2026-11-29T01:06:04.500\n{}\nok\nfirst ahead time.range\nlast time.range\n",
            -(5 * 3600 + 45 * 60) * 1000
        ),
    );
}

#[test]
fn date_time_arithmetic_carries_across_days_and_stays_in_range() {
    let body = r#"    let start = time.DateTime.of(time.Date.of(2026, 12, 31).unwrap_or(time.Date.epoch()), time.TimeOfDay.of(23, 30, 0, 0).unwrap_or(time.TimeOfDay.midnight()))
    let hour = time.Duration.of_hours(1).unwrap_or(time.Duration.zero())
    match start.add(hour) {
        Ok(d) => {
            let t = d.to_iso()
            io.println("{t}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match start.add(time.Duration.of_millis(-86400000 * 365 - 1)) {
        Ok(d) => {
            let t = d.to_iso()
            io.println("{t}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match start.add_months(2) {
        Ok(d) => {
            let t = d.to_iso()
            io.println("{t}")?
        }
        Err(x) => io.println("{x.code}")?
    }
    match start.add_years(7974) {
        Ok(d) => io.println("ok")?
        Err(x) => io.println("{x.code}")?
    }"#;
    assert_runs(
        &main_with(body),
        &[],
        "2027-01-01T00:30:00.000\n2025-12-31T23:29:59.999\n2027-02-28T23:30:00.000\ntime.range\n",
    );
}

#[test]
fn dates_and_times_order_and_compare() {
    let body = r#"    let a = time.Date.of(2026, 1, 31).unwrap_or(time.Date.epoch())
    let b = time.Date.of(2026, 2, 1).unwrap_or(time.Date.epoch())
    let c = time.Date.of(2025, 12, 31).unwrap_or(time.Date.epoch())
    var set: SortedSet<time.Date> = SortedSet.new()
    set.add(a)
    set.add(b)
    set.add(c)
    set.add(a)
    for d in set.to_list() {
        let t = d.to_iso()
        io.println("{t}")?
    }
    let same = if a == time.Date.of(2026, 1, 31).unwrap_or(time.Date.epoch()) { "true" } else { "false" }
    io.println("{same}")?"#;
    assert_runs(
        &main_with(body),
        &[],
        "2025-12-31\n2026-01-31\n2026-02-01\ntrue\n",
    );
}
