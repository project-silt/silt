#!/usr/bin/env python3
"""Start the relay-side TLS routes on the Mac. Requires the previously tested transport image."""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
TRANSPORT = "sha256:ecff0ce60aaed4505a272e7c487d0eecfd025d3af9ae7b6f339ad9be915d2233"
LABEL = "org.project-silt.tls-launch"


def docker(*args, check=True):
    return subprocess.run(["docker", *args], text=True, capture_output=True, check=check)


def start(args):
    if not re.fullmatch(r"[a-z0-9][a-z0-9._-]{0,54}", args.prefix):
        raise ValueError("Invalid Docker name prefix")
    image = args.rpc_image if args.role in ("rpc-origin", "wallet-bridge") else TRANSPORT
    if not image or not re.fullmatch(r"sha256:[a-f0-9]{64}", image):
        raise ValueError("Supply the verified operator image ID with --rpc-image")
    docker("image", "inspect", image)
    role_names = {"ingress": "tls-ingress", "https": "tls-gateway", "peer": "peer-bridge",
                  "rpc-origin": "rpc-origin", "wallet-bridge": "wallet-bridge"}
    name = f"{args.prefix}-{role_names[args.role]}"
    template = HERE / "browser-carrier.cfg.in"
    if args.role == "ingress":
        if args.observer:
            raise ValueError("The ingress runs with Docker networking disabled")
        volumes = [("link", "/run/silt-link", False), ("acme-link", "/acme", True),
                   ("tls-socket", "/run/silt-tls", True)]
        files = [(HERE / "tls-ingress.cfg", "/ingress.cfg")]
        command = ["haproxy", "-db", "-f", "/ingress.cfg"]
    elif args.role == "https":
        volumes = [("tls-socket", "/run/silt-tls", False), ("tls", "/tls", True)]
        files = [(HERE / "tls-wallet-gateway.py", "/gateway.py"), (template, "/wallet-template")]
        command = ["python3", "-B", "/gateway.py"]
    elif args.role == "rpc-origin":
        if not args.observer:
            raise ValueError("The RPC origin requires --observer")
        volumes = [("tls-socket", "/run/silt-tls", False), ("rpc-identity", "/link", True)]
        files = []
        command = ["/usr/local/bin/silt-pq-origin", "-host", "rpc.siltnetwork.org"]
    elif args.role == "wallet-bridge":
        if args.observer or not re.fullmatch("[a-p]{32}", args.extension_id or ""):
            raise ValueError("The isolated record bridge requires --extension-id from the distributed wallet")
        volumes = [("tls-socket", "/run/silt-tls", False)]
        files = []
        command = ["/usr/local/bin/silt-pq-bridge", "-extension-id", args.extension_id]
    else:
        if not args.observer:
            raise ValueError("The native peer bridge requires --observer")
        volumes = [("link", "/run/silt-link", False)]
        volumes.append(("boot-identity", "/link", True))
        files = [(HERE / "tls-peer.cfg", "/peer-bridge.cfg")]
        command = ["haproxy", "-db", "-f", "/peer-bridge.cfg"]
    net = "none"
    if args.observer:
        observer = json.loads(docker("container", "inspect", args.observer).stdout)[0]
        if not observer["State"]["Running"] or observer["HostConfig"]["NetworkMode"] != "none":
            raise ValueError("The observer must be running in an isolated Docker network namespace")
        net = "container:" + observer["Id"]
    options = ["--network", net, "--restart", "unless-stopped", "--read-only",
               "--cap-drop", "ALL", "--security-opt", "no-new-privileges", "--pids-limit", "64",
               "--tmpfs", "/tmp:rw,noexec,nosuid,nodev,size=4m", "--log-opt", "max-size=2m", "--log-opt", "max-file=2"]
    for suffix, target, readonly in volumes:
        volume = f"{args.prefix}-{suffix}"
        # Inspect first. The Docker volume must be local and unredirected.
        if docker("volume", "inspect", volume, check=False).returncode:
            docker("volume", "create", volume)
        info = json.loads(docker("volume", "inspect", volume).stdout)[0]
        if info["Driver"] != "local" or info.get("Options"):
            raise ValueError(f"Unexpected Docker volume configuration for {volume}")
        options += ["--mount", f"type=volume,src={volume},dst={target}" + (",readonly" if readonly else "")]
    source = []
    for path, target in files:
        options += ["--mount", f"type=bind,src={path},dst={target},readonly"]
        source.append(hashlib.sha256(path.read_bytes()).hexdigest())
    fingerprint = hashlib.sha256(json.dumps([image, options, source, command]).encode()).hexdigest()
    found = docker("container", "inspect", name, check=False)
    if found.returncode == 0:
        info = json.loads(found.stdout)[0]
        if info["Config"]["Labels"].get(LABEL) != fingerprint:
            raise ValueError(f"{name} has a different configuration. Inspect it before replacing it.")
        docker("start", name)
    else:
        docker("run", "-d", "--pull", "never", "--name", name, "--label", f"{LABEL}={fingerprint}",
               *options, "--entrypoint", command[0], image, *command[1:])
    print(f"Started {name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=["ingress", "https", "peer", "rpc-origin", "wallet-bridge"])
    parser.add_argument("--rpc-image", help="verified operator image ID containing the native TLS programs")
    parser.add_argument("--extension-id", help="distributed wallet extension ID")
    parser.add_argument("--prefix", default="silt-mainnet", help="isolated asset names for rehearsals")
    parser.add_argument("--observer", help="share the specified isolated observer network namespace after launch")
    try:
        start(parser.parse_args())
    except subprocess.CalledProcessError as error:
        parser.exit(1, error.stderr or str(error))
    except (ValueError, OSError) as error:
        parser.exit(1, f"{error}\n")
