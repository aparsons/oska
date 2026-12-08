# The language server: `oskac lsp`

`oskac lsp` is a language server. An editor, or a coding agent, starts it and gets the checker's diagnostics as you type, go to definition, find references, hover and an outline, with no plugin of Oska's own to install. It speaks the Language Server Protocol, version 3.17, over standard input and output.

This page covers what the server answers, what it does not do, and how to set up an editor. It does not cover the protocol itself.

## What it answers

- **Diagnostics.** The server checks the whole package of each file you have open, with your unsaved text in place of the file on disk, and publishes what `oskac check` would report. Each code links to its page on oskalang.dev. A burst of edits is checked once, a moment after the last one.
- **Go to definition.** On a name, it gives the place that defines it: a function, a type, a local, a parameter. It works across the modules of a package and into the packages the program depends on, from the package cache.
- **Find references.** It lists every use of a name and respects scope: a local that has the name of a function is not a use of the function.
- **Hover.** It shows the type of a value. For a function it also shows the authority the function needs, in the words of the [authority report](capabilities.md), and for a capability that was narrowed, what it was narrowed from.
- **Document and workspace symbols.** The outline of a file, and a search for a function or type by name across the open packages.
- **Semantic tokens.** Colour from the server for keywords, strings, numbers and comments, and for names by kind (function, type, trait, field, variable, parameter), with a `definition` modifier on a declaration and an `authority` modifier on a value that holds a capability, in a full-document request (no range or delta). A grammar in the editor still gives the first colour; the server's tokens refine it. Zed turns them on only with `"semantic_tokens": "combined"`, and Helix does not use them yet (see the [research note](../research/2026-12-helix-zed-semantic-tokens.md)).

After a syntax error the server keeps answering from the last check that worked, so that navigation does not go dark in the middle of an edit. Such an answer says in its hover that it is out of date, and the positions are mapped onto your current text as well as the lines allow.

## What it does not do

It does not complete code, rename, format or offer quick fixes. Run `oskac fmt` and `oskac fix` for those.

It only reads. It opens no network connection, starts no program, writes no file, and never runs the code it analyses. It refuses a file that is not on the local disk, and a path that leaves the folders the client opened and the package cache. Opening a folder in an editor, and trusting that folder in the editor, does not change this.

## Positions

The server uses `utf-8` positions when the client offers them, and `utf-16` otherwise, the one encoding every client must support. A lone carriage return (a `\r` that no `\n` follows) is not supported as a line ending: the server reports a diagnostic on it.

## Set up an editor

Every editor below needs `oskac` on its `PATH` and starts `oskac lsp` for files that end in `.osk`. Take the path of the server from your own user settings, not from a setting that a project folder can carry: a folder you cloned must not be able to choose the program your editor runs.

### VS Code

Each release ships a VS Code extension, `oska-vscode.vsix`: syntax colors for `.osk` files and the language server. It is not on the Marketplace yet. It is signed with the release key, like every other file of the release, so check it before you install it:

```sh
tag=v0.7.0   # the release you want
base=https://github.com/aparsons/oska/releases/download/$tag
curl -fsSLO "$base/oska-vscode.vsix" -O "$base/SHA256SUMS" -O "$base/SHA256SUMS.sig"
curl -fsSL https://oskalang.dev/oska-release.pub -o oska-release.pub
ssh-keygen -l -E sha256 -f oska-release.pub
printf 'oska-release %s\n' "$(cat oska-release.pub)" > allowed
ssh-keygen -Y verify -f allowed -I oska-release -n oska-release -s SHA256SUMS.sig < SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS
code --install-extension oska-vscode.vsix
```

