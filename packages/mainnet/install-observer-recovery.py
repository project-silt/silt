#!/usr/bin/env python3
"""Install the macOS user jobs that maintain the founding nodes' loopback connections."""
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys

MAC_OBSERVER = "silt-mainnet"
MINER = "silt-mainnet-miner"
OBSERVER_SERVICES = ["silt-mainnet-peer-bridge", "silt-mainnet-tls-gateway", "siltapp-history"]


def install_job(group, owner, dependents, docker):
    label = f"org.project-silt.{group}-network"
    support = Path.home() / "Library" / "Application Support" / "Silt" / f"{group}-network"
    agents = Path.home() / "Library" / "LaunchAgents"
    support.mkdir(parents=True, exist_ok=True)
    agents.mkdir(parents=True, exist_ok=True)
    script = support / "reconcile-observer-network.sh"
    staged_script = script.with_suffix(".new")
    shutil.copyfile(Path(__file__).with_name(script.name), staged_script)
    staged_script.chmod(0o700)
    staged_script.replace(script)
    plist = agents / f"{label}.plist"
    job = {
        "Label": label,
        "ProgramArguments": ["/bin/bash", str(script), str(support), owner, *dependents],
        "EnvironmentVariables": {"PATH": f"{Path(docker).parent}:/usr/bin:/bin:/usr/sbin:/sbin"},
        "RunAtLoad": True,
        "StartInterval": 30,
        "StandardErrorPath": str(support / "recovery.log"),
    }
    staged_plist = plist.with_suffix(".new")
    staged_plist.write_bytes(plistlib.dumps(job))
    staged_plist.replace(plist)
    domain = f"gui/{os.getuid()}"
    service = f"{domain}/{label}"
    if subprocess.run(["launchctl", "print", service], capture_output=True).returncode == 0:
        subprocess.run(["launchctl", "bootout", service], check=True)
    subprocess.run(["launchctl", "bootstrap", domain, str(plist)], check=True)
    print(f"Installed {service}")


def main():
    if sys.platform != "darwin":
        sys.exit("Run this installer on the operator Mac.")
    docker = shutil.which("docker")
    if not docker:
        sys.exit("Docker Desktop CLI is required.")
    os.umask(0o077)
    engine = [docker, "--host", f"unix://{Path.home()}/.docker/run/docker.sock", "inspect", "-f"]
    mode = subprocess.check_output([*engine, "{{.HostConfig.NetworkMode}}", MINER], text=True).strip()
    owner_id = subprocess.check_output([*engine, "{{.Id}}", MAC_OBSERVER], text=True).strip()
    if mode == "none":
        miner_id = subprocess.check_output([*engine, "{{.Id}}", MINER], text=True).strip()
        bridge = "silt-mainnet-miner-peers"
        bridge_mode = subprocess.check_output([*engine, "{{.HostConfig.NetworkMode}}", bridge], text=True).strip()
        if bridge_mode not in {f"container:{miner_id}", f"container:{MINER}"}:
            sys.exit("Miner peer bridge must share the independent miner's loopback.")
        install_job("miner", MINER, [bridge], docker)
        install_job("observer", MAC_OBSERVER, OBSERVER_SERVICES, docker)
    elif mode in {f"container:{owner_id}", f"container:{MAC_OBSERVER}"}:
        # Older founding deployments share the observer's namespace.
        install_job("observer", MAC_OBSERVER, [MINER, *OBSERVER_SERVICES], docker)
    else:
        sys.exit(f"Unrecognized miner network: {mode}")


if __name__ == "__main__":
    main()
