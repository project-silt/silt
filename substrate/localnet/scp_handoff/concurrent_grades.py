"""Replay the Silt workloads that overlapped the original private v42 grading incident."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time


# Launch offsets in seconds from the two original simultaneous CLI alias suites.
SCHEDULE = (
    (0, "grading", ["--cli-aliases", "--cli-partials", "all"]),
    (0, "settings", ["--cli-aliases"]),
    (103, "market", ["--cli-partials", "market-routes"]),
    (151, "operator", ["--cli-partials", "operator-routes"]),
    (337, "child", ["--cli-aliases", "--cli-partials", "child-controls"]),
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="new owner-only directory for databases and logs")
    parser.add_argument("--build", type=Path, required=True, help="private v42 build and operator-tools parent")
    parser.add_argument("--cli-wallet", type=Path, required=True)
    parser.add_argument("--cli-parity-tools", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    directory = args.directory.resolve()
    build = args.build.resolve()
    wasm = build / "build/successor.wasm"
    incident = Path(__file__).resolve().parents[1] / "parity_catalog/silt42-grade-stall.json"
    if hashlib.sha256(wasm.read_bytes()).hexdigest() != json.loads(incident.read_bytes())["wasmSha256"]:
        parser.error("the supplied runtime differs from the private v42 incident build")
    for tool in (args.cli_wallet, args.cli_parity_tools / "silt-pq-origin", args.cli_parity_tools / "silt-pq-rpc",
                 build / "build/silt-sdk-node", build / "operator-tools/signer-host", build / "operator-tools/signer-linux"):
        if not tool.is_file() or not os.access(tool, os.X_OK):
            parser.error(f"missing executable {tool}")
    directory.mkdir(mode=0o700)
    base = [sys.executable, "-u", str(Path(__file__).with_name("native_handoff.py").resolve()),
            "--autonomous", "--independent-clients", "--bin", str(build / "build"),
            "--wasm", str(wasm),
            "--signer", str(build / "operator-tools/signer-host"),
            "--mesh-binary", str(build / "operator-tools/signer-linux"),
            "--cli-wallet", str(args.cli_wallet.resolve()),
            "--cli-parity-tools", str(args.cli_parity_tools.resolve())]
    jobs = {}
    records = {}
    started = time.monotonic()

    def checkpoint():
        path = directory / "schedule.tmp"
        path.write_text(json.dumps(records, indent=2) + "\n")
        path.replace(directory / "schedule.json")

    pending = iter(SCHEDULE)
    upcoming = next(pending, None)
    while upcoming or jobs:
        while upcoming and time.monotonic() - started >= upcoming[0]:
            offset, name, flags = upcoming
            command = [*base, *flags, "--keep-work", str(directory / (name + "-work")),
                       "--output", str(directory / (name + "-report"))]
            with (directory / (name + ".log")).open("xb") as stream:
                jobs[name] = subprocess.Popen(command, stdout=stream, stderr=subprocess.STDOUT)
            records[name] = dict(startNs=time.time_ns(), pid=jobs[name].pid, offset=offset, flags=flags)
            checkpoint()
            upcoming = next(pending, None)
        for name, job in list(jobs.items()):
            if job.poll() is not None:
                records[name].update(exit=job.returncode, endNs=time.time_ns())
                del jobs[name]
                checkpoint()
        if upcoming or jobs:
            time.sleep(0.25)
    return int(any(row["exit"] for row in records.values()))


if __name__ == "__main__":
    sys.exit(main())
