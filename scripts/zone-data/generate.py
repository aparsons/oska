#!/usr/bin/env python3
"""Generate crates/oska-check/src/std/tzdata.osk from a pinned IANA tzdata.zi.

    python3 -I scripts/zone-data/generate.py scripts/zone-data/tzdata2026e.zi > crates/oska-check/src/std/tzdata.osk

The input is the compact zic source `tzdata.zi` ("rearguard" form) of one IANA
release; its first line names the release. The script reads no network and no
host zoneinfo, and uses only the Python standard library: the same input gives
the same bytes. See docs/guide/time.md ("Updating the zone data").

For each zone it works out, as zic does, the offset, the daylight saving flag
and the abbreviation in force from 1970-01-01T00:00:00Z on. That gives an
initial state and a list of transitions (UTC seconds). Where the zone ends on
two repeating yearly rules, the trailing transitions that those rules
reproduce are dropped and the rules are stored instead, so a program can
ask about any year to 9999. Before it keeps a shortened zone, the script
checks the compact form against the full transition list at every
transition, one second either side. A zone for which that fails keeps every
transition to 2037 and no rule.

Line format of the generated data, one zone per line, `|` between fields:

    NAME|ABBREVIATIONS|INITIAL|TRANSITIONS|RULE
    ALIAS=TARGET

ABBREVIATIONS is the zone's abbreviations separated by spaces. A state is
`OFFSET,ABBREVIATION_INDEX,DST`. TRANSITIONS is `UTC,STATE;...`. RULE is
empty, or `FROM;` (the UTC second the rules start) and two events, each `MONTH,KIND,WEEKDAY,DAY,SECONDS,TYPE,STATE`, the
first the start of daylight saving time and the second its end, separated by
`;`. KIND is 0 for a fixed day, 1 for the last WEEKDAY of the month, 2 for the
first WEEKDAY on or after DAY, 3 for the last on or before DAY; WEEKDAY is 0
(Monday) to 6; TYPE is 0 wall clock, 1 standard time, 2 UTC.
"""

import bisect
import datetime
import hashlib
import re
import sys

MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
WEEKDAYS = ["M", "Tu", "W", "Th", "F", "Sa", "Su"]
EXPLICIT_YEAR = 2037  # the explicit part of a zone with a repeating rule
REFERENCE_YEAR = 2100
INF = 1 << 60


def month_of(text):
    for i, name in enumerate(MONTHS):
        if name.lower().startswith(text.lower()):
            return i + 1
    raise ValueError("month " + text)


def weekday_of(text):
    return WEEKDAYS.index(text)


def seconds_of(text):
    """Seconds of `[-]H[:MM[:SS]]`."""
    sign = -1 if text.startswith("-") else 1
    parts = text.lstrip("-").split(":")
    parts += ["0"] * (3 - len(parts))
    return sign * (int(parts[0]) * 3600 + int(parts[1]) * 60 + int(parts[2]))


def split_time(text):
    """(seconds, type) of an AT field: type 0 wall, 1 standard, 2 UTC."""
    if text == "-":
        return 0, 0
    kind = 0
    if text[-1] in "wsugz":
        kind = {"w": 0, "s": 1, "u": 2, "g": 2, "z": 2}[text[-1]]
        text = text[:-1]
    return seconds_of(text), kind


def parse_day(text):
    """('d', n) | ('last', wd) | ('ge', wd, n) | ('le', wd, n)."""
    if text.startswith("last"):
        return ("last", weekday_of(text[4:]))
    m = re.match(r"^([A-Za-z]+)(>=|<=)(\d+)$", text)
    if m:
        return ("ge" if m.group(2) == ">=" else "le", weekday_of(m.group(1)), int(m.group(3)))
    return ("d", int(text))


