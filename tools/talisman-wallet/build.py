#!/usr/bin/env python3
"""Build the local Silt wallet profile from pinned Talisman extension sources."""
# SPDX-License-Identifier: GPL-3.0-or-later
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SILT = ROOT / "tools/browser-extension"
PIN = json.loads((HERE / "upstream.lock.json").read_text())
ENTRY = "apps/extension/entrypoints"
CATALOG = "apps/extension/src/core/domains/accounts/helpers.catalog.ts"
SHORTEN = "apps/extension/src/ui/util/shortenAddress.ts"
MARKER = "silt-talisman-build.json"
STAMP = "// Derived from Talisman v3.7.1, GPL-3.0-or-later. Silt adaptations 2026-12-01.\n"
HOSTS = ["http://127.0.0.1/*", "http://localhost/*"]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_pin(upstream):
    for name, expected in PIN["files"].items():
        if digest(upstream / name) != expected:
            raise ValueError(f"Pinned upstream source differs: {name}")


def once(text, original, new):
    if text.count(original) != 1:
        raise ValueError(f"Expected exactly one build integration point: {original[:70]}")
    return text.replace(original, new)


def write_entry(out, upstream, view, silt_html):
    html = (upstream / ENTRY / view / "index.html").read_text()
    _, _, silt_body = silt_html.partition("</head><body>")
    if not silt_body or silt_body.count("</body>") != 1:
        raise ValueError("Unrecognized Silt wallet document")
    silt_body = silt_body.split("</body>", 1)[0]
    silt_body = once(silt_body, '<div class="balance-detail">',
                     '<div id="fork-send"></div>\n      <div class="balance-detail">')
    html = once(html, "/favicon.svg", "icons/32.png")
    html = once(html, "/logo192.png", "icons/128.png")
    html = once(html, "Traverse the Paraverse with Talisman", "Silt accounts, staking and subnet markets")
    html = once(html, "<title>Talisman</title>", "<title>Silt Wallet</title>")
    # Local styles replace upstream's inline loading CSS for our strict extension CSP.
    styles = re.findall(r'<link rel="stylesheet" href="([a-z-]+\.css)">', silt_html)
    if not styles or "workspace.css" not in styles:
        raise ValueError("Missing Silt stylesheet list")
    links = '\n    '.join(f'<link rel="stylesheet" href="{name}">' for name in [*styles, "talisman-shell.css"])
    html, count = re.subn(r"<style>.*?</style>", links, html, flags=re.S)
    if count != 1:
        raise ValueError("Missing upstream entry styles")
    html = once(html, '<div id="root"></div>', silt_body)
    html = once(html, '<script type="module" src="./main.tsx"></script>',
                '<script type="module" src="popup.js"></script>\n    <script type="module" src="talisman-shell.js"></script>')
    (out / f"{view}.html").write_text(html)


def build_typescript(upstream, out):
    src = (upstream / CATALOG).read_text()
    before = ('import { DEBUG } from "@common/constants"\n'
              'import { isAddressEqual, normalizeAddress } from "@talismn/crypto"\n'
              'import { v4 as uuidV4 } from "uuid"')
    catalog = once(src, before, 'import { DEBUG, isAddressEqual, normalizeAddress, uuidV4 } from "./catalog-platform.js"')
    strip = ('import {stripTypeScriptTypes} from "node:module";'
             'import {readFileSync} from "node:fs";'
             'process.stdout.write(stripTypeScriptTypes(readFileSync(0,"utf8"),{mode:"strip"}));')
    for name, source in [("account-catalog.js", catalog), ("shorten-address.js", (upstream / SHORTEN).read_text())]:
        result = subprocess.run(["node", "--disable-warning=ExperimentalWarning", "--input-type=module", "-e", strip],
                                check=True, text=True, input=source, capture_output=True)
        (out / name).write_text(STAMP + result.stdout)
    shutil.copyfile(HERE / "catalog-platform.js", out / "catalog-platform.js")


