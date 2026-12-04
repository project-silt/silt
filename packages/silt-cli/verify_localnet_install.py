"""Install siltcli by name and read a fresh Docker localnet from an isolated customer environment."""
import argparse
from contextlib import contextmanager, nullcontext
import functools
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import zipfile

from verify_install import verify

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "substrate/localnet"), str(ROOT / "substrate/clients")]
from sdk_funded_localnet import launch_funded_localnet

TEST_PYPI = "https://test.pypi.org/simple/"


def wheel_version(name):
    filename = re.fullmatch(r"project_silt_cli-([A-Za-z0-9.+!]+)-[\w.]+-[\w.]+-[\w.]+\.whl", name)
    if not filename:
        raise ValueError("expected a project_silt_cli wheel filename")
    return filename[1]


def operator_wallet(home, wheel, version, digest):
    directory = home / "operator"
    directory.mkdir(mode=0o700)
    if wheel is None:
        requirement = directory / "release.txt"
        requirement.write_text(f"project-silt-cli=={version} --hash=sha256:{digest}\n")
        subprocess.run([sys.executable, "-I", "-m", "pip", "--isolated", "--disable-pip-version-check", "download",
                        "--no-cache-dir", "--no-deps", "--only-binary=:all:", "--index-url", TEST_PYPI,
                        "--require-hashes", "-r", requirement, "--dest", directory],
                       cwd=directory, check=True,
                       env={"HOME": str(directory), "PATH": "/usr/bin:/bin", "PIP_CONFIG_FILE": os.devnull})
        fetched = list(directory.glob("*.whl"))
        if len(fetched) != 1 or wheel_version(fetched[0].name) != version:
            raise ValueError("operator bootstrap requires exactly one wheel for the pinned release")
        wheel = fetched[0]
    if hashlib.sha256(wheel.read_bytes()).hexdigest() != digest:
        raise ValueError("operator wheel digest differs from the expected release")
    with zipfile.ZipFile(wheel) as archive:
        for name in ("silt-wallet", "silt-custody"):
            binary = directory / name
            binary.write_bytes(archive.read(f"project_silt_cli/bin/{name}"))
            binary.chmod(0o700)
    return directory / "silt-wallet"


@contextmanager
def temporary_index(directory, wheel, sha256):
    files = directory / "packages"
    files.mkdir(parents=True)
    shutil.copyfile(wheel, files / wheel.name)
    project = directory / "simple/project-silt-cli"
    project.mkdir(parents=True)
    path = f"/packages/{wheel.name}"
    (project / "index.html").write_text(f'<a href="{path}#sha256={sha256}">{wheel.name}</a>\n')
    requested = []

    class Handler(SimpleHTTPRequestHandler):
        def do_GET(self):
            requested.append(self.path)
            super().do_GET()

    with ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=directory)) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/simple/", requested
        finally:
            server.shutdown()
            thread.join()
    if "/simple/project-silt-cli/" not in requested or path not in requested:
        raise ValueError("the clean installer did not fetch both the project listing and the expected wheel")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--wheel", type=Path, help="serve this candidate on a disposable loopback package index")
    source.add_argument("--test-pypi", action="store_true", help="install from the public TestPyPI index")
    parser.add_argument("--receipt", type=Path, help="read the vetted wheel's name and SHA-256 from a prior receipt")
    parser.add_argument("--version", help="exact version to request from TestPyPI")
    parser.add_argument("--sha256", help="expected release wheel digest")
    parser.add_argument("--wallet-bin", type=Path, help="operator wallet override; defaults to helpers in the pinned wheel")
    parser.add_argument("--image", default="silt-sdk:aligned-slots-v33-r3", help="operator's local Docker image")
    parser.add_argument("--output", type=Path, required=True, help="new JSON verification record")
    args = parser.parse_args()
    if args.output.exists():
        parser.error("choose a new output path")
    if args.wheel:
        if args.receipt or args.version or args.sha256:
            parser.error("--wheel supplies the version and digest for the local rehearsal")
        filename = args.wheel.name
        version, digest = wheel_version(filename), hashlib.sha256(args.wheel.read_bytes()).hexdigest()
    elif args.receipt:
        if args.version or args.sha256:
            parser.error("use either --receipt or explicit --version and --sha256")
        receipt = json.loads(args.receipt.read_text())
        filename = receipt["wheel"]
        version, digest = wheel_version(filename), receipt["sha256"]
    else:
        if not args.version or not args.sha256:
            parser.error("TestPyPI needs either --receipt or both --version and --sha256")
        filename, version, digest = None, args.version, args.sha256
    if not re.fullmatch(r"[A-Za-z0-9.+!]+", version) or not re.fullmatch(r"[a-f0-9]{64}", digest):
        parser.error("invalid release version or SHA-256")
    if args.wallet_bin and not args.wallet_bin.is_file():
        parser.error("the localnet operator's native wallet binary is missing")

    with tempfile.TemporaryDirectory(prefix="silt-index-localnet-") as temp:
        home = Path(temp)
        wallet = args.wallet_bin.resolve() if args.wallet_bin else operator_wallet(home, args.wheel, version, digest)
        index = (temporary_index(home / "index", args.wheel, digest) if args.wheel
                 else nullcontext((TEST_PYPI, [])))
        with index as (url, requested), launch_funded_localnet(
            home / "network", args.image, wallet, expected_version=33,
        ) as (chain, _, meta):
            report = verify(None, chain.endpoint, chain.genesis, index_url=url, version=version, sha256=digest)
            if (report["network"]["phase"] != "PoS" or report["network"]["seats"] != 4
                    or report["network"]["finalized"]["height"] < meta["launch"]["firstStakingHeight"]):
                raise ValueError("installed client did not verify the elected network after the handoff")
            report.update(installSource="Disposable loopback simple index" if args.wheel else "TestPyPI",
                          nodeImage=meta["image"], freshUserEnvironment=True)
            if filename:
                report["wheel"] = filename
            if args.wheel:
                report["httpPaths"] = list(requested)
    with args.output.open("x") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    print(f'Verified {report["requirement"]} from {report["installSource"]} at finalized block '
          f'{report["network"]["finalized"]["height"]}.')


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"Localnet install check failed: {error}")
