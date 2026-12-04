"""Check or upload the exact Silt CLI wheel from the last index-install rehearsal."""
import argparse
import getpass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from tempfile import mkdtemp, TemporaryDirectory
import time
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import urlopen


HERE = Path(__file__).resolve().parent
WHEELS = HERE.parents[1] / "dist" / "siltcli"
RECEIPT = HERE / "verified-index-install.json"


def check_download(name, version, digest, size):
    url = f"https://test.pypi.org/pypi/project-silt-cli/{version}/json"
    deadline = time.monotonic() + 120
    while True:
        assets = []
        try:
            with urlopen(url, timeout=10) as response:
                assets = json.load(response)["urls"]
        except HTTPError as exc:
            if exc.code != 404:
                raise
        asset = next((f for f in assets if f["filename"] == name), None)
        if asset is not None:
            break
        if time.monotonic() >= deadline:
            raise RuntimeError("The wheel has not appeared on TestPyPI yet. Retry with --check-published.")
        time.sleep(3)
    if asset["digests"]["sha256"] != digest or asset["size"] != size:
        raise ValueError("TestPyPI advertises different bytes for the tested wheel.")
    location = urlsplit(asset["url"])
    if location.scheme != "https" or location.hostname != "test-files.pythonhosted.org":
        raise ValueError("Unexpected TestPyPI file URL.")
    with urlopen(asset["url"], timeout=30) as response:
        downloaded = response.read(size + 1)
    if len(downloaded) != size or hashlib.sha256(downloaded).hexdigest() != digest:
        raise ValueError("The wheel downloaded from TestPyPI differs from the tested artifact.")
    print("Downloaded the public TestPyPI wheel and verified its SHA-256.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--upload", action="store_true", help="publish after a hidden token prompt, then check the public download")
    action.add_argument("--check-published", action="store_true", help="verify the public TestPyPI wheel without a token")
    parser.add_argument("--verify-localnet", action="store_true", help="then install the public release and query a fresh Docker localnet")
    args = parser.parse_args()
    if args.verify_localnet and not (args.upload or args.check_published):
        parser.error("--verify-localnet requires --upload or --check-published")
    uv = shutil.which("uv")
    if not uv and not args.check_published:
        parser.exit(1, "Install uv, then rerun this command.\n")
    if not RECEIPT.is_file():
        parser.exit(1, "Finish the index-install rehearsal and save its record before publishing.\n")
    receipt = json.loads(RECEIPT.read_text())
    name = receipt["wheel"]
    if not re.fullmatch(r"project_silt_cli-[a-zA-Z0-9.]+-py3-none-macosx_[0-9]+_0_arm64\.whl", name):
        parser.exit(1, "Unexpected distribution filename in the installation record.\n")
    path = WHEELS / name
    if not path.is_file():
        parser.exit(1, f"Place the reviewed release wheel in dist/siltcli/{name}.\n")
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if digest != receipt["sha256"]:
        parser.exit(1, "Wheel differs from the tested artifact. Repeat the installation rehearsal.\n")
    print(f"{name}\nSHA-256 {digest}\nDestination https://test.pypi.org", flush=True)
    version = name.split("-")[1]
    if not args.check_published:
        if not args.upload:
            print("Dry run. Checking the candidate against TestPyPI.", flush=True)
        result = publish(uv, name, data, args.upload, parser)
        if result or not args.upload:
            if not result:
                print("Dry run passed. The wheel remains local.")
            return result
    check_download(name, version, digest, len(data))
    retry = "python3 packages/silt-cli/publish_testpypi.py --check-published --verify-localnet"
    if args.verify_localnet:
        runs = HERE.parents[1] / ".runs" / "silt-cli-testpypi"
        runs.mkdir(parents=True, exist_ok=True)
        output = Path(mkdtemp(prefix="install-", dir=runs)) / "public-install.json"
        # Wallet and node verification use a new environment with no publisher token.
        settings = ("HOME", "PATH", "TMPDIR", "LANG", "DOCKER_HOST", "DOCKER_CONTEXT",
                    "DOCKER_CONFIG", "DOCKER_TLS_VERIFY", "DOCKER_CERT_PATH")
        env = {key: os.environ[key] for key in settings if key in os.environ}
        result = subprocess.call([sys.executable, HERE / "verify_localnet_install.py", "--test-pypi",
                                  "--receipt", RECEIPT, "--output", output], env=env)
        if result:
            print(f"The public wheel passed its digest check. To retry the localnet check, run:\n{retry}", file=sys.stderr)
            return result
        print(f"Public installation and localnet verified. Record: {output}")
    else:
        print(f"With Docker running, verify the public installation against a disposable localnet:\n{retry}")
    return 0


def publish(uv, name, data, upload, parser):
    with TemporaryDirectory(prefix="silt-testpypi-") as tmp:
        wheel = Path(tmp) / name
        wheel.write_bytes(data)
        # Give the publisher only the checked bytes and credentials for this test index.
        env = {"PATH": os.defpath, "HOME": tmp}
        cmd = [uv, "publish", "--no-config", "--no-cache", "--trusted-publishing", "never",
               "--keyring-provider", "disabled", "--publish-url", "https://test.pypi.org/legacy/",
               "--check-url", "https://test.pypi.org/simple/"]
        if upload:
            if not sys.stdin.isatty():
                parser.exit(1, "Start this command in your terminal to enter your TestPyPI token privately.\n")
            token = getpass.getpass("TestPyPI API token (hidden): ")
            if not token.startswith("pypi-"):
                parser.exit(1, "Enter the full TestPyPI token, including its pypi- prefix.\n")
            env["UV_PUBLISH_TOKEN"] = token
        else:
            cmd.append("--dry-run")
        return subprocess.call([*cmd, wheel], env=env, cwd=tmp)


if __name__ == "__main__":
    raise SystemExit(main())
