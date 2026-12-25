#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Write the editor grammars' tables from the lexer (spec #1223, ticket #1236).

The lexer is the one source of truth. `oskac lex --tables` prints its keyword,
operator and literal tables as JSON. This script saves them as
`tables/lexer-tables.json`, derives `tables/grammar-tables.json` (the
regular-expression alternations the grammars embed) and fills the TextMate
template into `vscode/syntaxes/oska.tmLanguage.json`, and fills the tree-sitter template into
`tree-sitter/grammar.js`. All four outputs are committed.

    editors/generate-tables.py            write the four files
    editors/generate-tables.py --check    change nothing; exit 1 if any of them
                                          differs from a fresh run
    editors/generate-tables.py --from F   read the lexer's tables from the file
                                          F instead of running `oskac` (tests)

`--oskac PATH` names the `oskac` to run (default: `target/debug/oskac` in the
repository when it exists, else `oskac` on PATH). The script reads the
templates and writes only its four outputs.
"""

import argparse
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TABLES = os.path.join(HERE, "tables")
LEXER_TABLES = os.path.join(TABLES, "lexer-tables.json")
GRAMMAR_TABLES = os.path.join(TABLES, "grammar-tables.json")
SYNTAXES = os.path.join(HERE, "vscode", "syntaxes")
TEXTMATE_TEMPLATE = os.path.join(SYNTAXES, "oska.tmLanguage.template.json")
TEXTMATE_GRAMMAR = os.path.join(SYNTAXES, "oska.tmLanguage.json")
TREE_SITTER = os.path.join(HERE, "tree-sitter")
TREE_SITTER_TEMPLATE = os.path.join(TREE_SITTER, "grammar.template.js")
TREE_SITTER_GRAMMAR = os.path.join(TREE_SITTER, "grammar.js")

SECTIONS = ("keywords", "constants", "operators", "delimiters", "separators")


def run_oskac(oskac):
    """The lexer's tables, as `oskac lex --tables` prints them."""
    done = subprocess.run(
        [oskac, "lex", "--tables"], capture_output=True, text=True, check=False
    )
    if done.returncode != 0:
        sys.exit(f"`{oskac} lex --tables` failed:\n{done.stderr}")
    return done.stdout


def validate(tables):
    if tables.get("version") != 1:
        sys.exit("lexer tables: unknown version")
    for section in SECTIONS:
        words = tables.get(section)
        if not words or len(set(words)) != len(words):
            sys.exit(f"lexer tables: section {section!r} is empty or repeats a word")
    if not isinstance(tables.get("literals"), dict):
        sys.exit("lexer tables: missing literals")


def escape(word):
    """Escape only the regular-expression metacharacters, so the result is
    valid in Oniguruma, JavaScript (also with the `u` flag) and Rust."""
    return re.sub(r"[\\^$.|?*+()\[\]{}]", lambda m: "\\" + m.group(0), word)


def alternation(words):
    """A regular expression that matches any of `words`, longest first, so
    that `==` wins over `=`. Escaped for Oniguruma and JavaScript alike."""
    ordered = sorted(words, key=lambda w: (-len(w), w))
    return "|".join(escape(w) for w in ordered)


def derive(tables):
    """The patterns the grammars embed."""
    return {
        "version": 1,
        "keywordPattern": r"\b(?:" + alternation(tables["keywords"]) + r")\b",
        "constantPattern": r"\b(?:" + alternation(tables["constants"]) + r")\b",
        "operatorPattern": alternation(tables["operators"]),
        "delimiterPattern": alternation(tables["delimiters"]),
        "separatorPattern": alternation(tables["separators"]),
        "commentPrefix": tables["literals"]["comment"],
        "stringDelimiter": tables["literals"]["string"],
        "escapePattern": r"\\(?:" + alternation(tables["literals"]["escapes"]) + ")",
    }


def fill(node, names):
    """`node` with each `@name@` in its strings replaced by `names[name]`."""
    if isinstance(node, str):
        for name, value in names.items():
            node = node.replace("@" + name + "@", value)
        if re.search(r"@[a-z]+@", node):
            sys.exit(f"textmate template: an unfilled placeholder in {node!r}")
        return node
    if isinstance(node, list):
        return [fill(item, names) for item in node]
    if isinstance(node, dict):
        return {key: fill(value, names) for key, value in node.items()}
    return node


def textmate(tables):
    """The TextMate grammar: the hand-written template with the lexer's
    alternations filled in."""
    with open(TEXTMATE_TEMPLATE, encoding="utf-8") as handle:
        template = json.load(handle)
    names = {
        "keywords": alternation(tables["keywords"]),
        "constants": alternation(tables["constants"]),
        "operators": alternation(tables["operators"]),
        "delimiters": alternation(tables["delimiters"]),
        "separators": alternation(tables["separators"]),
        "escapes": r"\\(?:" + alternation(tables["literals"]["escapes"]) + ")",
    }
    return fill(template, names)


def tree_sitter(tables):
    """grammar.js: the template with each `/*@name@*/ []` replaced by the
    lexer's list. tree-sitter generate then makes src/ from it."""
    with open(TREE_SITTER_TEMPLATE, encoding="utf-8") as handle:
        text = handle.read()
    for name in SECTIONS:
        marker = "/*@" + name + "@*/ []"
        if marker not in text:
            sys.exit(f"tree-sitter template: no marker for {name}")
        text = text.replace(marker, json.dumps(tables[name]))
    if "/*@" in text:
        sys.exit("tree-sitter template: an unfilled marker")
    return text


def render(value):
    return json.dumps(value, indent=2, ensure_ascii=False) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--oskac")
    parser.add_argument("--from", dest="source")
    args = parser.parse_args()

    oskac = args.oskac
    if args.source is not None:
        with open(args.source, encoding="utf-8") as handle:
            text = handle.read()
    elif oskac is None:
        local = os.path.join(HERE, "..", "target", "debug", "oskac")
        oskac = "oskac" if not os.path.exists(local) else os.path.abspath(local)
        text = run_oskac(oskac)
    else:
        text = run_oskac(oskac)
    tables = json.loads(text)
    validate(tables)
    # The lexer's own text is kept as it prints it, so the diff of the
    # committed copy is the diff of the lexer's table.
    outputs = {
        LEXER_TABLES: text,
        GRAMMAR_TABLES: render(derive(tables)),
        TEXTMATE_GRAMMAR: render(textmate(tables)),
        TREE_SITTER_GRAMMAR: tree_sitter(tables),
    }

    stale = []
    for path, wanted in outputs.items():
        try:
            with open(path, encoding="utf-8") as handle:
                current = handle.read()
        except FileNotFoundError:
            current = None
        if current != wanted:
            stale.append(path)
            if not args.check:
                with open(path, "w", encoding="utf-8") as handle:
                    handle.write(wanted)
    if args.check and stale:
        names = ", ".join(os.path.relpath(p, HERE) for p in stale)
        sys.exit(
            f"stale: editors/{names} differ from the lexer. "
            "Run `editors/generate-tables.py` and commit the result."
        )


if __name__ == "__main__":
    main()