def day_ordinal(year, month, spec):
    """Days since 1970-01-01 of the day `spec` names in `month` of `year`."""
    epoch = datetime.date(1970, 1, 1).toordinal()
    kind = spec[0]
    if kind == "d":
        return datetime.date(year, month, spec[1]).toordinal() - epoch
    if kind == "last":
        nxt = datetime.date(year + (month == 12), month % 12 + 1, 1).toordinal() - 1
        back = (datetime.date.fromordinal(nxt).weekday() - spec[1]) % 7
        return nxt - back - epoch
    start = datetime.date(year, month, spec[2]).toordinal()
    if kind == "ge":
        return start + (spec[1] - datetime.date.fromordinal(start).weekday()) % 7 - epoch
    return start - (datetime.date.fromordinal(start).weekday() - spec[1]) % 7 - epoch


class Rule:
    def __init__(self, fields):
        _, _, first, last, _, month, day, at, save, letter = fields
        self.first = int(first)
        self.last = {"o": self.first, "ma": INF}.get(last) or int(last)
        self.month = month_of(month)
        self.day = parse_day(day)
        self.at, self.at_type = split_time(at)
        self.save = seconds_of(save)
        self.letter = "" if letter == "-" else letter

    def local(self, year):
        return day_ordinal(year, self.month, self.day) * 86400 + self.at


class Era:
    def __init__(self, fields):
        self.std = seconds_of(fields[0])
        rules = fields[1]
        self.rules = None
        self.fixed_save = 0
        if rules != "-":
            if re.match(r"^-?[0-9:]+$", rules):
                self.fixed_save = seconds_of(rules)
            else:
                self.rules = rules
        self.format = fields[2]
        self.until = None
        if len(fields) > 3:
            u = fields[3:]
            year = int(u[0])
            month = month_of(u[1]) if len(u) > 1 else 1
            day = parse_day(u[2]) if len(u) > 2 else ("d", 1)
            at, kind = split_time(u[3]) if len(u) > 3 else (0, 0)
            self.until = (day_ordinal(year, month, day) * 86400 + at, kind)


def abbreviation(fmt, offset, save, letter):
    if "%s" in fmt:
        return fmt.replace("%s", letter)
    if "/" in fmt:
        std, dst = fmt.split("/")
        return dst if save else std
    if fmt == "%z":
        sign = "-" if offset < 0 else "+"
        magnitude = abs(offset)
        h, m = magnitude // 3600, magnitude % 3600 // 60
        return "%s%02d" % (sign, h) + ("%02d" % m if m else "")
    return fmt


def read(path):
    text = open(path, encoding="ascii").read()
    version = text.splitlines()[0].replace("# version ", "")
    rules, zones, links = {}, {}, {}
    current = None
    for line in text.splitlines():
        if not line or line.startswith("#"):
            continue
        fields = line.split()
        if fields[0] == "R":
            rules.setdefault(fields[1], []).append(Rule(fields))
        elif fields[0] == "Z":
            current = []
            zones[fields[1]] = current
            current.append(Era(fields[2:]))
        elif fields[0] == "L":
            links[fields[2]] = fields[1]
        else:
            current.append(Era(fields))
    return version, rules, zones, links


def event_utc(local, kind, std, save):
    """UTC second of a rule event at local second `local`, `save` before it."""
    if kind == 2:
        return local
    if kind == 1:
        return local - std
    return local - std - save


