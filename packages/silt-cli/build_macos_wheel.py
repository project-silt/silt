"""Assemble the standalone macOS CLI from a reviewed checkout and its native helpers."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from native_notices import build_native_notices

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PROJECT = "project_silt_cli"
NATIVE = ("silt-wallet", "silt-custody")
CLIENT_FILES = (
    "sdk_custody.py", "sdk_market_custody.py", "sdk_wallet.py", "silt_bittensor_wallet.py",
    "silt_childkeys.py", "silt_cli_status.py", "silt_market_pages.py", "silt_nominations.py",
    "silt_rewards.py", "silt_subnet.py", "silt_subtensor.py", "silt_timed_grades.py",
    "silt_weight_commits.py", "siltcli",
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
    major, *rest = map(int, match[1].split("."))
    # macOS 11+ wheel tags admit all minor versions of the named major.
    return max(11, major + int(any(rest)))


def build(native, output, version, rust_library_notices=None):
    if not re.fullmatch(r"(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}(?:rc[1-9]\d*)?", version):
        raise ValueError("expected a three-part release version, optionally followed by rcN")
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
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
            floors.append(platform_floor(dest))
        tag = f"py3-none-macosx_{max(floors)}_0_arm64"
        (info / "WHEEL").write_text(f"Wheel-Version: 1.0\nGenerator: Silt CLI packaging\nRoot-Is-Purelib: false\nTag: {tag}\n")
        (info / "METADATA").write_text(
            f"Metadata-Version: 2.1\nName: project-silt-cli\nVersion: {version}\n"
            "Summary: Silt command-line wallet and network client\nRequires-Python: >=3.9\n"
            "License: Apache-2.0 (Silt code); bundled third-party notices included\n"
            "Project-URL: Source, https://github.com/project-silt/silt\n"
            "Project-URL: Documentation, https://project-silt.github.io/docs/\n"
            "Description-Content-Type: text/markdown\n\n"
            "# Silt CLI\n\n"
            "Create an encrypted Silt wallet and connect to a Silt node to check balances, "
            "staking and chain status. This release supports Python 3.9 or later on Apple Silicon Macs. "
            "Run `siltcli --help` after installation. "
            "[Silt documentation](https://project-silt.github.io/docs/)\n"
        )
        (info / "entry_points.txt").write_text("[console_scripts]\nsiltcli = project_silt_cli:main\n")
        for name in ("LICENSE", "NOTICE"):
            shutil.copyfile(ROOT / name, info / name)
        build_native_notices(ROOT, info / "third-party", rust_library_notices)
        env = {**os.environ, "SOURCE_DATE_EPOCH": os.environ.get("SOURCE_DATE_EPOCH", "315532800")}
        subprocess.run([sys.executable, "-m", "wheel", "pack", "-d", output.resolve(), tree], check=True, env=env)
        return output / f"{PROJECT}-{version}-{tag}.whl"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-bin-dir", required=True, type=Path, help="matching release silt-wallet and silt-custody")
    parser.add_argument("--version", required=True)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--rust-library-notices", type=Path,
                        help="COPYRIGHT-library.html from the matching rustc, if absent from its sysroot")
    args = parser.parse_args()
    print(build(args.native_bin_dir, args.output, args.version, args.rust_library_notices))
