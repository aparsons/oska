#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Rewrite a .vsix that `vsce package` made so the same input gives the same bytes.

    scripts/release/vsix-normalize.py <in.vsix> <out.vsix>

vsce writes file times and an entry order that follow the machine. This copies
every entry unchanged (same names, same bytes) in sorted order, with the time in
SOURCE_DATE_EPOCH (default 1980-01-01), mode 0644 and one compression level.
It refuses a symlink, a name that leaves the archive, and a repeated name.
"""

import os
import sys
import time
import zipfile


def die(message):
    sys.exit(f"vsix-normalize.py: {message}")


def main():
    if len(sys.argv) != 3:
        die("usage: vsix-normalize.py <in.vsix> <out.vsix>")
    src, out = sys.argv[1:]
    stamp = int(os.environ.get("SOURCE_DATE_EPOCH", "315532800"))
    date_time = time.gmtime(max(stamp, 315532800))[:6]
    members = {}
    with zipfile.ZipFile(src) as archive:
        for info in archive.infolist():
            name = info.filename
            if name.endswith("/"):
                continue
            if name.startswith("/") or ".." in name.split("/"):
                die(f"{name} leaves the archive")
            if (info.external_attr >> 28) == 0xA:
                die(f"{name} is a symlink")
            if name in members:
                die(f"{name} appears twice")
            members[name] = archive.read(name)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name in sorted(members):
            entry = zipfile.ZipInfo(name, date_time)
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.external_attr = 0o644 << 16
            entry.create_system = 3
            archive.writestr(entry, members[name])


if __name__ == "__main__":
    main()
