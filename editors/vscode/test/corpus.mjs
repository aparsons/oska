// SPDX-License-Identifier: Apache-2.0
// Colour every .osk file in the repository with the TextMate grammar, through
// vscode-textmate (the tokeniser VS Code uses), and compare it with the lexer:
// every keyword token of `oskac lex` must be in a keyword scope, every
// constant in a constant scope, every string and number in its own scope
// (spec #1223, ticket #1237).
//
// usage: node corpus.mjs <oskac> <repo-root>

import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const textmate = require("vscode-textmate");
const oniguruma = require("vscode-oniguruma");

const [oskac, root] = process.argv.slice(2).map((p) => resolve(p));
if (!oskac || !root) {
  console.error("usage: node corpus.mjs <oskac> <repo-root>");
  process.exit(2);
}

const wasm = readFileSync(join(dirname(require.resolve("vscode-oniguruma")), "onig.wasm"));
const onig = oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength)).then(() => ({
  createOnigScanner: (patterns) => new oniguruma.OnigScanner(patterns),
  createOnigString: (s) => new oniguruma.OnigString(s),
}));
const registry = new textmate.Registry({
  onigLib: onig,
  loadGrammar: async (scopeName) => {
    if (scopeName !== "source.oska") return null;
    const path = join(here, "..", "syntaxes", "oska.tmLanguage.json");
    return textmate.parseRawGrammar(readFileSync(path, "utf8"), path);
  },
});
const grammar = await registry.loadGrammar("source.oska");
if (!grammar) throw new Error("the grammar did not load");

/** The scopes of each UTF-16 index of `text`. */
function colour(text) {
  const scopes = new Array(text.length);
  let stack = textmate.INITIAL;
  let offset = 0;
  for (const line of text.split("\n")) {
    const result = grammar.tokenizeLine(line + "\n", stack);
    for (const token of result.tokens) {
      for (let i = token.startIndex; i < Math.min(token.endIndex, line.length); i++) {
        scopes[offset + i] = token.scopes;
      }
    }
    stack = result.ruleStack;
    offset += line.length + 1;
  }
  return scopes;
}

/** The lexer's tokens of `file`, or null when it does not lex. */
function lex(file) {
  const done = spawnSync(oskac, ["lex", file], { encoding: "utf8" });
  if (done.status !== 0) return null;
  const tokens = [];
  for (const line of done.stdout.split("\n")) {
    const m = /^\s*(\d+)\.\.(\d+)\s+(\w+)(?:\((\w+)\))?/.exec(line);
    if (m) tokens.push({ start: +m[1], end: +m[2], kind: m[3], detail: m[4] });
  }
  return tokens;
}

const files = execFileSync("git", ["ls-files", "*.osk"], { cwd: root, encoding: "utf8" })
  .split("\n")
  .filter(Boolean);

const expect = (token) => {
  switch (token.kind) {
    case "Keyword":
      return token.detail === "True" || token.detail === "False" ? "constant.language" : "keyword.";
    case "Int":
    case "Float":
      return "constant.numeric";
    case "Str":
    case "SinkStr":
      return "string.";
    default:
      return null;
  }
};

let checked = 0;
let skipped = 0;
const problems = [];
const counts = {};
for (const name of files) {
  const file = join(root, name);
  const tokens = lex(file);
  if (!tokens) {
    skipped++;
    continue;
  }
  const bytes = readFileSync(file);
  const text = bytes.toString("utf8");
  // Byte offset of each UTF-16 index, to read the lexer's byte spans.
  const indexAt = new Map();
  let byte = 0;
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i);
    indexAt.set(byte, i);
    byte += Buffer.byteLength(String.fromCodePoint(cp));
    i += cp > 0xffff ? 2 : 1;
  }
  const scopes = colour(text);
  for (const token of tokens) {
    const want = expect(token);
    if (!want) continue;
    const at = scopes[indexAt.get(token.start)] ?? [];
    counts[token.kind] = (counts[token.kind] ?? 0) + 1;
    if (!at.some((scope) => scope.startsWith(want))) {
      const line = text.slice(0, indexAt.get(token.start)).split("\n").length;
      problems.push(`${name}:${line}: ${token.kind}${token.detail ? "(" + token.detail + ")" : ""} has scopes [${at.join(" ")}], want ${want}`);
    }
  }
  checked++;
}

console.log(`${checked} files coloured, ${skipped} skipped (they do not lex), tokens ${JSON.stringify(counts)}`);
if (checked < 100) problems.push(`only ${checked} files were checked: is the corpus found?`);
if (problems.length > 0) {
  console.error(problems.slice(0, 40).join("\n"));
  console.error(`${problems.length} problem(s)`);
  process.exit(1);
}
