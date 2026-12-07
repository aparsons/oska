#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Pack a VS Code extension directory into a .vsix, the same bytes every time.

    scripts/release/vsix-pack.py <extension-dir> <version> <out.vsix>

A .vsix is a zip in the Open Packaging Conventions: `[Content_Types].xml`,
`extension.vsixmanifest`, and the extension's own files under `extension/`.
<extension-dir> holds the files to ship: `package.json`, the code, the grammar,
the production `node_modules`, and `LICENSE.txt`. The version written to
`package.json` and to the manifest is <version>. The zip's entries are sorted,
carry the time in SOURCE_DATE_EPOCH (default 1980-01-01) and mode 0644, so
packing the same directory twice gives the same file. Marketplace publishing
is not done here: the file is signed and attached to the release by the
release workflow (ADR 0067).
"""

import json
import os
import sys
import time
import zipfile
from xml.sax.saxutils import escape, quoteattr

CONTENT_TYPES = {
    ".json": "application/json",
    ".js": "application/javascript",
    ".md": "text/markdown",
    ".txt": "text/plain",
    ".vsixmanifest": "text/xml",
}


def die(message):
    sys.exit(f"vsix-pack.py: {message}")


def files_of(root):
    """Every file under `root`, as relative paths with `/`, sorted."""
    found = []
    for base, dirs, names in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d != ".bin")
        for name in names:
            path = os.path.join(base, name)
            if os.path.islink(path):
                die(f"{path} is a symlink; a .vsix holds regular files")
            rel = os.path.relpath(path, root).replace(os.sep, "/")
            if rel == "node_modules/.package-lock.json":
                continue
            found.append(rel)
    return sorted(found)


def manifest_xml(package):
    def prop(name, value):
        return f"      <Property Id={quoteattr(name)} Value={quoteattr(value)} />\n"

    repo = package.get("repository", {}).get("url", "")
    categories = ",".join(package.get("categories", []))
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<PackageManifest Version="2.0.0" '
        'xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" '
        'xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">\n'
        "  <Metadata>\n"
        f"    <Identity Language=\"en-US\" Id={quoteattr(package['name'])} "
        f"Version={quoteattr(package['version'])} Publisher={quoteattr(package['publisher'])} />\n"
        f"    <DisplayName>{escape(package['displayName'])}</DisplayName>\n"
        f'    <Description xml:space="preserve">{escape(package["description"])}</Description>\n'
        f"    <Categories>{escape(categories)}</Categories>\n"
        "    <GalleryFlags>Public</GalleryFlags>\n"
        "    <Properties>\n"
        + prop("Microsoft.VisualStudio.Code.Engine", package["engines"]["vscode"])
        + prop("Microsoft.VisualStudio.Code.ExtensionDependencies", "")
        + prop("Microsoft.VisualStudio.Code.ExtensionPack", "")
        + prop("Microsoft.VisualStudio.Code.ExtensionKind", "workspace")
        + prop("Microsoft.VisualStudio.Code.LocalizedLanguages", "")
        + prop("Microsoft.VisualStudio.Code.EnabledApiProposals", "")
        + prop("Microsoft.VisualStudio.Code.ExecutesCode", "true")
        + prop("Microsoft.VisualStudio.Services.Links.Source", repo)
        + prop("Microsoft.VisualStudio.Services.Links.Getstarted", repo)
        + prop("Microsoft.VisualStudio.Services.Links.Support", repo + "/issues")
        + "    </Properties>\n"
        "    <License>extension/LICENSE.txt</License>\n"
        "  </Metadata>\n"
        '  <Installation>\n    <InstallationTarget Id="Microsoft.VisualStudio.Code"/>\n  </Installation>\n'
        "  <Dependencies/>\n"
        "  <Assets>\n"
        '    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />\n'
        '    <Asset Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/README.md" Addressable="true" />\n'
        '    <Asset Type="Microsoft.VisualStudio.Services.Content.License" Path="extension/LICENSE.txt" Addressable="true" />\n'
        "  </Assets>\n"
        "</PackageManifest>\n"
    )


def content_types_xml(names):
    extensions = {".vsixmanifest": CONTENT_TYPES[".vsixmanifest"]}
    for name in names:
        ext = os.path.splitext(name)[1].lower()
        if ext:
            extensions.setdefault(ext, CONTENT_TYPES.get(ext, "application/octet-stream"))
    entries = "".join(
        f'<Default Extension={quoteattr(ext)} ContentType={quoteattr(kind)}/>'
        for ext, kind in sorted(extensions.items())
    )
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        + entries
        + "</Types>\n"
    )


def main():
    if len(sys.argv) != 4:
        die("usage: vsix-pack.py <extension-dir> <version> <out.vsix>")
    root, version, out = sys.argv[1:]
    if not __import__("re").fullmatch(r"\d+\.\d+\.\d+", version):
        die(f"version '{version}' is not X.Y.Z (a VS Code extension version)")
    with open(os.path.join(root, "package.json"), encoding="utf-8") as handle:
        package = json.load(handle)
    package["version"] = version
    package.pop("private", None)
    for needed in ("name", "publisher", "displayName", "description", "engines", "main"):
        if needed not in package:
            die(f"package.json has no {needed}")
    for required in ("LICENSE.txt", "README.md", package["main"].removeprefix("./")):
        if not os.path.isfile(os.path.join(root, required)):
            die(f"{required} is missing from {root}")

    stamp = int(os.environ.get("SOURCE_DATE_EPOCH", "315532800"))
    date_time = time.gmtime(max(stamp, 315532800))[:6]

    members = {}
    for rel in files_of(root):
        with open(os.path.join(root, rel), "rb") as handle:
            data = handle.read()
        if rel == "package.json":
            data = (json.dumps(package, indent=2) + "\n").encode()
        members["extension/" + rel] = data
    manifest = manifest_xml(package).encode()
    types = content_types_xml(members).encode()

    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name, data in [("[Content_Types].xml", types), ("extension.vsixmanifest", manifest)] + sorted(members.items()):
            info = zipfile.ZipInfo(name, date_time)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            info.create_system = 3
            archive.writestr(info, data)


if __name__ == "__main__":
    main()
