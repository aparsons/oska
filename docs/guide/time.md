# Dates, times and time zones

`std.time` has instants, durations, dates, times of day and named time zones, written in Oska. Use it for a deadline, a log line, a date read from a form or an API, or a time shown to a person. `use std.time`, then write `time.now(clock)`, `time.Date.of(2026, 1, 31)` or `time.zone("America/Chicago")`. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints. The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms. The decisions behind the module are in [ADR 0043](../adr/0043-time-is-a-pinned-zone-snapshot-with-millisecond-instants-and-explicit-gap-and-fold.md).

## The types

- An **instant** is a point on the timeline: milliseconds since 1970-01-01T00:00:00Z, from year 1 to year 9999, with no leap seconds. It names no zone. `time.now(clock)` reads one from a `Clock`, and a test's `t.clock` is fixed at the Unix epoch, so a test of time-dependent code gives the same answer on every run.
- A **duration** is a signed count of milliseconds. `Duration.of_seconds`, `of_minutes`, `of_hours` and `of_days` make one. A day is exactly 24 hours: a month or a year is not a duration.
- A **civil time** is a `Date`, a `TimeOfDay` or a `DateTime` as people write them on a wall clock, in the proleptic Gregorian calendar. It names an instant only with an `Offset` (a fixed difference from UTC, within 18 hours) or a `Zone`.
- A `Zone` holds the rules of a place, such as `America/Chicago`.

Each type is a value that orders with `cmp` and compares with `==`, so an instant, a duration, a date or a zone can be a key of a `Map`, a `Set` or a `SortedMap`. A field is private: the only way to make a value is a function that checks it.

## Calendar arithmetic

`Date.of(year, month, day)` is an error for a day that does not exist, such as 29 February of a common year. `add_days`, `add_months` and `add_years` give a new date. **One month after 31 January is the last day of February** (28 February, or 29 in a leap year): the day of the month stays unless the month is shorter, and then it is the month's last day. The same rule holds for `add_years` from 29 February.

```oska
use std.time

fn main(io: Stdout) -> Result<(), IoError> {
    let jan = time.Date.of(2026, 1, 31).unwrap_or(time.Date.epoch())
    match jan.add_months(1) {
        Ok(next) => {
            let text = next.to_iso()
            io.println("one month after 2026-01-31 is {text}")?
        }
        Err(e) => io.println("{e}")?
    }
    match time.Date.of(2026, 2, 29) {
        Ok(d) => io.println("a real date")?
        Err(e) => io.println("{e}")?
    }
    let day = jan.weekday()
    let ordinal = jan.day_of_year()
    io.println("weekday {day}, day of the year {ordinal}")?
    Ok(())
}
```

```console cmd=run
one month after 2026-01-31 is 2026-02-28
time.date: month 2 of 2026 has 28 days; got day 29
weekday 6, day of the year 31
```

The weekday is 1 for Monday to 7 for Sunday (ISO 8601). 1900 and 2100 are not leap years and 2000 and 2400 are.

## Instants, durations and fixed offsets

`parse_instant` reads RFC 3339 text and gives an instant. `add` and `sub` move an instant by a duration, and `since` gives the duration between two instants. An addition that would leave years 1 to 9999, or a count that does not fit an `Int`, is an `Err`: nothing wraps. `to_rfc3339()` writes an instant in UTC, and `to_rfc3339_at(offset)` writes it at an offset.

```oska
use std.time

fn main(io: Stdout) -> Result<(), IoError> {
    let start = time.parse_instant("2026-11-29T01:06:04.5-06:00")
    match start {
        Ok(i) => {
            let utc = i.to_rfc3339()
            io.println("{utc}")?
            match time.Duration.of_hours(36) {
                Ok(d) => {
                    match i.add(d) {
                        Ok(later) => {
                            let text = later.to_rfc3339()
                            io.println("36 hours later: {text}")?
                        }
                        Err(e) => io.println("{e}")?
                    }
                }
                Err(e) => io.println("{e}")?
            }
        }
        Err(e) => io.println("{e}")?
    }
    match time.parse_rfc3339("2026-11-29T24:00:00Z") {
        Ok(p) => io.println("parsed")?
        Err(e) => io.println("{e}")?
    }
    Ok(())
}
```

```console cmd=run
2026-11-29T07:06:04.500Z
36 hours later: 2026-11-30T19:06:04.500Z
time.time: an hour is from 00 to 23; got 24 (at byte 11)
```

## Time zones, gaps and folds

`time.zone(name)` finds a zone by its IANA name. A name that is not one is an `Err` that lists the closest known names. The zone data is a pinned snapshot of the IANA time zone database, compiled into `oskac` and refreshed with each release: `time.zone_data_version()` names it, and so does `oskac --version`. A program never reads the host's zoneinfo, so a zone gives the same answer on every platform. A zone is exact from 1970; an earlier instant uses the offset the zone had on 1970-01-01.

A civil time in a zone is not always one instant. When the clocks go forward, a local time does not exist (a **gap**). When they go back, a local time happens twice (a **fold**). `zone.resolve(local)` returns `LocalResult.Single(instant)`, `Gap(first, second)` or `Fold(first, second)`, both candidates with the earlier instant first, and never picks one for you. A program that wants "the earlier one" or "push forward" writes that over the result.

