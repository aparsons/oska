#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Measure `oskac lsp` latency (spec #275, ticket #1218).

Usage: scripts/lsp-latency.py [path-to-oskac] [functions-per-module]

Builds throwaway packages of 1, 10 and 40 modules in a temporary folder,
starts `oskac lsp` on each and prints, in milliseconds:

  cold    process start to the first diagnostics of an opened file
  body    one-line edit of a function body to the diagnostics that follow
  sig     edit of a function signature, a caller elsewhere now wrong
  hover   a hover request after the check (the position index is built
          by the check, so this is the cost of answering from it)
  rss     peak resident memory of the server, in MiB (Linux)

The debounce (60 ms) is part of body and sig. The budget in #275 is
diagnostics within 200 ms of the last keystroke and a cold start under 2 s.
Linux only. Reads and writes nothing outside its temporary folder.
"""
import json
import os
import subprocess
import sys
import tempfile
import time

OSKAC = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/release/oskac")
PER_MODULE = int(sys.argv[2]) if len(sys.argv) > 2 else 25


def frame(message):
    body = json.dumps(message).encode()
    return b"Content-Length: %d\r\n\r\n" % len(body) + body


class Server:
    def __init__(self, root):
        self.proc = subprocess.Popen(
            [OSKAC, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, cwd=root)
        self.next_id = 0

    def send(self, message):
        self.proc.stdin.write(frame(message))
        self.proc.stdin.flush()

    def read(self):
        length = 0
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise SystemExit("the server closed its output")
            line = line.strip()
            if not line:
                break
            if line.lower().startswith(b"content-length:"):
                length = int(line.split(b":")[1])
        return json.loads(self.proc.stdout.read(length))

    def call(self, method, params):
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        while True:
            reply = self.read()
            if reply.get("id") == self.next_id:
                return reply

    def notify(self, method, params):
        self.send({"jsonrpc": "2.0", "method": method, "params": params})

    def diagnostics(self):
        while True:
            reply = self.read()
            if reply.get("method") == "textDocument/publishDiagnostics":
                return reply["params"]

    def peak_mib(self):
        with open(f"/proc/{self.proc.pid}/status") as status:
            for line in status:
                if line.startswith("VmHWM:"):
                    return int(line.split()[1]) / 1024
        return float("nan")


def module_text(index, count, bad_caller=False):
    out = []
    for n in range(count):
        out.append(f"pub fn f{index}_{n}(x: Int) -> Int {{\n    let y = x + {n}\n    y * 2\n}}\n")
    if bad_caller:
        out.append("pub fn caller() -> Int {\n    m0.f0_0(1)\n}\n")
    return "\n".join(out)


def build(root, modules):
    os.makedirs(os.path.join(root, "src"))
    with open(os.path.join(root, "oska.toml"), "w") as f:
        f.write('[package]\nname = "bench"\nversion = "0.1.0"\n')
    uses = "".join(f"use pkg.m{i}\n" for i in range(modules))
    for i in range(modules):
        with open(os.path.join(root, "src", f"m{i}.osk"), "w") as f:
            f.write(module_text(i, PER_MODULE))
    main = uses + "\nfn main() {}\n" + "\npub fn caller() -> Int {\n    m0.f0_0(1)\n}\n"
    path = os.path.join(root, "src", "main.osk")
    with open(path, "w") as f:
        f.write(main)
    return path, main


def uri(path):
    return "file://" + path


def measure(modules):
    with tempfile.TemporaryDirectory(prefix="oska-lsp-bench") as root:
        main_path, main = build(root, modules)
        start = time.perf_counter()
        server = Server(root)
        server.call("initialize", {"processId": None, "rootUri": uri(root), "capabilities": {}})
        server.notify("initialized", {})
        server.notify("textDocument/didOpen", {"textDocument": {
            "uri": uri(main_path), "languageId": "oska", "version": 1, "text": main}})
        server.diagnostics()
        cold = (time.perf_counter() - start) * 1000

        def edit(text, version):
            begin = time.perf_counter()
            server.notify("textDocument/didChange", {
                "textDocument": {"uri": uri(main_path), "version": version},
                "contentChanges": [{"text": text}]})
            server.diagnostics()
            return (time.perf_counter() - begin) * 1000

        body = edit(main.replace("m0.f0_0(1)", "m0.f0_0(2)"), 2)
        # A call with a text where an Int is wanted: the signature is the
        # same, the body changed. Then a changed signature in the callee file.
        sig = edit(main.replace("m0.f0_0(1)", 'm0.f0_0("a")'), 3)
        begin = time.perf_counter()
        server.call("textDocument/hover", {
            "textDocument": {"uri": uri(main_path)},
            "position": {"line": modules + 4, "character": 8}})
        hover = (time.perf_counter() - begin) * 1000
        peak = server.peak_mib()
        server.call("shutdown", None)
        server.notify("exit", None)
        server.proc.wait(timeout=10)
        return cold, body, sig, hover, peak


def main():
    print(f"oskac lsp latency, {PER_MODULE} functions per module (milliseconds, MiB)")
    print(f"{'modules':>8} {'cold':>8} {'body':>8} {'sig':>8} {'hover':>8} {'rss':>8}")
    for modules in (1, 10, 40):
        cold, body, sig, hover, peak = measure(modules)
        print(f"{modules:>8} {cold:>8.0f} {body:>8.0f} {sig:>8.0f} {hover:>8.0f} {peak:>8.0f}")


main()
