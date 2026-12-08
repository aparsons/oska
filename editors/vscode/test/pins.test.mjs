// SPDX-License-Identifier: Apache-2.0
// Tests of the npm pin check (ADR 0067, ticket #1238).
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync, cpSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { checkPins, checkTree } from "./pins.mjs";

const hash = "sha512-" + "A".repeat(86) + "==";
const entry = (version, extra = {}) => ({
  version,
  resolved: `https://registry.npmjs.org/x/-/x-${version}.tgz`,
  integrity: hash,
  ...extra,
});
const good = () => ({
  pkg: { name: "t", version: "0.0.0", dependencies: { a: "1.0.0" }, devDependencies: { c: "3.0.0" } },
  lock: {
    lockfileVersion: 3,
    packages: {
      "": { dependencies: { a: "1.0.0" }, devDependencies: { c: "3.0.0" } },
      "node_modules/a": entry("1.0.0", { dependencies: { b: "^2.0.0" } }),
      "node_modules/b": entry("2.1.0"),
      "node_modules/c": entry("3.0.0"),
    },
  },
});

test("a pinned, hashed, listed tree passes", () => {
  const { pkg, lock } = good();
  assert.deepEqual(checkPins(pkg, lock), []);
});

test("a range instead of an exact version fails", () => {
  for (const range of ["^1.0.0", "~1.0.0", "*", "latest", "1", ">=1.0.0", "git+https://example.com/a.git", "file:../a"]) {
    const { pkg, lock } = good();
    pkg.dependencies.a = range;
    assert.ok(checkPins(pkg, lock).some((p) => p.includes("pin an exact version")), range);
  }
});

test("a package that is not in package.json but is in the lock file fails", () => {
  const { pkg, lock } = good();
  lock.packages["node_modules/sneaky"] = entry("1.0.0");
  assert.ok(checkPins(pkg, lock).some((p) => p.includes("sneaky") && p.includes("nothing lists it")));
});

test("a package that package.json lists but the lock file lacks fails", () => {
  const { pkg, lock } = good();
  pkg.dependencies.d = "4.0.0";
  const problems = checkPins(pkg, lock);
  assert.ok(problems.some((p) => p.includes("out of date")));
  assert.ok(problems.some((p) => p.includes("d is in package.json but not in package-lock.json")));
});

test("a package with no sha512 hash, or not from the registry, fails", () => {
  let { pkg, lock } = good();
  delete lock.packages["node_modules/b"].integrity;
  assert.ok(checkPins(pkg, lock).some((p) => p.includes("no sha512")));
  ({ pkg, lock } = good());
  lock.packages["node_modules/b"].resolved = "https://example.com/b.tgz";
  assert.ok(checkPins(pkg, lock).some((p) => p.includes("not resolved from")));
});

test("a version in the lock file other than the pinned one fails", () => {
  const { pkg, lock } = good();
  lock.packages["node_modules/a"].version = "1.0.1";
  assert.ok(checkPins(pkg, lock).some((p) => p.includes("pins 1.0.0")));
});

test("install-time scripts and optional dependencies fail", () => {
  let { pkg, lock } = good();
  pkg.scripts = { postinstall: "node evil.js" };
  assert.ok(checkPins(pkg, lock).some((p) => p.includes("scripts.postinstall")));
  ({ pkg, lock } = good());
  pkg.optionalDependencies = { e: "1.0.0" };
  assert.ok(checkPins(pkg, lock).some((p) => p.includes("optionalDependencies")));
});

test("the real editors tree passes", () => {
  const editors = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
  assert.deepEqual(checkTree(editors), []);
});

test("an npm file outside editors/vscode fails", () => {
  const editors = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
  const copy = mkdtempSync(join(tmpdir(), "oska-pins-"));
  try {
    cpSync(join(editors, "vscode", "package.json"), join(copy, "vscode", "package.json"), { recursive: true });
    cpSync(join(editors, "vscode", "package-lock.json"), join(copy, "vscode", "package-lock.json"));
    mkdirSync(join(copy, "tree-sitter"));
    writeFileSync(join(copy, "tree-sitter", "package.json"), '{"dependencies":{"x":"^1.0.0"}}');
    assert.ok(checkTree(copy).some((p) => p.includes("tree-sitter/package.json")));
  } finally {
    rmSync(copy, { recursive: true, force: true });
  }
});
