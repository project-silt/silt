"""Verify the inventoried Linux release. Signing is an explicit, local operation."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

PIN = "f0dc3f1501c613848a95a58f9f47e10e823f700362b638d9bd172ce37bac690f"
GENESIS = "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b"
FORMAT = "silt-scp-linux-release-v1"


def sha(path):
    with path.open("rb") as file:
        checksum = hashlib.sha256()
        while chunk := file.read(1 << 20):
            checksum.update(chunk)
        return checksum.hexdigest()


def inventory(root):
    result = []
    if root.is_symlink() or not root.is_dir():
        raise ValueError("expected a regular artifacts directory")
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            raise ValueError("unexpected symbolic link")
        if path.is_dir():
            continue
        if not path.is_file():
            raise ValueError("unexpected special file")
        result.append(dict(path=path.relative_to(root).as_posix(), bytes=path.stat().st_size,
                           sha256=sha(path), executable=bool(path.stat().st_mode & 0o111)))
    return result


def check(folder, expected, mode):
    public, manifest, signature = (folder / name for name in ("release-public.pem", "release.json", "release.sig"))
    if not re.fullmatch(r"[0-9a-f]{64}", expected):
        raise ValueError("expected a manifest SHA-256")
    openssl = "/opt/homebrew/bin/openssl"
    if not Path(openssl).is_file():
        openssl = shutil.which("openssl")
    if not openssl:
        raise ValueError("OpenSSL with ML-DSA-65 support is required")
    der = subprocess.check_output([openssl, "pkey", "-pubin", "-in", public, "-outform", "DER"])
    if hashlib.sha256(der).hexdigest() != PIN:
        raise ValueError("wrong release authority")
    exact = manifest.read_bytes()
    if hashlib.sha256(exact).hexdigest() != expected:
        raise ValueError("manifest fingerprint differs from the reviewed release")
    data = json.loads(exact)
    if (data.get("format") != FORMAT or data.get("genesis") != GENESIS or
            not data.get("files") or
            (mode != "verify-archive" and data["files"] != inventory(folder / "artifacts"))):
        raise ValueError("release inventory differs from the reviewed files")
    archive = folder / "operator.tar.gz"
    if (archive.is_symlink() or data.get("archive") !=
            {"path": archive.name, "bytes": archive.stat().st_size, "sha256": sha(archive)}):
        raise ValueError("operator archive differs from the reviewed release")
    if mode == "check":
        print("RELEASE FILES VERIFIED", expected)
        return
    with tempfile.TemporaryDirectory(dir=folder) as directory:
        message = Path(directory) / "reviewed.json"
        message.write_bytes(exact)
        def verify(proof):
            subprocess.run([openssl, "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
                            "-in", message, "-sigfile", proof], check=True)
        if mode == "sign" and not signature.exists():
            print("Signing the Linux SCP release with bridge 300,000 and first SCP block 400,001.",
                  "Enter the founding release key passphrase at the OpenSSL prompt.", sep="\n", flush=True)
            proof = Path(directory) / "release.sig"
            key = Path.home() / "Silt Release Keys/founding/release-private.pem"
            subprocess.run([openssl, "pkeyutl", "-sign", "-rawin", "-inkey", key,
                            "-in", message, "-out", proof], check=True)
            verify(proof)
            if manifest.read_bytes() != exact or inventory(folder / "artifacts") != data["files"]:
                raise ValueError("release changed during signing")
            os.link(proof, signature)
        verify(signature)
    print("SIGNATURE VERIFIED")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("check", "sign", "verify", "verify-archive"))
    parser.add_argument("sha256")
    parser.add_argument("--bundle", type=Path,
                        default=Path(__file__).resolve().parents[2] / "dist/Silt-SCP-v45-Linux")
    args = parser.parse_args()
    os.umask(0o077)
    try:
        check(args.bundle, args.sha256, args.mode)
    except (KeyError, ValueError, OSError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"Stopped: {exc}\n")