def simulate(eras, rules, limit):
    """Transitions (utc, offset, dst, abbreviation) of a zone, the first at -INF."""
    out = []
    start = -INF
    prev_std = None
    for era in eras:
        instances = []
        if era.rules:
            for rule in rules[era.rules]:
                for year in range(rule.first, min(rule.last, limit) + 1):
                    base = rule.local(year)
                    key = base if rule.at_type == 2 else base - era.std
                    instances.append((key, rule.save, rule, base))
            instances.sort(key=lambda i: (i[0], i[1]))
        save = era.fixed_save
        letter = ""
        if era.rules:
            zero = [r for r in rules[era.rules] if r.save == 0]
            letter = min(zero, key=lambda r: r.first).letter if zero else ""

        def state_now():
            return (era.std + save, save != 0, abbreviation(era.format, era.std + save, save, letter))

        # Events at or before the start only set the state the era begins in.
        # zic also counts an event that falls exactly on the start when its
        # local time is read with the previous zone line's standard offset.
        later = []
        for _, _, rule, base in instances:
            utc = event_utc(base, rule.at_type, era.std, save)
            if utc <= start or (prev_std is not None and event_utc(base, rule.at_type, prev_std, save) == start):
                save, letter = rule.save, rule.letter
            else:
                later.append((rule, base))
        state = state_now()
        if not out or out[-1][1:] != state:
            out.append((start, *state))
        # The rest, each placed with the save in force just before it. The
        # saves seen above were applied in order, so replay from the state
        # the era began in.
        for rule, base in later:
            utc = event_utc(base, rule.at_type, era.std, save)
            if era.until is not None:
                local, kind = era.until
                end = event_utc(local, kind, era.std, save)
                if utc >= end:
                    break
            save, letter = rule.save, rule.letter
            state = state_now()
            if out[-1][1:] != state:
                out.append((utc, *state))
        if era.until is None:
            break
        local, kind = era.until
        start = event_utc(local, kind, era.std, save)
        prev_std = era.std
    return out, start


def state_at(trans, t):
    """The state of the transition list `trans` at UTC second `t`."""
    lo, hi = 0, len(trans) - 1
    while lo < hi:
        mid = (lo + hi + 1) // 2
        if trans[mid][0] <= t:
            lo = mid
        else:
            hi = mid - 1
    return trans[lo][1:]


class Compact:
    def __init__(self, initial, trans, rule, from_year=0):
        self.initial, self.trans, self.rule = initial, trans, rule
        self.from_year = from_year
        self.times = None

    def state(self, t):
        t = max(t, 0)
        if self.times is None:
            self.times = [u for u, *_ in self.trans]
        i = bisect.bisect_right(self.times, t) - 1
        last, state = -INF, self.initial
        if i >= 0:
            last, state = self.times[i], tuple(self.trans[i][1:])
        if not self.rule or (self.trans and t < self.trans[-1][0]):
            return state
        best = None
        year = 1970 + t // 31556952
        for y in (year - 1, year, year + 1):
            for event, post in self.events(y):
                if max(last, self.from_year) < event <= t and (best is None or event > best[0]):
                    best = (event, post)
        return best[1] if best else state

    def events(self, year):
        (_, dst_state), (_, std_state) = self.rule
        std_off = std_state[0]
        out = []
        for (spec, post), before in zip(self.rule, (std_state, dst_state)):
            month, kind, wd, day, secs, ty = spec
            day_spec = {0: ("d", day), 1: ("last", wd), 2: ("ge", wd, day), 3: ("le", wd, day)}[kind]
            local = day_ordinal(year, month, day_spec) * 86400 + secs
            out.append((event_utc(local, ty, std_off, before[0] - std_off), post))
        return out


def sweeps(compact, reference):
    """Whether `compact` agrees with `reference` on a fine grid of instants."""
    t = 0
    while t < 4070908800:
        if compact.state(t) != state_at(reference, t):
            return False
        t += 86400 * 5 + 3607
    return True


