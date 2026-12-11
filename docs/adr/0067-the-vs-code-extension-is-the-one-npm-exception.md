# The VS Code extension is the one npm exception

ADR 0009 and ADR 0011 keep outside crates out of the workspace, and the same care applies to code from any package registry. VS Code cannot start a language server without an extension, and an extension needs the npm package `vscode-languageclient`, a bundler and `vsce` to package it. We decided to ship a thin extension (a TextMate grammar and a launcher for `oskac lsp`) in its own directory, with those dependencies pinned by hash and never reachable from the compiler, its tests or its release build. The extension is released as a `.vsix` on GitHub Releases with the same signature and provenance as the other artifacts. The Marketplace is a later step that a person runs, because it needs a publisher account and a long-lived token.

We considered shipping only a grammar and documenting a third-party generic client, which keeps the rule whole but leaves VS Code users running unreviewed code that Oska does not choose. We considered a client written by hand over the VS Code API, which has no outside code but is a large amount of work for little gain. The tree-sitter grammar for Helix, Zed and Neovim needs a Node and C toolchain, and it falls under this exception on the same terms: pinned, in its own directory, and outside the compiler's build.

## Consequences

- CI for the extension runs in its own job, so a change to a pinned package cannot affect the checks for the compiler.
- A new package in the extension's tree needs the same review as a new crate: `scripts/check.sh` is extended to reject an unpinned or unlisted one.
- The extension reads the `oskac` path from user settings only, never from workspace settings.
