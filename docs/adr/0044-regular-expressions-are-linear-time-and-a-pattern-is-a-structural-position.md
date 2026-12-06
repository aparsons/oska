# Regular expressions are linear-time, and a pattern is a structural position

- **Status:** Accepted (2026-11-29), for the regular expressions spec (#945).

Oska gets a `std.regex` module. A regular expression library brings two risks that Oska is built to avoid: a backtracking engine lets a crafted pattern or input run for exponential time (ReDoS), and a pattern built from untrusted text lets an attacker decide what the program matches. This record fixes the engine class, the grammar, the match rule, the trust rule, the limits, the Unicode data and the step cost. The build tickets then decide none of them. They are hard to change once programs depend on what a pattern means.

## Decision

- **A linear-time engine only.** Matching takes time proportional to the length of the input times the size of the pattern. There are no backreferences and no lookaround, in `std`, now or later. The engine is a Pike-style simulation: it runs a compiled program over the input once, and it keeps a list of active threads whose length is bounded by the size of the program. A pattern that uses a construct that would need backtracking is a **compile error** that names the construct and the byte offset.
- **Written in Oska.** The module is Oska source in `oska-check`'s `std` directory, like `std.json`. It adds no capability, no intrinsic, no crate and no dependency.
- **Compile, then match.** `regex.compile(pattern: String) -> Result<Regex, RegexError>`. A `Regex` is a value. Its methods are `is_match`, `find`, `find_all`, `captures`, `replace`, `replace_all`, `replace_literal`, `replace_all_literal` and `split`. A match reports **byte offsets** into the input and the matched text.
- **A pattern is a structural position.** The `pattern` parameter is a plain `String`, which is trusted text (ADR 0006), so untrusted text as a pattern is `E0300`. `regex.escape(text: Untrusted<String>) -> String` turns any text into a literal that matches exactly that text, so "search for what the user typed" is one explicit call. A replacement **template** is a structural position too: it is a trusted `String`, and `regex.escape_template` makes any text a literal template.
- **Untrusted input stays untrusted.** Matching untrusted text is allowed. Every match text and capture of untrusted input is untrusted. Offsets, counts and booleans are trusted.
- **Limits are on and cannot be switched off.** A pattern is at most 4096 bytes (`R0001`). A compiled program has at most 10000 instructions (`R0002`), which also bounds a repeat such as `a{1000}` of a group. A pattern has at most 64 capture groups (`R0014`) and nests at most 100 deep (`R0015`). A counted repeat bound is at most 1000 (`R0010`). No flag, parameter or run limit raises one.

### The grammar

The grammar is pinned. A pattern means the same on every release and every platform. Anything not listed is an error, never an extension.

- **Literals.** Any code point except `\ . + * ? ( ) | [ ] { } ^ $`. A bare `}` or `]` outside a construct is `R0008` too, so that a typing mistake cannot become a literal.
- **Any.** `.` is any code point except `\n`. With the flag `s`, it is any code point.
- **Escapes.** The metacharacters (`\\ . + * ? ( ) | [ ] { } ^ $`) give themselves. `\n \r \t` give line feed, carriage return and tab. `\x{H…}` gives the code point with one to six hex digits (not a surrogate, at most `10FFFF`). A backslash before any other ASCII punctuation character gives that character. Any other escape of a letter or digit, and a backslash before a character that is not ASCII, is `R0008`, so a future class can be added without changing the meaning of a pattern.
- **Classes of one character.** `\d` is `0` to `9` only. `\w` is `\p{Alphabetic}`, `\p{Numeric}` and `_`. `\s` is `\p{White_Space}`. `\D`, `\W` and `\S` are the complements. `\p{Name}` and `\P{Name}` (the complement) name a property: `Alphabetic`, `Numeric`, `Lowercase`, `Uppercase`, `White_Space` or `Control`. Another name is `R0013`.
- **Sets.** `[...]` holds single characters, ranges `a-z`, escapes and the classes above, and `[^...]` is the complement. A `-` first or last is a literal. A range whose end is before its start is `R0011`. There are no nested sets, no intersections and no POSIX `[:alpha:]` classes.
- **Repeats.** `*`, `+`, `?`, `{n}`, `{n,}` and `{n,m}` (with `n <= m <= 1000`). Each takes a suffix `?` to be lazy: it prefers fewer. A repeat with nothing to repeat is `R0009`. A repeat of a repeat (`a**`) is `R0009`; write a group. A possessive suffix `+` is `R0005`.
- **Groups.** `(...)` captures and is numbered from 1 by the position of its opening parenthesis. `(?:...)` does not capture. `(?<name>...)` captures and has a name too: letters, digits and `_`, not starting with a digit, at most 32 bytes, unique in the pattern (`R0012`).
- **Alternation.** `a|b`. A branch can be empty.
- **Anchors.** `^` is the start of the input and `$` the end. With the flag `m` they are the start and the end of a line (before and after `\n`). `\A` and `\z` are the start and the end of the input, whatever the flags. `\b` is a word boundary and `\B` is not one, with a word character as `\w` says.
- **Flags.** Flags are written only at the very start of the pattern, as `(?flags)`, and nowhere else: `i` (case-insensitive), `m` (multi-line anchors) and `s` (a dot matches `\n`). A flag group later in the pattern is `R0005`. Case-insensitive matching compares a character with another by the character's own Unicode lower case, one character at a time (the same mapping as `to_lowercase`); no other case folding exists.
- **Not allowed, with the code they give.** A backreference (`\1` to `\9`, `\k<name>`) is `R0003`. Lookahead and lookbehind (`(?=`, `(?!`, `(?<=`, `(?<!`) are `R0004`. Atomic groups (`(?>`), recursion, conditionals, possessive repeats and mid-pattern flags are `R0005`. Each message names the construct and says what to write instead.
- **Other errors.** An unclosed group or set, or a pattern that ends after `\`, is `R0006`. An unmatched `)` is `R0007`.

A `RegexError` has the fields `code` (the `R` code), `offset` (the byte offset in the pattern where the problem starts), `construct` (the text of the construct, for a construct that is refused) and `message` (a sentence that says the fix). The codes are stable. A new code takes the next number and never changes an old one.

### The match rule

A match is **leftmost-first**: the match that starts at the smallest offset wins. Among the matches that start there, the one the pattern prefers wins, by this order: of two alternatives, the earlier one; of a greedy repeat, more repetitions; of a lazy repeat, fewer. So `a|ab` finds `a` in `ab`, and `a+?` finds one `a`. This is the rule of Perl and of the common linear-time engines, and a Pike simulation that keeps its threads in priority order gives it with no backtracking.

`find_all` finds the matches one after the other, each search starting where the last match ended. After an **empty** match it starts one code point later, and an empty match at the exact end of the previous non-empty match is not reported. `split` cuts the input between the matches `find_all` gives; a split on an empty match cuts between code points. `captures` reports the groups of the one winning match, each as present with its offsets and text or absent (an `Option`).

### Replacement templates

`replace` and `replace_all` read a trusted template: `$1`, `${1}`, `${name}` insert a group, `$0` the whole match, and `$$` a literal `$`. `$` followed by digits reads all the digits, so `${1}0` is group 1 and then `0`. A group that does not exist is `R0016` and the call returns `Err`. A group that did not take part gives an empty text. `replace_literal` and `replace_all_literal` take no template: the replacement text goes in as it is. A bare `$` followed by anything else is `R0016`.

### Unicode and the step cost

- **Over code points.** Matching reads the UTF-8 bytes of a `String` and decodes code points. The text is valid UTF-8 by type, so matching cannot fail on a bad byte. Matching `Bytes` is out of scope.
- **The Unicode version is the pinned Rust's.** The class tables (`Alphabetic`, `Numeric`, `Lowercase`, `Uppercase`, `White_Space`, `Control`) are generated from the Rust in `rust-toolchain.toml`, as the tables for `dbg` and `to_lowercase` already are (`docs/agents/rust.md`). The pinned Rust 1.100.0 is **Unicode 18.0.0**. `scripts/bump-rust.sh` regenerates the data, and a data test fails if the committed data differs from what the generator makes. A new Rust may change what a class holds; the release notes say so.
- **The step cost.** The engine is Oska code, so ADR 0021 counts it with no extra rule, and the interpreter and the native backend stop at the same step. By construction the matching loop does one outer iteration for each code point of the input plus one at its end, and each iteration visits each of at most `m` live threads once, where `m` is the number of instructions in the compiled program (a class test is a binary search in a table of at most 1500 ranges, a case-insensitive test is up to three of them). One search (`is_match`, `find`, `captures`) therefore takes at most `64 * (n + 1) * m` steps for an input of `n` code points, the search's own setup (marks and blank captures) included and the cost of `compile` not included. The bound is a test: patterns with nested repeats (`(a*)*b`, `(a|a)*b`, `(a+)+$`) run on inputs of 10, 100 and 1000 code points, and the test fails if the steps pass the bound or grow faster than `n`. `compile` costs at most `16 * m + 8 * len + 6000` steps for a pattern of `len` bytes (the six thousand is decoding the property tables, which only a pattern that uses them pays). `find_all`, `split` and the replace methods run one search after another, each from where the last match ended, so they take at most `(matches + 1)` searches. A pattern that keeps a high-priority thread alive to the end of the input and then falls back (`a+b|a` on a long run of `a`) makes every search scan to the end, so those methods are quadratic in `n` in the worst case, and `--max-steps` bounds them. This is the same bound RE2 documents for iterating over matches. If the engine ticket finds the constants too small it amends this record with the measured ones; the shape does not change.
- **Memory.** A thread holds a program counter and the capture offsets, so one search uses memory proportional to `m` times the number of groups, never to the length of the input beyond the input itself.

### A literal for a checked pattern

A pattern literal whose syntax the checker validates, like a sink literal, is **a later spec**, not part of this one. This record makes it possible: a pattern is a trusted `String` constant, so the checker can run `compile` on it at check time without changing what a pattern is.

## Why

An attacker who can pick the pattern or the input can use the cost of a backtracking engine as a weapon. With a linear-time engine, the cost is a product of two sizes that both have limits, and `--max-steps` stops a long match in the same step on both backends. Dropping backreferences and lookaround is the price, and it is a fair one: nothing in them is needed for validating and picking apart text, and a program that truly needs them can write a parser, as it does for everything else. Making the pattern a structural position follows the rule that untrusted text must not decide what the program does (ADR 0006): the one thing an agent needs, searching for what a user typed, is `regex.escape`, which is explicit and short. A fixed list of errors with byte offsets lets an agent correct a bad pattern in one step. Taking the Unicode data from the pinned Rust adds no network step, no download and no second data source to keep, and the bump script already regenerates two tables the same way.

## Considered options

- **A backtracking engine with a step limit.** Rejected: it would make backreferences and lookaround possible, but every pattern would cost an unknown number of steps, and a pattern would behave differently under a limit. The point is that the cost is known from the sizes.
- **A DFA only.** Rejected for now: a DFA can need exponential memory for a pattern, and its size would have to be limited as well. A lazy DFA is an optimisation that can be added later behind the same grammar.
- **A native intrinsic for matching.** Rejected: it would add unsafe code or a new runtime path, would not be counted in steps without extra work, and would need a second implementation for the interpreter (ADR 0013).
- **A pattern as `Untrusted<String>` with a check.** Rejected: the same reason as in ADR 0006. A forgotten check would let an attacker choose the pattern. The one safe way in is `escape`.
- **Flags anywhere in the pattern.** Rejected: a flag in the middle changes the meaning of what follows, and an agent reading the pattern would have to track it. Flags at the start keep the pattern readable left to right.
- **The full Unicode general categories and scripts (`\p{L}`, `\p{Greek}`).** Rejected for now: Rust's standard library has the six properties above and no more, and adding a second data source would add a download and a licence. A later spec can add a source and more names without changing any pattern that exists, because an unknown name is an error today.
- **`\d` as Unicode digits.** Rejected: `\d` in validation code usually means `0` to `9`, and a number from another script would pass a check and fail the parse. `\p{Numeric}` is there for the wide meaning.
- **Byte offsets versus character offsets.** Byte offsets are chosen so that the match is cheap to report from a byte-level engine, and because the matched text is returned with them. The prelude's `slice` counts characters, so a program that slices the input uses the match text instead.

## Consequences

- The glossary gains **Pattern** and **Regex**, in the untrusted data cluster beside Structural position.
- `E0300` already covers untrusted text as a pattern or a template, because the parameter is a trusted `String`. The attack tests in the trust ticket prove it.
- The error codes `R0001` to `R0016` are new, and the next free `R` code is `R0017`, checked late on main.
- The class data lives in `oska-check` and is regenerated by `scripts/bump-rust.sh`. A change to which properties exist, to the grammar or to the step bound amends this record.
- A pattern that was an error today can become valid later only by adding a construct that is listed as an error here for a reason other than backtracking (a new class name, a new flag at the start). Backreferences and lookaround never become valid.

## Amendment: untrusted patterns inside `std.shacl` (2026-12-06)

- **Status:** Accepted for the knowledge graph spec (`std.rdf` with SHACL-core). Adam chose it on 2026-12-06. It needs his merge, because it relaxes a rule that this record states.

SHACL's `sh:pattern` reads its pattern from a shapes graph, which is data, so the text is untrusted. The rule above makes that `E0300` for every program, and `regex.escape` cannot help, because `sh:pattern` means a pattern and not a literal.

**Decision.** `regex.osk` gets a function that takes `Untrusted<String>` and returns `Result<Regex, RegexError>`. It is `pub(pkg)`, so only `std.shacl` can call it. The public `compile` is unchanged: a pattern a program writes is still a trusted `String`, and untrusted text as a pattern in a program is still `E0300`. Every limit still holds and cannot be raised, and the engine is the same linear-time engine, so a hostile pattern costs at most the step bound above. Matches against untrusted input stay untrusted. The grammar stays pinned: a shape whose pattern uses a refused construct (a backreference, lookaround, a `\p{...}` name that is not listed) gets the `R` error and the shape is reported as unsupported, never run in another dialect.

**Why.** The danger the rule guards against is a person's text deciding what a program does. A shapes graph is not a person's search box. It is the rule set the validator was asked to apply, and every other constraint in it (`sh:class`, `sh:in`, `sh:datatype`) is equally chosen by whoever wrote the file. The trust decision therefore belongs to the shapes graph as a whole, and a validator in `std.shacl` makes it once. Keeping the function `pub(pkg)` keeps the exception to one caller, so the rule still holds for every program a person writes.

**Option rejected here.** A public `regex.compile_untrusted`, even with tighter limits. It would give every program the door that the first rejection in "Considered options" closed. A second caller needs its own amendment.

**Not settled here.** SHACL names the XPath `fn:matches` syntax for `sh:pattern`, which differs from this grammar. The spec lists the supported subset and checks it against the SHACL and XPath text.
