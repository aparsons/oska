#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Measure the weakening guard on this repository's history.

    python3 -I docs/research/2026-12-guard-false-positives.py <repo> <tip> <oskac> <workdir>

<repo> is the repository root, <tip> the newest commit of the sample, <oskac>
a built `oskac`, <workdir> a new directory outside the repository. It runs
`oskac check --guard <parent>` on every non-merge commit that touched a `.osk`
file or an `oska.toml`, then the guard library alone (no type check) on the
same targets, and prints every entry to judge by hand.
"""

import collections
import json
import os
import shutil
import subprocess
import sys

HARNESS = r'''use oska_check::guard::{approved_growth, weakening, Checks};
use std::path::Path;

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "osk") {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap().to_string();
            out.push((name, String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned()));
        }
    }
}

fn read(root: &Path) -> Result<Vec<Checks>, String> {
    let mut files = Vec::new();
    walk(root, root, &mut files);
    files.sort();
    files.iter().map(|(p, s)| Checks::read(p, s)).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (base, head) = (Path::new(&args[0]), Path::new(&args[1]));
    let (old, new) = match (read(base), read(head)) {
        (Ok(old), Ok(new)) => (old, new),
        (Err(e), _) | (_, Err(e)) => return println!("ERR {e}"),
    };
    let mut found = weakening(&old, &new);
    if let Ok(now) = std::fs::read_to_string(head.join("oska.toml")) {
        let before = std::fs::read_to_string(base.join("oska.toml")).ok();
        match approved_growth(before.as_deref(), &now) {
            Ok(more) => found.extend(more),
            Err(e) => return println!("ERR {e}"),
        }
    }
    for entry in found {
        println!("{}", entry.to_json());
    }
}
'''

MANIFEST = r'''[package]
name = "guard-measure"
version = "0.0.0"
edition = "2021"

[dependencies]
oska-check = { path = "REPO/crates/oska-check" }

[workspace]
'''

repo, tip, oskac, work = [sys.argv[1], sys.argv[2], os.path.abspath(sys.argv[3]), os.path.abspath(sys.argv[4])]
repo = os.path.abspath(repo)
clone = os.path.join(work, "clone")
os.makedirs(os.path.join(work, "harness", "src"))
with open(os.path.join(work, "harness", "Cargo.toml"), "w") as f:
    f.write(MANIFEST.replace("REPO", repo))
with open(os.path.join(work, "harness", "src", "main.rs"), "w") as f:
    f.write(HARNESS)
subprocess.run(["cargo", "build", "--quiet", "--release", "--manifest-path",
                os.path.join(work, "harness", "Cargo.toml")], cwd=repo, check=True)
harness = os.path.join(work, "harness", "target", "release", "guard-measure")


def git(*args):
    return subprocess.run(["git", *args], cwd=clone, check=True,
                          capture_output=True, text=True).stdout


if not os.path.isdir(clone):
    subprocess.run(["git", "clone", "--quiet", "--shared", "--no-checkout", repo, clone], check=True)

commits = git("rev-list", "--reverse", "--no-merges", tip, "--", "*.osk", "*oska.toml").split()
env = dict(os.environ, OSKA_HOME=os.path.join(work, "home"), OSKA_CACHE=os.path.join(work, "cache"))
rows = []
for c in commits:
    parents = git("rev-list", "--parents", "-n1", c).split()[1:]
    if not parents:
        rows.append({"commit": c, "target": None, "status": "root"})
        continue
    p = parents[0]
    changed = [l.split("\t") for l in git("diff-tree", "-r", "--no-renames", "--no-commit-id",
               "--name-status", p, c, "--", "*.osk", "*oska.toml").splitlines()]
    git("checkout", "--quiet", "--force", "--detach", c)
    targets = {}
    for status, path in changed:
        parts = path.split("/")
        package = None
        for i in range(len(parts) - 1, -1, -1):
            d = "/".join(parts[:i]) or "."
            if os.path.isfile(os.path.join(clone, d, "oska.toml")):
                package = d
                break
        rel = path if package in (None, ".") else path[len(package) + 1:]
        if package is not None and (rel == "oska.toml" or rel.startswith("src/")):
            targets.setdefault(package, []).append((status, path))
        else:
            targets.setdefault(path, []).append((status, path))
    for target, files in sorted(targets.items()):
        row = {"commit": c, "target": target, "files": files}
        is_dir = os.path.isdir(os.path.join(clone, target))
        if not os.path.exists(os.path.join(clone, target)):
            row["status"] = "gone"
        elif all(s == "A" for s, _ in files) and not is_dir:
            row["status"] = "new"
        else:
            r = subprocess.run([oskac, "check", "--guard", p, "--format=json", target],
                               cwd=clone, env=env, capture_output=True, text=True, timeout=600)
            row["exit"] = r.returncode
            try:
                report = json.loads(r.stdout)
            except (ValueError, IndexError):
                report = {}
            if "weakening" in report:
                row["status"] = "flagged" if report["weakening"] else "clean"
                row["weakening"] = report["weakening"]
            else:
                row["status"] = "refused"
                codes = sorted({d.get("code") for d in report.get("diagnostics", [])})
                row["why"] = r.stderr.strip()[:300] or " ".join(map(str, codes))

        rows.append(row)
    print(c[:9], len(targets), flush=True)


def export(rev, target, dest):
    """The regular `.osk` files the CLI would read for `target` at `rev`."""
    shutil.rmtree(dest, ignore_errors=True)
    os.makedirs(dest)
    is_dir = git("cat-file", "-t", f"{rev}:{target}" if target != "." else f"{rev}:").strip() == "tree"
    spec = [f"{target}/src", f"{target}/oska.toml"] if is_dir else [target]
    n = 0
    for line in git("ls-tree", "-r", "-z", rev, "--", *spec).split("\0"):
        if not line:
            continue
        meta, path = line.split("\t", 1)
        mode, _, obj = meta.split()
        if mode not in ("100644", "100755") or not path.endswith((".osk", "oska.toml")):
            continue
        rel = os.path.relpath(path, target) if is_dir else os.path.basename(path)
        os.makedirs(os.path.dirname(os.path.join(dest, rel)), exist_ok=True)
        open(os.path.join(dest, rel), "wb").write(subprocess.run(["git", "cat-file", "blob", obj], cwd=clone, check=True, capture_output=True).stdout)
        n += path.endswith(".osk")
    return n


for row in rows:
    if row["status"] not in ("clean", "flagged", "refused"):
        continue
    c, target = row["commit"], row["target"]
    p = git("rev-parse", c + "^").strip()
    try:
        have = export(p, target, os.path.join(work, "base"))
    except subprocess.CalledProcessError:
        have = 0
    if not have:
        row["lib"] = "no_base"
        continue
    export(c, target, os.path.join(work, "head"))
    r = subprocess.run([harness, os.path.join(work, "base"), os.path.join(work, "head")], check=True, capture_output=True, text=True)
    lines = r.stdout.splitlines()
    if lines and lines[0].startswith("ERR "):
        row["lib"], row["lib_why"] = "unparsed", lines[0][4:]
    else:
        row["lib"] = "flagged" if lines else "clean"
        row["lib_weakening"] = [json.loads(l) for l in lines]

with open(os.path.join(work, "rows.json"), "w") as f:
    json.dump(rows, f, indent=1)
by = collections.defaultdict(list)
for row in rows:
    by[row["commit"]].append(row)
compared = ("clean", "flagged")
print("commits", len(by), "targets", len(rows))
print("targets by CLI status", dict(collections.Counter(r["status"] for r in rows)))
print("targets by library status", dict(collections.Counter(r.get("lib") for r in rows)))
print("commits with a target the CLI compared", sum(any(r["status"] in compared for r in x) for x in by.values()))
print("commits with every target compared", sum(all(r["status"] in compared for r in x) for x in by.values()))
print("commits with only new files", sum(all(r["status"] == "new" for r in x) for x in by.values()))
print("commits with a target the library compared", sum(any(r.get("lib") in compared for r in x) for x in by.values()))
print("commits flagged by the CLI", sum(any(r["status"] == "flagged" for r in x) for x in by.values()))
print("commits flagged by the library", sum(any(r.get("lib") == "flagged" for r in x) for x in by.values()))
for row in rows:
    for entry in row.get("lib_weakening", []):
        print(row["commit"][:8], row["target"], json.dumps(entry))
