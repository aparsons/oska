# Oska for VS Code

Syntax colours for `.osk` files, and the Oska language server (`oskac lsp`):
errors as you type, go to definition, find references, hover and an outline.

You need `oskac` installed. By default the extension runs `oskac` from your
`PATH`. To use another copy, set `oska.server.path` in your **user** settings.
A workspace or folder setting cannot choose the program: it is ignored.

This extension is not on the Marketplace. Each Oska release ships it as
`oska-vscode.vsix`, signed with the same key as the other release files.
Install it with `code --install-extension oska-vscode.vsix`, and check it first
as the release docs say: https://oskalang.dev/guide/language-server.html

The code is in https://github.com/aparsons/oska under `editors/vscode`.
