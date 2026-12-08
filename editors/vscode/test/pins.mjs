// SPDX-License-Identifier: Apache-2.0
// The npm pin check (ADR 0067): every package in the editor tools' tree is
// pinned to an exact version, locked with a SHA-512 hash from the npm registry,
// and listed, directly or through a package that is. `scripts/check.sh` runs
// it in the `editors` group; a package that fails it fails the check.
//
// usage: node pins.mjs <editors-dir>

import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const EXACT = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/;
const REGISTRY = "https://registry.npmjs.org/";
const LIFECYCLE = ["preinstall", "install", "postinstall", "prepare", "prepack"];

/** The problems of one package.json and its package-lock.json. */
export function checkPins(pkg, lock) {
  const problems = [];
  const listed = {};
  for (const field of ["dependencies", "devDependencies"]) {
    for (const [name, range] of Object.entries(pkg[field] ?? {})) {
      listed[name] = range;
      if (!EXACT.test(range)) {
        problems.push(`${field}.${name} is "${range}": pin an exact version`);
      }
    }
  }
  for (const field of ["optionalDependencies", "peerDependencies", "bundledDependencies", "bundleDependencies", "overrides"]) {
    if (pkg[field] !== undefined) problems.push(`${field} is not allowed: list the package in dependencies, pinned`);
  }
  for (const script of LIFECYCLE) {
    if (pkg.scripts?.[script] !== undefined) problems.push(`scripts.${script} would run at install time`);
  }

  if (lock.lockfileVersion !== 3) problems.push("package-lock.json: lockfileVersion must be 3");
  const entries = lock.packages ?? {};
  const root = entries[""] ?? {};
  for (const field of ["dependencies", "devDependencies"]) {
    const a = JSON.stringify(Object.entries(pkg[field] ?? {}).sort());
    const b = JSON.stringify(Object.entries(root[field] ?? {}).sort());
    if (a !== b) problems.push(`package-lock.json is out of date: its ${field} differ from package.json`);
  }

  const byName = new Map();
  for (const [path, entry] of Object.entries(entries)) {
    if (path === "") continue;
    const name = path.split("node_modules/").pop();
    if (!path.startsWith("node_modules/")) problems.push(`${path}: a package outside node_modules`);
    if (entry.link) problems.push(`${path}: a link, not a registry package`);
    if (typeof entry.resolved !== "string" || !entry.resolved.startsWith(REGISTRY)) {
      problems.push(`${path}: not resolved from ${REGISTRY}`);
    }
    if (typeof entry.integrity !== "string" || !entry.integrity.startsWith("sha512-")) {
      problems.push(`${path}: no sha512 integrity hash`);
    }
    byName.set(name, entry);
  }

  // Listed: reachable from a package.json dependency.
  const seen = new Set();
  const queue = Object.keys(listed);
  for (const name of queue) {
    if (seen.has(name)) continue;
    seen.add(name);
    const entry = byName.get(name);
    if (!entry) {
      problems.push(`${name} is in package.json but not in package-lock.json`);
      continue;
    }
    if (listed[name] !== undefined && entry.version !== listed[name]) {
      problems.push(`${name}: package-lock.json has ${entry.version}, package.json pins ${listed[name]}`);
    }
    for (const field of ["dependencies", "optionalDependencies"]) {
      queue.push(...Object.keys(entry[field] ?? {}));
    }
  }
  for (const name of byName.keys()) {
    if (!seen.has(name)) problems.push(`${name} is in package-lock.json but nothing lists it`);
  }
  return problems;
}

/** Every package.json under `dir`, outside node_modules. */
function packageFiles(dir) {
  const found = [];
  for (const name of readdirSync(dir)) {
    if (name === "node_modules") continue;
    const path = join(dir, name);
    if (statSync(path).isDirectory()) found.push(...packageFiles(path));
    else if (name === "package.json" || name === "package-lock.json" || name === "npm-shrinkwrap.json" || name === "yarn.lock" || name === "pnpm-lock.yaml") {
      found.push(path);
    }
  }
  return found;
}

/** The problems of the whole editors directory. */
export function checkTree(editors) {
  const problems = [];
  const vscode = join(editors, "vscode");
  const known = new Set([join(vscode, "package.json"), join(vscode, "package-lock.json")]);
  for (const path of packageFiles(editors)) {
    if (!known.has(path)) problems.push(`${path.slice(editors.length + 1)}: an npm file outside editors/vscode, which ADR 0067 does not list`);
  }
  if (existsSync(join(editors, "vscode", ".npmrc"))) problems.push("vscode/.npmrc: a registry or script setting nobody reviews");
  const pkg = JSON.parse(readFileSync(join(vscode, "package.json"), "utf8"));
  const lock = JSON.parse(readFileSync(join(vscode, "package-lock.json"), "utf8"));
  problems.push(...checkPins(pkg, lock));
  return problems;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const editors = resolve(process.argv[2] ?? ".");
  const problems = checkTree(editors);
  if (problems.length > 0) {
    console.error(problems.map((p) => `npm pins: ${p}`).join("\n"));
    process.exit(1);
  }
  console.log("npm pins: every package is pinned, hashed and listed");
}
