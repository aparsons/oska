# Time is a pinned zone snapshot with millisecond instants, and a gap or a fold is an explicit result

## Decision

Oska gets dates and times as `std.time` (spec #937), written in Oska, pure except for the one place that reads the world, which is `Clock` ([ADR 0008](0008-file-access-goes-through-confined-capabilities.md)).

- **Zone data is a pinned snapshot.** The rules of the named time zones are the IANA time zone database at one named release, compiled into the toolchain as generated Oska source and refreshed with each `oskac` release. A program never reads the host's zoneinfo, its environment or its settings. `time.zone_data_version()` and `oskac --version` name the release (for example `2026e`), and the release notes name it when it changes. A zone's rules are exact from 1970-01-01T00:00:00Z. An instant before that uses the offset the zone had at that moment. The snapshot is smaller for it, and no program in scope needs earlier rules; a later release may extend the range.
- **The supported years are 1 to 9999.** The calendar is the proleptic Gregorian calendar and a year has four digits, as RFC 3339 writes it. The first instant is `0001-01-01T00:00:00Z` (-62135596800000 ms) and the last is `9999-12-31T23:59:59.999Z` (253402300799999 ms). Arithmetic that leaves this range is an error, never a wrapped value.
- **An instant is a count of milliseconds.** It is a point on the Unix timeline, held as an `Int` of milliseconds since 1970-01-01T00:00:00Z, which is what `Clock.now_millis()` gives. A duration is a signed count of milliseconds. A finer unit is not offered: the clock reads milliseconds, and a finer type would invent digits.
- **There are no leap seconds.** The timeline is Unix time, in which every day has 86 400 seconds. `23:59:60` is a syntax error. A day, a week or an hour is an exact number of milliseconds, and a calendar step (a month, a year) is a separate operation on dates.
- **A zone offset is whole seconds.** It is within 18 hours of UTC, the range of `+HH:MM` in RFC 3339 and of the tz database. A named zone gives the offset in force at an instant, with the abbreviation the database gives.
- **There is no free-form format string.** `std.time` formats and parses RFC 3339 and the ISO 8601 date and time forms, each as one named function, and nothing else. A format string built from untrusted text cannot exist, and one grammar means two readers cannot disagree about a value. Parsing gives a `Result` with the byte offset of the first problem, and it reads in time linear in the input.
- **A gap or a fold is an explicit result.** A civil date-time in a zone is not always one instant. When the clocks go forward, a local time can not exist (a gap). When they go back, a local time can occur twice (a fold). Converting a civil date-time to an instant returns a value that says which case it is, with both candidates for a gap and a fold. No function picks one for the caller, so a program handles a daylight saving transition on purpose.
- **One error type.** Every failure is a `TimeError` with a stable code, a message that says how to repair it, and the byte offset when the failure is in parsed text. An unknown zone name gives the closest known names.

## Why

A program that logs a time, schedules a renewal or reads a date from a form needs calendar arithmetic, and agents write it badly: leap years, month lengths, offsets and daylight saving time. A pinned snapshot gives the same answer on all five platforms and both backends ([ADR 0014](0014-every-supported-platform-builds-and-runs-natively.md)), which a host database cannot, and a test of a transition does not change when a machine updates its tables. Millisecond instants match the one clock a program may read and fit in an `Int` over the whole range. Closed formats leave no format string to inject into, and an explicit gap or fold turns the usual daylight saving bug into a case the type system makes the caller write.

## Considered options

- **Read the host's zoneinfo.** Rejected: the answer differs between machines and over time, Windows has no zoneinfo, and it is an authority no capability names.
- **A package for zone data.** Rejected: dependencies are a separate spec (#926), and zone data is part of what `std.time` promises on every platform.
- **Fixed offsets only, zones later.** Rejected: an offset cannot say "9 am in Chicago next March", which is the common case. Adding zones later would change the types.
- **Full history before 1970.** Rejected for now: it is about three times the data for dates no program in scope asks for. The cut-off is a documented rule, not a silent guess.
- **Nanosecond or microsecond instants.** Rejected: the clock has milliseconds, and 64 bits cannot hold nanoseconds over years 1 to 9999.
- **Leap seconds (TAI or smeared time).** Rejected: no platform clock reports them the same way, and they make addition depend on a table.
- **Strftime-style format strings.** Rejected: a free-form string is an injection point and a source of locale differences.
- **Resolve a gap or a fold by a rule (take the earlier, push forward).** Rejected as the only behaviour: each rule is right for some programs and wrong for others, and a silent choice is the bug. A caller who wants a rule writes it over the explicit result.

## Consequences

- A release of `oskac` can change a zone's rules, because the snapshot moves with the release. A program that needs fixed rules records `time.zone_data_version()` or uses fixed offsets.
- The zone data is a generated module checked by a test against its generator and the pinned input, and its licence is in NOTICE.
- `Clock` stays the only source of "now", so a test's fixed clock makes time-dependent tests deterministic.
- A monotonic clock and timers need a runtime method and are a later spec. `std.x509` and `std.http` keep bare seconds until a follow-up moves them.
- Zone lookup is a binary search over a decoded table, and its cost is in the step count ([ADR 0021](0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)).
