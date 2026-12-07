// SPDX-License-Identifier: Apache-2.0
// How the extension starts the Oska language server. This module has no
// dependency on the `vscode` module, so a test can run it under plain Node.
"use strict";

/** The program that runs when no user setting names another. */
const DEFAULT_SERVER = "oskac";

/**
 * The program to run, from the `inspect()` result of the `oska.server.path`
 * setting. Only the user's own value (`globalValue`) counts. A value from a
 * workspace or a folder is ignored, so a project you open cannot choose the
 * program your editor runs. The manifest also gives the setting the
 * `application` scope, which VS Code allows in user settings only; this is the
 * second guard.
 */
function serverPath(inspected) {
  const user = inspected && inspected.globalValue;
  if (typeof user === "string" && user.trim() !== "") {
    return user.trim();
  }
  return DEFAULT_SERVER;
}

/**
 * The `Executable` that vscode-languageclient starts: `oskac lsp`, talking
 * over standard input and output. `transport` stays unset on purpose. With
 * `TransportKind.stdio` the client appends `--stdio` to the arguments, which
 * `oskac lsp` does not take; with no transport it speaks over the child's
 * stdin and stdout, which is what `oskac lsp` does. The client starts the
 * program directly, with no shell.
 */
function serverOptions(configuration) {
  return {
    command: serverPath(configuration.inspect("server.path")),
    args: ["lsp"],
  };
}

module.exports = { DEFAULT_SERVER, serverPath, serverOptions };
