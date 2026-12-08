"""Control one disposable, network-isolated SDK replica on the private rehearsal host."""

import hashlib
import subprocess
import sys
import urllib.request
from pathlib import Path

work = Path(__file__).resolve().parent
name = "silt-v43-lab-" + hashlib.sha256(str(work).encode()).hexdigest()[:10]


def docker(*args, **kw):
    return subprocess.run(["docker", *args], check=True, **kw)


if __name__ == "__main__":
    action = sys.argv[1]
    if action == "start":
        docker(
            "run",
            "--detach",
            "--rm",
            "--network",
            "none",
            "--cpus",
            "0.6",
            "--memory",
            "800m",
            "--memory-swap",
            "1050m",
            "--name",
            name,
            "--mount",
            f"type=bind,src={work},dst=/lab",
            "--entrypoint",
            "/lab/usr/bin/qemu-aarch64-static",
            "debian:bookworm-slim",
            "-L",
            "/lab/guest",
            "/lab/sdk",
            "--base-path",
            "/lab/node",
            "--chain",
            "/lab/raw.json",
            "--database",
            "paritydb",
            "--state-pruning",
            "archive",
            "--blocks-pruning",
            "archive",
            "--no-mdns",
            "--no-telemetry",
            "--no-prometheus",
            "--private-scp-anchor",
            "/lab/anchor.json",
            "--rpc-port",
            "9944",
            "--port",
            "30333",
        )
    elif action == "stop":
        docker("stop", "-t", "20", name)
    elif action == "logs":
        docker("logs", "--tail", "30", name)
    elif action == "rpc":
        pid = docker(
            "inspect",
            "--format",
            "{{.State.Pid}}",
            name,
            capture_output=True,
            text=True,
        ).stdout.strip()
        # Enter only the network namespace. The RPC is unreachable from public interfaces.
        subprocess.run(
            ["nsenter", "-t", pid, "-n", sys.executable, __file__, "request"],
            check=True,
        )
    elif action == "request":
        raw = sys.stdin.buffer.read()
        req = urllib.request.Request(
            "http://127.0.0.1:9944", raw, {"Content-Type": "application/json"}
        )
        sys.stdout.buffer.write(urllib.request.urlopen(req, timeout=100).read())
    else:
        raise ValueError("unknown operation")