def compact_zone(eras, rules):
    full, era_start = simulate(eras, rules, EXPLICIT_YEAR)
    reference, _ = simulate(eras, rules, REFERENCE_YEAR)
    initial = state_at(full, 0)
    trans = [t for t in full if t[0] > 0]
    # A zone with no repeating rule keeps its transitions to 2100.
    plain = [t for t in reference if t[0] > 0]
    rule = None
    last = eras[-1]
    if last.rules:
        maxed = [r for r in rules[last.rules] if r.last == INF]
        if len(maxed) == 2 and {r.save == 0 for r in maxed} == {True, False}:
            rule = maxed
    ref_points = [t[0] for t in reference if t[0] > 0]

    def agrees(compact):
        for u in ref_points:
            if u >= 4070908800:  # 2099-01-01
                continue
            for probe in (u - 1, u):
                if compact.state(probe) != state_at(reference, probe):
                    return False
        return compact.state(0) == state_at(reference, 0)

    if rule is None:
        return initial, plain, None
    std_rule = next(r for r in maxed if r.save == 0)
    dst_rule = next(r for r in maxed if r.save != 0)
    std_off = last.std
    # the offsets and abbreviations after each event, from the last two transitions
    after = {}
    for u, off, dst, ab in full[-4:]:
        after[dst] = (off, dst, ab)
    if True not in after or False not in after:
        return initial, plain, None

    def event(r, post):
        kind = {"d": 0, "last": 1, "ge": 2, "le": 3}[r.day[0]]
        wd = r.day[1] if r.day[0] != "d" else 0
        day = r.day[-1] if r.day[0] in ("d", "ge", "le") else 0
        return ((r.month, kind, wd, day, r.at, r.at_type), post)

    packed = (event(dst_rule, after[True]), event(std_rule, after[False]))
    first_year = min(dst_rule.first, std_rule.first)
    from_year = max(era_start, day_ordinal(first_year, 1, ('d', 1)) * 86400 - 86400, 0)
    best = Compact(initial, trans, packed, from_year)
    while best.trans:
        shorter = Compact(initial, best.trans[:-1], packed, from_year)
        if not agrees(shorter):
            break
        best = shorter
    if not agrees(best) or not sweeps(best, reference):
        return initial, plain, None
    return initial, best.trans, (from_year, packed)


def render(version, digest, rules, zones, links):
    lines = []
    for name in sorted(zones):
        initial, trans, rule = compact_zone(zones[name], rules)
        names = []

        def idx(state):
            if state[2] not in names:
                names.append(state[2])
            return names.index(state[2])

        def st(state):
            return "%d,%d,%d" % (state[0], idx(state), 1 if state[1] else 0)

        init = st(initial)
        tr = ";".join("%d,%s" % (u, st((o, d, a))) for u, o, d, a in trans)
        ru = ""
        if rule:
            from_year, events = rule
            ru = "%d;" % from_year + ";".join(
                "%d,%d,%d,%d,%d,%d,%s" % (*ev, st(post)) for ev, post in events
            )
        lines.append("%s|%s|%s|%s|%s" % (name, " ".join(names), init, tr, ru))
    for alias in sorted(links):
        target = links[alias]
        while target in links:
            target = links[target]
        lines.append("%s=%s" % (alias, target))
    return lines


def main():
    path = sys.argv[1]
    version, rules, zones, links = read(path)
    digest = hashlib.sha256(open(path, "rb").read()).hexdigest()
    lines = render(version, digest, rules, zones, links)
    out = []
    out.append("// SPDX-License-Identifier: Apache-2.0")
    out.append("// GENERATED by scripts/zone-data/generate.py: do not edit by hand.")
    out.append("// Source: IANA time zone database release %s (tzdata.zi), SHA-256 %s." % (version, digest))
    out.append("// %d zones and links. To update: docs/guide/time.md, \"Updating the zone data\"." % len(lines))
    out.append("//")
    out.append("// `std.time`'s zone data: one line per zone, `NAME|ABBREVIATIONS|INITIAL|TRANSITIONS|RULE`,")
    out.append("// or `ALIAS=TARGET` for a link. The format is described in scripts/zone-data/generate.py.")
    out.append("")
    out.append("// The IANA release the data was generated from.")
    out.append("pub fn version() -> String {")
    out.append('    "%s"' % version)
    out.append("}")
    out.append("")
    out.append("// The zone lines, each starting with a line break.")
    out.append("pub fn data() -> String {")
    chunk, size, parts = [], 0, []
    for line in lines:
        chunk.append(line)
        size += len(line)
        if size > 30000:
            parts.append(chunk)
            chunk, size = [], 0
    if chunk:
        parts.append(chunk)
    out.append("    \"\".join([")
    for part in parts:
        out.append('        "' + "".join("\\n" + l for l in part) + '",')
    out.append("    ])")
    out.append("}")
    sys.stdout.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()
