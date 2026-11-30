# Regular expressions

`std.regex` finds, picks apart, replaces and splits text with patterns. It is Oska code in the standard library, so it runs the same on the interpreter and in a native build. Write `use std.regex`, then call `regex.compile(...)`. Every program on this page is checked by `oskac` when the documentation is tested, and the output shown is what `oskac run` prints. The words in **bold** are the project's [glossary](../../GLOSSARY.md) terms.

Two things set it apart from the regular expression libraries you may know:

- **It never backtracks.** A search takes time in proportion to the length of the input times the size of the pattern, so no pattern and no input can make a program run for ever. The price is that a pattern has no backreferences (`\1`) and no lookaround (`(?=...)`), now or later. A pattern that uses one is a compile error that names the construct and its byte offset ([ADR 0044](../adr/0044-regular-expressions-are-linear-time-and-a-pattern-is-a-structural-position.md)).
- **A pattern is a structural position.** `regex.compile` takes a trusted `String`, so untrusted text cannot become a pattern (`E0300`): an attacker never decides what your program matches. To search for what a user typed, make it a literal with `regex.escape`.

## Compile, then match

`regex.compile(pattern)` gives a `Result<Regex, RegexError>`. A `Regex` is a value you can keep and use again. `captures` finds the first match and its groups, `find_all` finds every match, and a match reports **byte offsets** into the input and its text. Name a group with `(?<name>...)`.

```oska
use std.regex

fn main(io: Stdout) -> Result<(), IoError> {
    match regex.compile("(?<year>\\d\{4\})-(?<month>\\d\{2\})-(?<day>\\d\{2\})") {
        Ok(date) => {
            match date.captures("released on 2026-11-29, again on 2027-01-05") {
                Some(found) => {
                    let whole = found.whole()
                    io.println("{whole.text} at bytes {whole.start} to {whole.end}")?
                    match found.name("month") {
                        Some(month) => { io.println("month {month.text}")? }
                        None => { io.println("no month")? }
                    }
                }
                None => { io.println("no date")? }
            }
            let all = date.find_all("released on 2026-11-29, again on 2027-01-05")
            let count = all.len()
            io.println("{count} dates")?
        }
        Err(e) => { io.println("bad pattern: {e}")? }
    }
    Ok(())
}
```

```console cmd=run
2026-11-29 at bytes 12 to 22
month 11
2 dates
```

Things to notice:

