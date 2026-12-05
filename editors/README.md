# Editor support

Grammars and the VS Code extension for Oska (spec #1223). The lexer is the one
source of truth: `oskac lex --tables` prints its keyword, operator and literal
tables, and `generate-tables.py` writes everything the grammars take from it.

- `generate-tables.py` writes `tables/lexer-tables.json`,
  `tables/grammar-tables.json` and `vscode/syntaxes/oska.tmLanguage.json` (the
  hand-written `oska.tmLanguage.template.json` with the lexer's alternations
  filled in). `--check` changes nothing and fails when a file is stale.
- `vscode/test/corpus.mjs` colours every `.osk` file of the repository with the
  TextMate grammar, through `vscode-textmate` (the tokeniser VS Code uses), and
  compares it with `oskac lex`: each keyword must be in a keyword scope, `true`
  and `false` in a constant scope, strings and numbers in theirs.
- `scripts/editors/run.sh` runs both. It is the `editor grammars` step of
  `scripts/check.sh` (`--group editors`), the one group that needs Node, so CI
  runs it in its own job.
- npm packages are pinned by hash in `vscode/package-lock.json` and installed
  with `npm ci --ignore-scripts` (ADR 0067). Nothing in `crates/` depends on
  this directory.