```oska
use std.time

fn show(io: Stdout, z: time.Zone, local: time.DateTime) -> Result<(), IoError> {
    let text = local.to_iso()
    match z.resolve(local) {
        Ok(time.LocalResult.Single(i)) => {
            let utc = i.to_rfc3339()
            io.println("{text}: one instant, {utc}")?
        }
        Ok(time.LocalResult.Gap(a, b)) => {
            let first = a.to_rfc3339()
            let second = b.to_rfc3339()
            io.println("{text}: does not exist; {first} or {second}")?
        }
        Ok(time.LocalResult.Fold(a, b)) => {
            let first = a.to_rfc3339()
            let second = b.to_rfc3339()
            io.println("{text}: happens twice, {first} then {second}")?
        }
        Err(e) => io.println("{e}")?
    }
    Ok(())
}

fn main(io: Stdout) -> Result<(), IoError> {
    match time.zone("America/Chicago") {
        Ok(z) => {
            let spring = time.DateTime.of(time.Date.of(2026, 3, 8).unwrap_or(time.Date.epoch()), time.TimeOfDay.of(2, 30, 0, 0).unwrap_or(time.TimeOfDay.midnight()))
            let autumn = time.DateTime.of(time.Date.of(2026, 11, 1).unwrap_or(time.Date.epoch()), time.TimeOfDay.of(1, 30, 0, 0).unwrap_or(time.TimeOfDay.midnight()))
            let noon = time.DateTime.of(time.Date.of(2026, 7, 4).unwrap_or(time.Date.epoch()), time.TimeOfDay.of(12, 0, 0, 0).unwrap_or(time.TimeOfDay.midnight()))
            show(io, z, spring)?
            show(io, z, autumn)?
            show(io, z, noon)?
            let i = time.instant_from_millis(1795935964500).unwrap_or(time.Instant.epoch())
            let abbr = z.abbreviation_at(i)
            let off = z.offset_at(i).seconds()
            io.println("on 2026-11-29 Chicago is {abbr}, {off} seconds from UTC")?
        }
        Err(e) => io.println("{e}")?
    }
    match time.zone("America/Chicgo") {
        Ok(z) => io.println("found")?
        Err(e) => io.println("{e}")?
    }
    let v = time.zone_data_version()
    io.println("zone data {v}")?
    Ok(())
}
```

```console cmd=run
2026-03-08T02:30:00.000: does not exist; 2026-03-08T07:30:00.000Z or 2026-03-08T08:30:00.000Z
2026-11-01T01:30:00.000: happens twice, 2026-11-01T06:30:00.000Z then 2026-11-01T07:30:00.000Z
2026-07-04T12:00:00.000: one instant, 2026-07-04T17:00:00.000Z
on 2026-11-29 Chicago is CST, -21600 seconds from UTC
time.zone: unknown time zone; did you mean one of: America/Chicago
zone data 2026e
```

`zone.offset_at(instant)`, `abbreviation_at(instant)`, `is_dst_at(instant)` and `to_datetime(instant)` answer the other way. After its last listed change a zone with daylight saving time keeps its yearly rule to year 9999. The few zones whose rules are listed year by year (such as `Asia/Gaza`) keep their data to 2100 and then stay as they were.

## Formats and parsing

There is no format string. The functions write one shape each:

| Value | Function | Example |
| --- | --- | --- |
| `Date` | `to_iso()` | `2026-11-29` |
| `TimeOfDay` | `to_iso()` | `07:06:04.250` |
| `DateTime` | `to_iso()` | `2026-11-29T07:06:04.250` |
| `Instant` | `to_rfc3339()` | `2026-11-29T07:06:04.250Z` |
| `DateTime` and `Offset` | `to_rfc3339(offset)` | `2026-11-29T01:06:04.250-06:00` |

`parse_date`, `parse_time`, `parse_datetime`, `parse_rfc3339` and `parse_instant` accept exactly those shapes, with 1 to 9 digits of fraction (digits past milliseconds are cut off), `T` or `t` between date and time, and `Z`, `z`, `+HH:MM` or `-HH:MM`. Anything else is a `time.syntax`, `time.date`, `time.time`, `time.offset` or `time.range` error with the **byte offset** of the first problem. Text longer than 64 bytes is refused at byte 64, so parsing is linear and bounded. An RFC 3339 offset has no seconds, so an offset with seconds cannot be written.

## Untrusted input

A parse function takes `Untrusted<String>` as well as `String`, because a date from a form or an API is untrusted. It is a validator: it gives a typed value that holds no text, and its errors never repeat the input. Passing the raw text where a trusted `String` is required is still `E0300`. See [untrusted data](untrusted-data.md).

## Errors

Every failure is a `TimeError` with a stable `code`, a `message` that says what to change, and an `offset` (the byte offset in parsed text, or -1).

| Code | Meaning |
| --- | --- |
| `time.range` | A value outside years 1 to 9999. |
| `time.overflow` | A result that does not fit an `Int`. |
| `time.date` | A month or day that does not exist. |
| `time.time` | An hour, minute, second or millisecond out of range. There is no 23:59:60. |
| `time.offset` | An offset beyond 18 hours, or an offset RFC 3339 cannot write. |
| `time.syntax` | Text outside the grammar. |
| `time.zone` | An unknown zone name. |

## Not here yet

A monotonic clock and timers are a later spec: `Clock` still gives only the wall clock. `std.x509` and `std.http` keep their times in seconds and are not moved to these types yet. There are no locale-aware formats, no month names and no leap seconds.

## Updating the zone data

The zone data is `crates/oska-check/src/std/tzdata.osk`, generated by `scripts/zone-data/generate.py` from the pinned `scripts/zone-data/tzdata<release>.zi`. To move to a new release, replace that file with the new release's `tzdata.zi` (the file `zic` reads, in rearguard form), run `python3 -I scripts/zone-data/generate.py scripts/zone-data/tzdata<release>.zi > crates/oska-check/src/std/tzdata.osk`, and review the diff. `scripts/zone-data/test.sh` fails when the committed module is not the generator's output, so a hand edit never passes. Name the release in the release notes.
