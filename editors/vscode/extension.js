// SPDX-License-Identifier: Apache-2.0
// The Oska extension: starts `oskac lsp` for .osk files. The syntax colours
// come from the grammar in syntaxes/, which needs no code.
"use strict";

const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");
const { serverOptions } = require("./launch");

let client;

function activate() {
  client = new LanguageClient(
    "oska",
    "Oska Language Server",
    serverOptions(vscode.workspace.getConfiguration("oska")),
    // The server reads files on the local disk only.
    { documentSelector: [{ scheme: "file", language: "oska" }] },
  );
  return client.start();
}

function deactivate() {
  return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate };
