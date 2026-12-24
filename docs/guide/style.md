# Style guide

`oskac fmt` writes one style, with no options and no config file. This page states it. The formatter is `oska_syntax::format_source`, and the golden files in `crates/oska-syntax/tests/format_golden/` and `crates/oska-syntax/tests/format_comments_golden/` and the property tests in `crates/oskac/tests/fmt_properties.rs` prove it. Run `oskac fmt` before you commit, and `oskac fmt --check` to see what is not formatted (`scripts/check.sh` runs it over the repo's own files). The commands are in the [CLI reference](cli-reference.md#oskac-fmt).

## The rules

- **Four spaces** for each level of indentation, and no tabs.
- **At most 100 columns** a line. A construct that fits on the rest of its line stays on it. A construct that does not breaks, outermost first: a call, a list, a parameter list, a struct literal, a field list or a `match` has one entry a line, indented one level, and the closer on its own line. A long expression breaks after its operator (`&&`, `||`, `+` and the others), and the lines after the first are indented one level.
- **Trailing commas** are added where a list, a call, a parameter list or a field list breaks across lines, and removed where it fits on one line, as [the design notes](../design.md) say.
- **Blank lines.** One blank line between items, statements, arms, fields and variants is kept; a run of blank lines becomes one. A blank line after `{` or before `}` is dropped.
- **Blocks.** A function body always has its own lines. Another block, such as the body of an `if`, a `for` or a `while`, or the fields of a `struct`, stays on one line, spaces inside the braces, when it holds one short entry that fits and no comment (`if x > 1 { return 1 }`, `struct Point { x: Int, y: Int }`); otherwise it breaks.
- **Literals are never touched.** Strings, sink literals such as `sql"..."`, escapes and numbers are written byte for byte, and parentheses stay where you put them. The formatter never renames, reorders or drops anything. Before it returns, it parses its output and compares the tree with the input's (spans aside), and it refuses to return text whose tree differs.

Formatting twice gives the same result as formatting once.

## The width

The width is 100 columns, the figure the first run chose. Before it was fixed, the formatter ran over the repo's `.osk` files and the diff was read: calls, lists and signatures that were 101 to over 1000 columns wide broke into one entry a line, and short `if` bodies written on three lines collapsed to one. Over the files the repo checks, no line is left wider than 100 columns except a string literal or a comment, which the formatter does not break (a trailing comment does not count toward the width).

## Comments

Every comment is kept, once, in order, and its text is not changed (only trailing whitespace is dropped). It goes where its position in the source names:

- A comment on its own lines goes above the entry that follows it (an item, statement, `match` arm, variant, field, call argument or list item), at that entry's indentation. A doc comment above a `pub` item stays above it.
- A comment after code stays at the end of that line.
- A comment on its own line with nothing after it in its block, list or file goes just before the closing brace or bracket, or at the end of the file.

A comment in any other position is **refused**: the formatter prints its line number, leaves the file as it is and exits with 2. The positions are inside an expression or a header (between `if` and its condition, say), before `else`, in an empty `()` or `[]`, and in a type. The formatter never moves such a comment, because moving it would change which code it appears to describe. Move the comment to its own line above the statement, or to the end of the line, and format again.

## Files that are not formatted

`scripts/check.sh` runs `oskac fmt --check` over every tracked `.osk` file except:

- `crates/oska-check/src/`: the prelude and the `std` signature files are prelude mode, not user code.
- `scripts/x509-roots/fixture/`: the golden output of a generator (`scripts/x509-roots/generate.py`), compared byte for byte.
- `crates/*/tests/`: inputs of the test suites. Many are broken on purpose, are cryptographic test vectors, or are read by tests that name their line numbers, so they are not rewritten. The property tests still run the formatter over every one of them, and require that it keeps the three properties (same text twice, same tree, same comments).

Seven files in the repo are refused by `oskac fmt`; the property test names the first six (it skips symlinks). None holds a comment it cannot place; each is a test input that is meant not to be formatted:

- `crates/oska-eval/tests/fixtures/validate/failing/broken-start/start/src/page.osk`: does not parse, on purpose (the evaluation harness's `validate` must reject it).
- `crates/oskac/tests/fixtures/check_verdict/parse_error.osk`: does not parse, on purpose (the `oskac check` verdict test).
- `crates/oskac/tests/fixtures/error_nodes/main.osk`: does not parse, on purpose (the checker's error-node tests).
- `crates/oskac/tests/fixtures/recovery_items/pkg/src/main.osk` and `util.osk`: do not parse, on purpose (the item-level recovery tests).
- `crates/oskac/tests/fixtures/recovery_statements/main.osk`: does not parse, on purpose (the statement-level recovery test).
- `crates/oskac/tests/fixtures/packages/symlink/src/alias.osk`: a symlink, which `oskac fmt` never writes through.
