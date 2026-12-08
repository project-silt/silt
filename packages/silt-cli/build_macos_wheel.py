"""Assemble the standalone CLI wheel (macOS Apple Silicon, Linux x86-64 or ARM64) from a reviewed checkout and its native helpers."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile
from native_notices import build_native_notices

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / "packages/silt-testnet"))
from check_public_sources import Review

PROJECT = "project_silt_cli"
NATIVE = ("silt-wallet", "silt-custody", "silt-pq-rpc")
CLIENT_FILES = (
    "sdk_custody.py", "sdk_market_custody.py", "sdk_wallet.py", "silt_axon.py", "silt_bittensor_wallet.py",
    "silt_childkeys.py", "silt_cli_guide.py", "silt_cli_status.py", "silt_market_pages.py", "silt_nominations.py",
    "silt_rewards.py", "silt_subnet.py", "silt_subtensor.py", "silt_timed_grades.py",
    "silt_weight_commits.py", "silt_weights_cli.py", "silt_work.py", "siltcli",
)


def platform_floor(path):
    architecture = subprocess.check_output(["lipo", "-archs", path], text=True).strip()
    if architecture != "arm64":
        raise ValueError(f"{path.name} must be a single Apple Silicon executable")
    header = subprocess.check_output(["otool", "-hv", path], text=True)
    if "EXECUTE" not in header.split():
        raise ValueError(f"{path.name} is not an executable")
    commands = subprocess.check_output(["otool", "-l", path], text=True)
    match = re.search(r"cmd LC_BUILD_VERSION\s+cmdsize \d+\s+platform (?:1|macos)\s+minos ([\d.]+)",
                      commands, re.IGNORECASE)
    if not match:
        raise ValueError(f"{path.name} lacks a macOS deployment target")
    linked = subprocess.check_output(["otool", "-L", path], text=True).splitlines()[1:]
    if not linked or any(not line.lstrip().startswith(("/usr/lib/", "/System/Library/Frameworks/")) for line in linked):
        raise ValueError(f"{path.name} links outside the macOS system libraries")
    # Apple debug maps can retain private build-volume or temporary paths even when Rust remaps source names.
    symbols = subprocess.check_output(["nm", "-ap", path])
    if re.search(rb"\s(?:OSO|SO) /", symbols):
        raise ValueError(f"{path.name} contains an absolute debug-map path. Strip the release copy before signing it.")
    major, *rest = map(int, match[1].split("."))
    # macOS 11+ wheel tags admit all minor versions of the named major.
    return max(11, major + int(any(rest)))


# Linux helpers are built in the pinned rust:1.100.0-bookworm image (glibc 2.36) or statically by Go.
LINUX = {"linux-amd64": (62, "x86_64"), "linux-arm64": (183, "aarch64")}
TARGETS = {"macos-arm64": "aarch64-apple-darwin", "linux-amd64": "x86_64-unknown-linux-gnu",
           "linux-arm64": "aarch64-unknown-linux-gnu"}
LINUX_GLIBC = "2_36"


def linux_check(path, platform):
    """A 64-bit little-endian ELF executable for the named machine, without build-machine paths."""
    head = path.read_bytes()[:20]
    machine, _ = LINUX[platform]
    if head[:4] != b"\x7fELF" or head[4] != 2 or head[5] != 1:
        raise ValueError(f"{path.name} is not a 64-bit little-endian ELF executable")
    if int.from_bytes(head[16:18], "little") not in (2, 3) or int.from_bytes(head[18:20], "little") != machine:
        raise ValueError(f"{path.name} is not a {platform} executable")


def publish_checked_wheel(archive, output):
    review = Review()
    review.distribution(archive)
    if review.findings:
        categories = sorted({issue["category"] for issue in review.findings})
        raise ValueError("Wheel privacy check failed: " + ", ".join(categories))

    # Release builders can receive helpers made by a different user or on another host.
    home_path = re.compile(rb"(?:/(?:Users|home)/|[a-z]:[\\/]Users[\\/])[^\\/\x00-\x1f]{1,255}[\\/]", re.I)
    with ZipFile(archive) as contents:
        for name in NATIVE:
            if home_path.search(contents.read(f"{PROJECT}/bin/{name}")):
                raise ValueError(f"{name} contains a home-directory path. Rebuild it with source path remapping.")
    destination = output / archive.name
    os.replace(archive, destination)
    return destination


def build(native, output, version, rust_library_notices=None, platform="macos-arm64"):
    if not re.fullmatch(r"(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}(?:rc[1-9]\d*)?", version):
        raise ValueError("expected a three-part release version, optionally followed by rcN")
    if platform != "macos-arm64" and platform not in LINUX:
        raise ValueError("platform must be macos-arm64, linux-amd64 or linux-arm64")
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.resolve()) as tmp:
        tree = Path(tmp) / "wheel"
        package = tree / PROJECT
        client = package / "client"
        binaries = package / "bin"
        info = tree / f"{PROJECT}-{version}.dist-info"
        for directory in (client, binaries, info):
            directory.mkdir(parents=True)
        shutil.copyfile(HERE / "launcher.py", package / "__init__.py")
        for name in CLIENT_FILES:
            shutil.copyfile(ROOT / "substrate" / "clients" / name, client / name)
        floors = []
        for name in NATIVE:
            dest = binaries / name
            shutil.copyfile(native / name, dest)
            dest.chmod(0o755)
            if platform == "macos-arm64":
                floors.append(platform_floor(dest))
            else:
                linux_check(dest, platform)
        for license_name in ("GO-LICENSE.txt", "WEBSOCKET-LICENSE.txt"):
            shutil.copyfile(ROOT / "tools/silt-wallet/apps/extension/public/silt-pq" / license_name, info / license_name)
        if platform == "macos-arm64":
            tag, system = f"py3-none-macosx_{max(floors)}_0_arm64", "Apple Silicon Macs"
        else:
            tag = f"py3-none-manylinux_{LINUX_GLIBC}_{LINUX[platform][1]}"
            system = "Linux " + ("x86-64" if platform == "linux-amd64" else "ARM64") + " (glibc 2.36 or later)"
        (info / "WHEEL").write_text(f"Wheel-Version: 1.0\nGenerator: Silt CLI packaging\nRoot-Is-Purelib: false\nTag: {tag}\n")
        (info / "METADATA").write_text(
            f"Metadata-Version: 2.1\nName: project-silt-cli\nVersion: {version}\n"
            "Summary: Silt command-line wallet and network client\nRequires-Python: >=3.9\n"
            "License: Apache-2.0 (Silt code); bundled third-party notices included\n"
            "Project-URL: Source, https://github.com/project-silt/silt\n"
            "Project-URL: Documentation, https://siltnetwork.org/docs/\n"
            "Description-Content-Type: text/markdown\n\n"
            "# Silt CLI\n\n"
            "Create an encrypted Silt wallet and connect to a Silt node to check balances, "
            f"staking and chain status. This release supports Python 3.9 or later on {system}. "
            "Run `siltcli --help` after installation. "
            "[Silt documentation](https://siltnetwork.org/docs/)\n"
        )
        (info / "entry_points.txt").write_text("[console_scripts]\nsiltcli = project_silt_cli:main\n")
        for name in ("LICENSE", "NOTICE"):
            shutil.copyfile(ROOT / name, info / name)
        build_native_notices(ROOT, info / "third-party", rust_library_notices, TARGETS[platform])
        env = {**os.environ, "SOURCE_DATE_EPOCH": os.environ.get("SOURCE_DATE_EPOCH", "315532800")}
        subprocess.run([sys.executable, "-m", "wheel", "pack", "-d", tmp, tree], check=True, env=env)
        return publish_checked_wheel(Path(tmp) / f"{PROJECT}-{version}-{tag}.whl", output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-bin-dir", required=True, type=Path, help="matching release silt-wallet, silt-custody and silt-pq-rpc")
    parser.add_argument("--version", required=True)
    parser.add_argument("--platform", default="macos-arm64", choices=("macos-arm64", *LINUX))
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--rust-library-notices", type=Path,
                        help="COPYRIGHT-library.html from the matching rustc, if absent from its sysroot")
    args = parser.parse_args()
    print(build(args.native_bin_dir, args.output, args.version, args.rust_library_notices, args.platform))