- In an Oska string, write `\\d` for the pattern's `\d`, and `\{` and `\}` for the braces of a repeat such as `\d{4}`.
- `is_match(input)` answers yes or no, `find(input)` gives the first `Match`, and `captures(input)` gives its groups. `found.get(1)` is group 1, and is `None` for a group that took no part in the match.
- The text of a match is untrusted when the input is: see [untrusted text](#untrusted-text).

## The grammar

The grammar is pinned, so a pattern means the same on every release and every platform. Anything not listed is an error, never an extension.

| Pattern | Matches |
| --- | --- |
| `a`, `é` | That character. Matching is over Unicode code points of the text. |
| `.` | Any character except a line feed (any at all with the flag `s`). |
| `\n` `\r` `\t` `\x{1F600}` | A line feed, a carriage return, a tab, the code point. |
| `\\` `\.` `\(` and so on | The punctuation character after the backslash. |
| `\d` `\D` | `0` to `9`, or anything else. |
| `\w` `\W` | A letter, a number or `_`, or anything else. |
| `\s` `\S` | White space, or anything else. |
| `\p{Alphabetic}` `\P{...}` | A character with a property, or without it. The properties are `Alphabetic`, `Numeric`, `Lowercase`, `Uppercase`, `White_Space` and `Control`, as the Unicode version of the pinned Rust (18.0.0 today) says. |
| `[abc]` `[^abc]` `[a-z0-9_]` `[\d\s]` | A set of characters, a range, a class inside a set. A set does not nest. |
| `*` `+` `?` `{n}` `{n,}` `{n,m}` | Repeat the item before, as often as it can. Add `?` after (`a+?`) to repeat as few times as it can. |
| `(...)` `(?:...)` `(?<name>...)` | A numbered group, a group that does not capture, a group with a name. |
| `a\|b` | `a`, or else `b`. A branch can be empty. |
| `^` `$` `\A` `\z` | The start and the end of the input. With the flag `m`, `^` and `$` are the start and end of a line. |
| `\b` `\B` | A word boundary, or not one. |
| `(?i)` `(?m)` `(?s)` `(?ims)` | Flags. They are written only at the very start of the pattern. `i` ignores case (by each character's Unicode lower case), `m` makes `^` and `$` match at lines, `s` lets `.` match a line feed. |

The match is **leftmost-first**: the match that starts first wins, and among the matches that start there, the one the pattern prefers: of two alternatives the earlier one, of a greedy repeat more repetitions, of a lazy repeat fewer. So `a|ab` finds `a` in `ab`, and `a+?` finds one `a`.

## Errors

A pattern that is not valid gives a `RegexError`: a stable `code`, the `offset` in the pattern where the problem starts, the `construct` that is refused (empty when no construct is), and a `message` that says what to write instead. The program is not stopped: it is a `Result`.

```oska
use std.regex

fn try_compile(io: Stdout, pattern: String) -> Result<(), IoError> {
    match regex.compile(pattern) {
        Ok(re) => {
            let size = re.size()
            io.println("compiled, {size} instructions")?
        }
        Err(e) => {
            io.println("{e.code} at byte {e.offset}: {e.message}")?
        }
    }
    Ok(())
}

fn main(io: Stdout) -> Result<(), IoError> {
    try_compile(io, "(a+)+(")?
    try_compile(io, "(\\w+) \\1")?
    try_compile(io, "(?<=a)b")?
    try_compile(io, "(a+)+$")?
    Ok(())
}
```

```console cmd=run
R0006 at byte 6: the group opened at byte 5 is not closed; add a )
R0003 at byte 6: backreferences need backtracking; match the text again with the same sub-pattern
R0004 at byte 0: lookbehind needs backtracking; match the text and check it after
compiled, 18 instructions
```

| Code | Problem |
| --- | --- |
| `R0001` | The pattern is longer than 4096 bytes. |
| `R0002` | The pattern compiles to more than 10000 instructions (a large repeat of a large group). |
| `R0003` | A backreference (`\1` to `\9`, `\k<name>`). |
| `R0004` | Lookahead or lookbehind (`(?=`, `(?!`, `(?<=`, `(?<!`). |
| `R0005` | Another construct that is not supported: an atomic group, a possessive repeat (`a*+`), a flag group that is not at the start, an unknown flag, `(?P<name>`. |
| `R0006` | The pattern ends inside a group, a set or an escape. |
| `R0007` | A `)` that closes no group. |
| `R0008` | An escape that does not exist, or a bare `{`, `}` or `]`. |
| `R0009` | A repeat with nothing before it, or a repeat of a repeat (`a**`). |
| `R0010` | A repeat count that is wrong: no digits, `n` more than `m`, or more than 1000. |
| `R0011` | An empty set, or a range that ends before it starts. |
| `R0012` | A group name that is empty, too long, not made of letters, digits and `_`, or used twice. |
| `R0013` | A property that does not exist. |
| `R0014` | More than 64 capture groups. |
| `R0015` | Groups nested more than 100 deep. |
| `R0016` | A replacement template that names a group the pattern does not have, or a stray `$`. |

The limits (4096 bytes, 10000 instructions, 64 groups, 100 deep, a repeat count of 1000) are on for every program and cannot be switched off.

## Untrusted text

Matching untrusted text is fine, and it is the usual case: a log line, a request, a file. The text of every match, capture, split piece and replacement of an untrusted input is untrusted, so it cannot reach a structural position without a validator ([untrusted data](untrusted-data.md)). The positions and counts are trusted numbers.

What you cannot do is let untrusted text decide the pattern. `regex.escape(text)` turns any text into a pattern that matches exactly that text, with a backslash before each character a pattern reads as syntax. The result is trusted, because it can hold nothing but literal characters.

```oska
use std.regex

// What the user typed is data. It cannot be a pattern, but it can be looked for.
fn count_hits(io: Stdout, typed: Untrusted<String>, log: String) -> Result<(), IoError> {
    match regex.compile(regex.escape(typed)) {
        Ok(re) => {
            let n = re.find_all(log).len()
            io.println("{n} hits")?
        }
        Err(e) => { io.println(e.code)? }
    }
    Ok(())
}

fn main(io: Stdout) -> Result<(), IoError> {
    count_hits(io, "a.c", "abc a.c a.c")?
    Ok(())
}
```

```console cmd=run
2 hits
```

`a.c` as a pattern would also match `abc`. Passing `typed` straight to `regex.compile` is `E0300`.

## Replace and split

`replace` changes the first match and `replace_all` every match. The template is text with `$1` or `${1}` for a group, `${name}` for a named group, `$0` for the whole match and `$$` for a `$`. A group that took no part gives no text. A template that names a group the pattern does not have is `R0016`: the call returns `Err`, never a panic. The template is a structural position too, so untrusted text as a template is `E0300`; `regex.escape_template(text)` makes any text a template that inserts exactly that text. `replace_literal` and `replace_all_literal` take no template: the new text goes in as it is.

`split` cuts the input between the matches.

```oska
use std.regex

fn main(io: Stdout) -> Result<(), IoError> {
    match regex.compile("(?<key>\\w+)=(?<value>\\d*)") {
        Ok(pair) => {
            match pair.replace_all("a=1 b=22", "$\{value\}:$\{key\}") {
                Ok(swapped) => { io.println(swapped)? }
                Err(e) => { io.println(e.code)? }
            }
            for piece in pair.split("x a=1 y b=22 z") {
                io.println("[{piece}]")?
            }
        }
        Err(e) => { io.println(e.code)? }
    }
    Ok(())
}
```

```console cmd=run
1:a 22:b
[x ]
[ y ]
[ z]
```

`find_all`, `split` and the replace methods search from where the last match ended. After an empty match they start one character later, and an empty match right at the end of the previous match is not reported, so `a*` on `baaac` matches at 0 (empty), 1 to 4, and at 5 (empty).

## Cost

A search costs steps ([ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)) in proportion to the input: at most `64 * (n + 1) * m` for `n` characters and a program of `m` instructions (`re.size()`), the same on both backends. The patterns that make a backtracking engine take exponential time, such as `(a+)+$` on a long run of `a`, take the same few steps for each character as any other pattern, and `--max-steps` stops a long match. `compile` costs steps too, in proportion to the pattern, and a few thousand for a pattern that uses `\w`, `\s` or a property. A `Regex` is a value: compile once and reuse it. `find_all`, `split` and the replace methods run one search after another, so on an input with many matches they can take about `n` times as long as one search, and `--max-steps` bounds that too.

## Not covered

- Matching `Bytes`, and streaming matching.
- Case folding beyond each character's own lower case.
- Backreferences, lookaround and any backtracking engine.
- A pattern literal that the checker validates before the program runs.
- Glob patterns.
