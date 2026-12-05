# Editor support

Grammars and the VS Code extension for Oska (spec #1223). The lexer is the one
source of truth: `oskac lex --tables` prints its keyword, operator and literal
tables, and `generate-tables.py` writes the tables the grammars embed.

- `generate-tables.py` writes `tables/lexer-tables.json` and
  `tables/grammar-tables.json`. `--check` changes nothing and fails when either
  file is stale; the test `cargo test -p oskac --test lexer_tables` runs it.
- Nothing in `crates/` depends on this directory.
