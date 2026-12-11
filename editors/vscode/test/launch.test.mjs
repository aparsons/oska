// SPDX-License-Identifier: Apache-2.0
// Tests of the extension's package and launcher (ticket #1238): the launcher
// runs `oskac lsp` (a fake `oskac` records its arguments), and a path from a
// workspace setting never chooses the program.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const { serverOptions, serverPath, DEFAULT_SERVER } = require("../launch.js");
const manifest = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));

/** A stand-in for `workspace.getConfiguration("oska")`. */
const configuration = (inspected) => ({
  inspect: (key) => (key === "server.path" ? inspected : undefined),
});

test("the launcher runs `oskac lsp`", () => {
  assert.deepEqual(serverOptions(configuration({})), { command: "oskac", args: ["lsp"] });
});

test("the transport is left unset: `--stdio` would be appended to the arguments", () => {
  assert.equal("transport" in serverOptions(configuration({})), false);
});

test("the path comes from the user's setting", () => {
  assert.equal(serverPath({ globalValue: "/home/me/bin/oskac" }), "/home/me/bin/oskac");
  assert.equal(serverPath({ globalValue: "  /home/me/bin/oskac " }), "/home/me/bin/oskac");
});

test("a workspace or folder setting is ignored", () => {
  assert.equal(serverPath({ workspaceValue: "/evil/oskac" }), DEFAULT_SERVER);
  assert.equal(serverPath({ workspaceFolderValue: "/evil/oskac" }), DEFAULT_SERVER);
  assert.equal(serverPath({ globalValue: "/me/oskac", workspaceValue: "/evil/oskac", workspaceFolderValue: "/evil2/oskac" }), "/me/oskac");
  assert.equal(serverPath({ workspaceLanguageValue: "/evil/oskac", globalLanguageValue: "/evil/oskac" }), DEFAULT_SERVER);
});

test("an empty or missing setting falls back to oskac", () => {
  assert.equal(serverPath({ globalValue: "" }), DEFAULT_SERVER);
  assert.equal(serverPath({ globalValue: "   " }), DEFAULT_SERVER);
  assert.equal(serverPath({ globalValue: 7 }), DEFAULT_SERVER);
  assert.equal(serverPath(undefined), DEFAULT_SERVER);
});

test("the manifest gives the path setting the application scope, which user settings alone can hold", () => {
  const setting = manifest.contributes.configuration.properties["oska.server.path"];
  assert.equal(setting.scope, "application");
  assert.equal(setting.default, DEFAULT_SERVER);
});

test("the manifest contributes the .osk language and the grammar that exists", () => {
  const [language] = manifest.contributes.languages;
  assert.equal(language.id, "oska");
  assert.deepEqual(language.extensions, [".osk"]);
  assert.ok(existsSync(join(root, language.configuration)));
  const [grammar] = manifest.contributes.grammars;
  assert.equal(grammar.scopeName, "source.oska");
  assert.equal(grammar.language, "oska");
  assert.ok(existsSync(join(root, grammar.path)), "the generated grammar is committed");
  assert.ok(existsSync(join(root, manifest.main)));
  assert.deepEqual(manifest.activationEvents, ["onLanguage:oska"]);
});

test("the extension's runtime dependencies are one pinned package", () => {
  assert.deepEqual(manifest.dependencies, { "vscode-languageclient": "9.0.1" });
});

test("the extension only takes a document selector for files on the local disk", () => {
  const source = readFileSync(join(root, "extension.js"), "utf8");
  assert.match(source, /scheme: "file"/);
});

test(
  "started as the extension starts it, a fake oskac gets exactly `lsp`",
  { skip: process.platform === "win32" && "the fake is a script with a shebang" },
  async () => {
    const dir = mkdtempSync(join(tmpdir(), "oska-fake-"));
    try {
      const log = join(dir, "args.json");
      const fake = join(dir, "oskac");
      writeFileSync(fake, `#!/usr/bin/env node\nrequire("fs").writeFileSync(${JSON.stringify(log)}, JSON.stringify(process.argv.slice(2)));\n`);
      chmodSync(fake, 0o755);
      const options = serverOptions(configuration({ globalValue: fake }));
      assert.equal(options.command, fake);
      // The client spawns `command` with `args`, with no shell and stdio pipes.
      const child = spawn(options.command, options.args, { stdio: ["pipe", "pipe", "pipe"] });
      await new Promise((resolve, reject) => {
        child.on("error", reject);
        child.on("exit", resolve);
      });
      assert.deepEqual(JSON.parse(readFileSync(log, "utf8")), ["lsp"]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  },
);
