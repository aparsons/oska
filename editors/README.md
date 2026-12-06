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

## tree-sitter

`tree-sitter/` is a token-level grammar for Helix, Zed and Neovim, made for
highlighting: `grammar.js` (generated from `grammar.template.js` and the lexer's
tables), the generated parser source in `src/` (committed), and
`queries/highlights.scm`. It does not parse expressions or declarations; names
after `fn`, `struct`, `enum` and `trait` are found from adjacent tokens.

The CLI is a binary release asset. The npm package that wraps it downloads it
without a hash, so `tree-sitter/install-cli.sh` downloads the asset itself and
runs it only when its SHA-256 equals the one in `tree-sitter/cli-sha256.txt`.
`tree-sitter/test/corpus.mjs` parses every `.osk` file of the repository, checks
there is no error node, and checks that every keyword, constant, string and
number token of `oskac lex` is captured by a highlight query.