def build(upstream, out):
    check_pin(upstream)
    # Wallet code ships without the upstream WXT worker, page injection or external services.
    manifest = json.loads((SILT / "manifest.json").read_text())
    manifest.update(name="Silt Wallet (Local Preview)", version="0.2.0", version_name="0.2.0 · ML-DSA-65 · Silt v32")
    manifest["action"]["default_title"] = "Silt Wallet (Local Preview)"
    if (manifest["permissions"] != ["storage"] or manifest["host_permissions"] != HOSTS
            or manifest["optional_host_permissions"] != ["https://*/*"]
            or set(manifest) - {"manifest_version", "name", "description", "version", "version_name", "action", "icons",
                                "permissions", "host_permissions", "optional_host_permissions", "content_security_policy"}):
        raise ValueError("Review manifest or permission changes before building")
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
    assets = [*SILT.glob("*.js"), *SILT.glob("*.css"), SILT / "wallet-crypto.wasm", SILT / "THIRD-PARTY-LICENSES.txt"]
    for src in assets:
        if src.name != "popup.js":
            shutil.copyfile(src, out / src.name)
    shutil.copytree(SILT / "icons", out / "icons")
    ui = HERE / "ui"
    for src in sorted(ui.iterdir()):
        if src.suffix in {".css", ".js", ".txt"}:
            if (out / src.name).exists():
                raise ValueError(f"Fork UI collides with shared module: {src.name}")
            shutil.copyfile(src, out / src.name)
    for expected in ("talisman-shell.js", "talisman-shell.css", "send-ui.js", "send-rpc.js"):
        if not (out / expected).is_file():
            raise ValueError(f"Missing wallet module: {expected}")
    program = (SILT / "popup.js").read_text()
    program = once(program, 'params.get("display") === "full"',
                   'location.pathname.endsWith("/dashboard.html") || params.get("display") === "full"')
    program = once(program, 'chrome.runtime.getURL("popup.html")', 'chrome.runtime.getURL("dashboard.html")')
    program = once(program, "function renderProfile() {", 'function renderProfile() {\n  document.dispatchEvent(new Event("silt-fork-accounts"));')
    program += "\n" + (ui / "public-accounts.inc").read_text()
    (out / "popup.js").write_text(program)
    for view in ("popup", "dashboard"):
        write_entry(out, upstream, view, (SILT / "popup.html").read_text())
    build_typescript(upstream, out)
    subprocess.run(["node", str(HERE / "react/build.mjs"), str(upstream.resolve()), str(out.resolve())], check=True)
    for source, name in [(upstream / "apps/extension/LICENSE", "LICENSE"), (ROOT / "LICENSE", "Apache-2.0.txt"),
                         (HERE / "NOTICE", "NOTICE"), (ROOT / "NOTICE", "Silt-NOTICE.txt")]:
        shutil.copyfile(source, out / name)
    paths = sorted(p for p in out.rglob("*") if p.is_file())
    info = {"name": "silt-talisman-wallet", "upstream": PIN["commit"],
            "files": {p.relative_to(out).as_posix(): digest(p) for p in paths}}
    (out / MARKER).write_text(json.dumps(info, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--upstream", type=Path, default=HERE / "upstream", help="verified upstream release directory")
    parser.add_argument("--output", type=Path, default=ROOT / "dist/silt-talisman-wallet")
    args = parser.parse_args()
    output = args.output.absolute()
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".silt-wallet-", dir=output.parent) as tmp:
        stage = Path(tmp) / "next"
        stage.mkdir()
        build(args.upstream, stage)
        previous = Path(tmp) / "previous"
        if output.is_symlink() or (output.exists() and not (output / MARKER).is_file()):
            raise ValueError("Choose a new directory or an existing Silt fork build output")
        if output.exists():
            old = json.loads((output / MARKER).read_text())
            actual = {p.relative_to(output).as_posix(): digest(p) for p in output.rglob("*") if p.is_file() and p != output / MARKER}
            if old.get("name") != "silt-talisman-wallet" or old.get("files") != actual:
                raise ValueError("Existing build contains other or modified files; choose a new --output")
            os.rename(output, previous)
        try:
            os.rename(stage, output)
        except BaseException:
            if previous.exists():
                os.rename(previous, output)
            raise
    print(output)


if __name__ == "__main__":
    main()
