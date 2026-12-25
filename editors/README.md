# Editor support

Grammars and the VS Code extension for Oska (spec #1223). The lexer is the one
source of truth: `oskac lex --tables` prints its keyword, operator and literal
tables, and `generate-tables.py` writes everything the grammars take from it.

- `generate-tables.py` writes `tables/lexer-tables.json`,
  `tables/grammar-tables.json`, `vscode/syntaxes/oska.tmLanguage.json` (the
  hand-written `oska.tmLanguage.template.json` with the lexer's alternations
  filled in) and `tree-sitter/grammar.js` (from `grammar.template.js`). `--check` changes nothing and fails when a file is stale.
- `vscode/test/corpus.mjs` colours every `.osk` file of the repository with the
  TextMate grammar, through `vscode-textmate` (the tokeniser VS Code uses), and
  compares it with `oskac lex`: each keyword must be in a keyword scope, `true`
  and `false` in a constant scope, strings and numbers in theirs.
- `scripts/editors/run.sh` runs both, the pin checks, the Node tests and the
  tree-sitter checks. It is the `editor grammars` step of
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

## VS Code extension

`vscode/` is a thin extension: the generated grammar, `launch.js` (starts
`oskac lsp`) and `extension.js` (a `vscode-languageclient` client). Its one
runtime package, `vscode-languageclient`, is pinned by hash in
`package-lock.json`.

- **The `oskac` path** is the setting `oska.server.path`, with the
  `application` scope, which VS Code allows in user settings only. `launch.js`
  also reads only the user's own value from `inspect()`, so a workspace or
  folder cannot choose the program the editor runs.
- **Native stdio server.** `vscode-languageclient` takes an `Executable`:
  `{ command: "oskac", args: ["lsp"] }`. Leave `transport` unset: with
  `TransportKind.stdio` the client appends `--stdio` to the arguments (read in
  `lib/node/main.js`), and `oskac lsp` does not take it. With no transport the
  client speaks over the child's stdin and stdout, which is what `oskac lsp`
  does (checked against `oskac lsp` answering `initialize`). The client starts
  the program directly, with no shell. The document selector is `scheme: file`,
  because the server reads local files only.
- **Pins.** `vscode/test/pins.mjs` fails on a range instead of an exact version,
  a lock entry without a registry URL and a SHA-512 hash, a package that nothing
  lists, an install-time script, and an npm file outside `editors/vscode`.
- **Tests.** `node --test vscode/test/*.test.mjs`: the launcher against a fake
  `oskac` that records its arguments, the workspace setting being ignored, the
  manifest, and the pin check on bad trees.

The signed `.vsix` is built by the release workflow (ticket #1239).