The key fingerprint must be the one in the [install guide](install.md#verify-a-release-by-hand), the signature check must print `Good "oska-release" signature`, and `sha256sum` must say `oska-vscode.vsix: OK`. On macOS use `shasum -a 256 -c` for the last check. If you have the GitHub CLI, `gh attestation verify oska-vscode.vsix --repo aparsons/oska` also checks where the file was built.

The extension starts `oskac` from your `PATH`. To use another copy, set `oska.server.path` in your **user** settings. VS Code ignores that setting in a workspace or folder, so a folder you cloned cannot choose the program your editor runs. The extension needs no other setting.

Without the extension, use any generic language client extension that takes a command, and give it `oskac` with the argument `lsp` for the language of `.osk` files.

### Neovim

For the language server only:

```lua
vim.filetype.add({ extension = { osk = "oska" } })
vim.lsp.config("oska", {
  cmd = { "oskac", "lsp" },
  filetypes = { "oska" },
  root_markers = { "oska.toml" },
})
vim.lsp.enable("oska")
```

For colors, add the tree-sitter grammar from `editors/tree-sitter` in the Oska repository, with `nvim-treesitter`. Check out the tag you use, because the parser must match the tag's `oskac`:

```lua
require("nvim-treesitter.parsers").oska = {
  install_info = {
    url = "https://github.com/aparsons/oska",
    revision = "v0.7.0",
    location = "editors/tree-sitter",
  },
  filetype = "oska",
}
```

Then copy `editors/tree-sitter/queries/highlights.scm` to `queries/oska/highlights.scm` in your Neovim configuration folder and run `:TSInstall oska`. This grammar only colors tokens. It does not parse expressions, so do not use it for folding or text objects. It was checked with the tree-sitter command line tool and not in Neovim itself.

### Helix

```toml
[[language]]
name = "oska"
scope = "source.oska"
file-types = ["osk"]
roots = ["oska.toml"]
comment-token = "//"
language-servers = ["oskac"]

[language-server.oskac]
command = "oskac"
args = ["lsp"]

[[grammar]]
name = "oska"
source = { git = "https://github.com/aparsons/oska", rev = "v0.7.0", subpath = "editors/tree-sitter" }
```

Set `rev` to the tag you use, run `hx --grammar fetch` and `hx --grammar build`, and copy `editors/tree-sitter/queries/highlights.scm` to `queries/oska/highlights.scm` in your Helix runtime folder. The grammar only colors tokens. It was checked with the tree-sitter command line tool and not in Helix itself.

### Zed

Zed loads a grammar and starts a language server through an extension, and Oska does not ship one yet; the grammar in `editors/tree-sitter` is the part such an extension would use. Until then, map `.osk` to a language Zed knows with `file_types` in `settings.json`, and add a custom server in the `lsp` settings with the command `oskac` and the arguments `lsp`.

### Emacs

```elisp
(add-to-list 'auto-mode-alist '("\\.osk\\'" . prog-mode))
(with-eval-after-load 'eglot
  (add-to-list 'eglot-server-programs '(prog-mode . ("oskac" "lsp"))))
```

Limit the second line to a mode of your own if you use `prog-mode` for other languages. Oska has no Emacs major mode or grammar yet: only the server is supported.

### Claude Code

The `oska` [plugin](agent-guide.md#the-claude-code-plugin) starts `oskac lsp` for `.osk` files, so the agent can find a definition or the references of a name in a program, not only check it. The plugin turns the server's diagnostics off: the [post-edit hook](cli-reference.md#oskac-hook) stays the one source of check results, so the agent is not told about each error twice.

## Turn diagnostics off

A client can send `initializationOptions` of `{"diagnostics": false}` in `initialize`. The server then publishes no diagnostics and answers everything else as before.

## When it does not work

- **Nothing happens.** Run `oskac --version` in the shell the editor uses. If it is not found, add the installer's `bin_dir` to the `PATH` of the editor.
- **No answer on a name.** The file is probably not in a package. Put an `oska.toml` in the folder that holds `src/`.
- **A hover says it is out of date.** The file has a syntax error. The answer comes from the last check that worked; fix the error and it updates.

See also the [CLI reference](cli-reference.md#oskac-lsp) and the [troubleshooting guide](troubleshooting.md).
