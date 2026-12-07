// SPDX-License-Identifier: Apache-2.0
// Parse and highlight every .osk file of the repository with the tree-sitter
// grammar and compare it with the lexer (spec #1223, ticket #1240): no file
// parses to an error node, and every keyword, constant, string and number token
// of `oskac lex` is captured by a highlight query of the right kind.
//
// usage: node corpus.mjs <oskac> <tree-sitter> <repo-root>
// Needs no npm package: the only tool is the pinned tree-sitter binary.

import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const grammarDir = resolve(here, "..");
const [oskac, treeSitter, root] = process.argv.slice(2).map((p) => resolve(p));
if (!oskac || !treeSitter || !root) {
  console.error("usage: node corpus.mjs <oskac> <tree-sitter> <repo-root>");
  process.exit(2);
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

const tracked = execFileSync("git", ["ls-files", "*.osk"], { cwd: root, encoding: "utf8" })
  .split("\n")
  .filter(Boolean);
const lexed = new Map();
for (const name of tracked) {
  const tokens = lex(join(root, name));
  if (tokens) lexed.set(join(root, name), tokens);
}

const env = { ...process.env };
function run(args, files) {
  const done = spawnSync(treeSitter, [...args, ...files], {
    cwd: grammarDir,
    env,
    encoding: "utf8",
    maxBuffer: 1 << 29,
  });
  return done;
}

const problems = [];
const files = [...lexed.keys()];

// 1. No error node anywhere. `parse --quiet` prints one line per file with an
//    error, and exits 1 then.
const parsed = run(["parse", "--quiet"], files);
if (parsed.status !== 0) {
  const lines = (parsed.stdout + parsed.stderr).split("\n").filter((l) => /ERROR|MISSING/.test(l));
  problems.push(...lines.slice(0, 20).map((l) => `parse: ${l}`));
  if (lines.length === 0) problems.push(`parse failed: ${parsed.stderr.slice(0, 300)}`);
}

// 2. Every token the lexer classifies is captured by the query.
const queried = run(["query", "queries/highlights.scm"], files);
if (queried.status !== 0) problems.push(`query failed: ${queried.stderr.slice(0, 300)}`);
const captures = new Map(); // file -> Map("row:col" -> [capture names])
let current = null;
for (const line of queried.stdout.split("\n")) {
  if (line && !line.startsWith(" ")) {
    current = new Map();
    captures.set(line.trim(), current);
    continue;
  }
  const m = /capture: \d+ - ([\w.]+), start: \((\d+), (\d+)\)/.exec(line);
  if (m && current) {
    const key = `${m[2]}:${m[3]}`;
    if (!current.has(key)) current.set(key, []);
    current.get(key).push(m[1]);
  }
}

const want = (token) => {
  switch (token.kind) {
    case "Keyword":
      return token.detail === "True" || token.detail === "False" ? "constant" : "keyword";
    case "Int":
    case "Float":
      return "number";
    case "Str":
      return "string";
    case "SinkStr":
      return "function.macro";
    default:
      return null;
  }
};

const counts = {};
for (const [file, tokens] of lexed) {
  const bytes = readFileSync(file);
  const lineStart = [0];
  for (let i = 0; i < bytes.length; i++) if (bytes[i] === 10) lineStart.push(i + 1);
  const found = captures.get(file) ?? new Map();
  for (const token of tokens) {
    const kind = want(token);
    if (!kind) continue;
    let row = 0;
    while (row + 1 < lineStart.length && lineStart[row + 1] <= token.start) row++;
    const names = found.get(`${row}:${token.start - lineStart[row]}`) ?? [];
    counts[token.kind] = (counts[token.kind] ?? 0) + 1;
    if (!names.some((n) => n === kind || n.startsWith(kind + "."))) {
      problems.push(`${file.slice(root.length + 1)}:${row + 1}: ${token.kind}${token.detail ? "(" + token.detail + ")" : ""} captured as [${names.join(" ")}], want ${kind}`);
    }
  }
}

console.log(`${lexed.size} files parsed, tokens ${JSON.stringify(counts)}`);
if (lexed.size < 100) problems.push(`only ${lexed.size} files were checked: is the corpus found?`);
if (problems.length > 0) {
  console.error(problems.slice(0, 40).join("\n"));
  console.error(`${problems.length} problem(s)`);
  process.exit(1);
}
