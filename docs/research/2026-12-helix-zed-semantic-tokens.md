# Do Helix and Zed use a language server's semantic tokens?

Date of access: 2026-12-05

Ticket [#1242](https://github.com/aparsons/oska/issues/1242), spec [#1224](https://github.com/aparsons/oska/issues/1224) (semantic tokens for `oskac lsp`).

## Answer in brief

- **Zed: yes, but off by default.** The `semantic_tokens` setting has three values: `off` (default), `combined` and `full`. A user must turn it on.
- **Helix: no evidence of support.** I found no `semanticTokens` client capability, no feature flag and no setting in the docs or the source on `master`. Treat Helix as unsupported. Open issues and PRs were not checked (see "Limits").
- **Consequence for #1243 to #1245.** Semantic tokens refine colour in VS Code and, when the user opts in, in Zed. They are not the colour source for Helix. Helix, Neovim and Zed's default mode need the tree-sitter grammar from spec [#1223](https://github.com/aparsons/oska/issues/1223).

## Zed

Source: [Semantic tokens](https://zed.dev/docs/semantic-tokens.html) and [Configuring languages](https://zed.dev/docs/configuring-languages.html).

- "Semantic tokens are controlled by the `semantic_tokens` setting. By default, semantic tokens are disabled."
- Values: `off` ("Do not request semantic tokens from language servers. Uses tree-sitter highlighting only." Default), `combined` (the server's tokens overlay tree-sitter), `full` ("Use LSP semantic tokens exclusively. Tree-sitter highlighting is disabled entirely for buffers with semantic token support.").
- The setting works globally or per language under `languages`. Changing it may need `editor: restart language server`.
- Theme mapping: `global_lsp_settings.semantic_token_rules`. A rule matches `token_type` and `token_modifiers` and picks a theme style. "Rules are matched in order, and the first matching rule wins." Order: user rules, extension rules, Zed defaults.
- The standard token types (`function`, `type`, `class`, `parameter`, `property`, `keyword`, `string`, `number`, `comment` and others) and modifiers (`declaration`, `definition`, `readonly`, and others) are listed on the page. A custom type, such as an Oska `capability`, has no default style. A user or an extension would need a rule for it.
- Release: [release notes 1.27.0](https://zed.dev/releases) (2026-11-04) mention a fix for `semantic_tokens: "full"`, so the setting exists in 1.27.0. The release that introduced it is not verified.

**What a server must advertise for Zed.** The docs do not say. They link only to the LSP 3.17 token type list. Whether Zed sends range or delta requests, handles multiline tokens, or honours the negotiated position encoding is not documented. Inference: a server that answers `textDocument/semanticTokens/full` and declares a legend works, because that is the minimum of the protocol. Test it before relying on it.

## Helix

Sources: [languages docs](https://docs.helix-editor.com/languages.html), [`helix-lsp/src/client.rs` on master](https://github.com/helix-editor/helix/blob/master/helix-lsp/src/client.rs), [CHANGELOG.md](https://github.com/helix-editor/helix/blob/master/CHANGELOG.md), [releases](https://github.com/helix-editor/helix/releases), [25.07 highlights](https://helix-editor.com/news/release-25-07-highlights/).

- The docs list language server features up to `inlay-hints`. "Semantic" appears nowhere, and no configuration key exists.
- In `client.rs`, the `LanguageServerFeature` match has no semantic tokens variant, and the `initialize` client capabilities (completion, hover, rename, code action, diagnostics, inlay hints, document link, call hierarchy, document symbol, colour provider and others) include no `semantic_tokens` entry.
- No release body or changelog line I read mentions semantic tokens. The latest release I saw is 25.07.1 (2025-07-18).

## What the semantic token tickets should assume

1. Advertise `full` only, with a legend, as the spec already says. Both clients that may use it work with that.
2. Do not rely on semantic tokens for colour in Helix or Neovim. The tree-sitter grammar (#1223) covers them.
3. For Zed, the user must set `semantic_tokens` to `combined`. Tell users in the editor support docs. A theme rule is needed for the custom `capability` type and the authority modifier; ship a sample rule in the docs, or map capability to a standard type if Zed has no custom ones.
4. Re-check Helix when it releases a version after 25.07.1.

## Limits

- GitHub issue and PR search for both projects was blocked by `robots.txt`. A Helix pull request for semantic tokens may exist but is unmerged; I could not confirm.
- Zed's source and its docs folder were blocked. Claims about the exact server requirements come from inference, marked above.
- Only the editors' own pages above were used. No test with a real client was run.
