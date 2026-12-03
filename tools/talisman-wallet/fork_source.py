#!/usr/bin/env python3
"""Export a complete, pinned Talisman source tree with the Silt wallet build profile."""
# SPDX-License-Identifier: GPL-3.0-or-later
import argparse
import json
from pathlib import Path
import shutil
import tarfile
import tempfile

from build import HERE, PIN, ROOT, SILT, check_pin, digest


def copy_files(src, dest, files):
    for path in files:
        output = dest / path.relative_to(src)
        output.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, output)


def export(archive, output):
    if digest(archive) != PIN["archive_sha256"]:
        raise ValueError("Archive differs from the pinned Talisman commit")
    if output.exists() or output.is_symlink():
        raise ValueError("Choose a new output directory")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".silt-fork-source-", dir=output.parent) as tmp:
        with tarfile.open(archive, "r:gz") as upstream:
            prefix = "talisman-" + PIN["commit"]
            for file in upstream:
                name = Path(file.name)
                if not name.parts or name.parts[0] != prefix or ".." in name.parts or not (file.isfile() or file.isdir()):
                    raise ValueError("Unexpected entry in pinned archive")
                target = Path(tmp) / name
                if file.isdir():
                    target.mkdir(parents=True, exist_ok=True)
                else:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    with upstream.extractfile(file) as src, target.open("wb") as dest:
                        shutil.copyfileobj(src, dest)
                    target.chmod(file.mode & 0o755)
        tree = Path(tmp) / prefix
        check_pin(tree)
        profile = tree / "apps/extension/silt"
        project = profile / "tools/talisman-wallet"
        files = [
            *(HERE / name for name in ("build.py", "fork_source.py", "catalog-platform.js", "LICENSE", "NOTICE", "README.md", "upstream.lock.json")),
            *(p for p in (HERE / "ui").iterdir() if p.suffix in {".js", ".css", ".inc", ".txt"}),
            *(HERE / "react" / name for name in ("build.mjs", "rows.tsx", "package.json", "package-lock.json")),
        ]
        copy_files(HERE, project, files)
        copy_files(ROOT, profile, [ROOT / "LICENSE", ROOT / "NOTICE"])
        wallet_files = [*SILT.glob("*.js"), *SILT.glob("*.css"), SILT / "manifest.json", SILT / "popup.html",
                        SILT / "wallet-crypto.wasm", SILT / "THIRD-PARTY-LICENSES.txt", *sorted((SILT / "icons").glob("*"))]
        copy_files(ROOT, profile, wallet_files)
        rust = ROOT / "substrate/clients/browser-wallet-crypto"
        copy_files(ROOT, profile, [*rust.glob("Cargo.*"), rust / "build.sh", rust / "README.md", *rust.rglob("src/*.rs")])
        (profile / rust.relative_to(ROOT) / "build.sh").chmod(0o755)

        manifest = tree / "package.json"
        package = json.loads(manifest.read_text())
        package["scripts"]["build:silt"] = (
            "python3 apps/extension/silt/tools/talisman-wallet/build.py --upstream . --output dist/silt-talisman-wallet"
        )
        manifest.write_text(json.dumps(package, indent=2) + "\n")
        (tree / "SILT-WALLET.md").write_text(
            "# Silt wallet profile\n\n"
            "Built on Talisman v3.7.1. From this directory, install the four locked dashboard "
            "packages and build the Silt extension.\n\n"
            "```sh\nnpm ci --prefix apps/extension/silt/tools/talisman-wallet/react --ignore-scripts\n"
            "npm run build:silt\n```\n\n"
            "Load `dist/silt-talisman-wallet` as an unpacked Chromium extension. "
            "The wallet profile, pinned dependencies, and Rust signer sources are in "
            "`apps/extension/silt`. The Silt wallet build uses the original popup, dashboard "
            "and account sources in this checkout.\n"
        )
        tree.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="pinned GitHub codeload archive")
    parser.add_argument("output", type=Path, help="new destination for the complete fork source")
    args = parser.parse_args()
    export(args.archive, args.output)
