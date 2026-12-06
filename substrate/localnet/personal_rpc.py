"""Pinned private RPC for the personal node's isolated network namespace."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

from cli_container import mount
import private_launcher_tls as tls

PROFILE = tls.PROFILE
GATEWAY = "silt-private:gateway-v2"


def gateway_image(root, docker):
    if subprocess.run(
        ["docker", "image", "inspect", GATEWAY], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    ).returncode:
        docker(
            "build",
            "--target",
            "private-gateway",
            "-f",
            root / "packages/silt-testnet/docker/SDK.Dockerfile",
            "-t",
            GATEWAY,
            root,
            capture=False,
        )
    return docker("image", "inspect", "--format", "{{.Id}}", GATEWAY)


def material(home, gateway, docker):
    folder = home / "rpc-identity"
    if not folder.exists():
        with tempfile.TemporaryDirectory(dir=home) as tmp:
            staged = Path(tmp) / "rpc"
            staged.mkdir(mode=0o700)
            docker(
                "run",
                "--rm",
                "--pull=never",
                "--network",
                "none",
                "--read-only",
                "--cap-drop",
                "ALL",
                "--user",
                f"{os.getuid()}:{os.getgid()}",
                *mount(staged, "/identities"),
                *mount(Path(tls.__file__), "/bootstrap.py", True),
                gateway,
                "python3",
                "/bootstrap.py",
                "--observer-rpc",
            )
            staged.rename(folder)
    return hashlib.sha256((folder / "rpc.crt").read_bytes()).hexdigest()


def certificate(home, meta):
    if meta.get("transport") != PROFILE:
        raise ValueError(
            "This saved localnet predates pinned RPC. Select a fresh SILT_LOCALNET_HOME for private v42."
        )
    cert = home / "rpc-identity/rpc.crt"
    if hashlib.sha256(cert.read_bytes()).hexdigest() != meta["rpc_certificate_sha256"]:
        raise ValueError("The localnet RPC certificate differs from its saved pin.")
    return cert


def resource(docker, kind, name, label):
    # Listing by the exact name distinguishes a missing resource from a failed Docker request.
    found = docker(
        kind,
        "ls",
        *(["-a"] if kind == "container" else []),
        "--filter",
        "name=" + name,
        "--format",
        "{{.Names}}" if kind == "container" else "{{.Name}}",
    )
    if name not in found.splitlines():
        return None
    info = json.loads(docker(kind, "inspect", name))[0]
    labels = info["Config"]["Labels"] if kind == "container" else info["Labels"]
    if (labels or {}).get(label[0]) != label[1]:
        raise ValueError(f"{kind} {name} belongs to another deployment")
    return info


def stop(docker, base, label, remove=False):
    for suffix in ("-edge", "-origin"):
        name = base + suffix
        info = resource(docker, "container", name, label)
        if info and info["State"]["Running"]:
            docker("stop", "--time", "3", name)
        if info and remove:
            docker("rm", name)


def start(home, meta, base, label, docker, save):
    cert = certificate(home, meta)
    key = cert.with_name("rpc.pem")
    if not key.read_bytes().startswith(cert.read_bytes()):
        raise ValueError("Restore the matching localnet RPC identity.")
    image, port = meta["gateway_image"], meta["port"]
    shared, network = base + "-sockets", base + "-net"
    named = ["--label", "=".join(label)]
    loopback = "com.docker.network.bridge.host_binding_ipv4"
    network_flags = [
        "--opt",
        loopback + "=127.0.0.1",
        "--opt",
        "com.docker.network.bridge.enable_ip_masquerade=false",
    ]
    for kind, name in (("network", network), ("volume", shared)):
        info = resource(docker, kind, name, label)
        if not info:
            options = network_flags if kind == "network" else []
            docker(kind, "create", *named, *options, name)
        elif kind == "network" and (info["Internal"] or info["Options"].get(loopback) != "127.0.0.1"):
            raise ValueError("The saved localnet gateway must support published loopback ports.")
    config = home / "rpc-edge.cfg"
    save(config, tls.DEFAULTS + tls.wallet_rpc_config(port, browser=True) + "\n")
    for suffix, args, entry in (
        (
            "-origin",
            ["--network", "container:" + base, "-v", shared + ":/link", *mount(key, "/identity.pem", True)],
            [
                "silt-pq-origin",
                "-listen",
                "/link/rpc-tls.sock",
                "-private-browser-socket",
                "/link/rpc-browser.sock",
                "-identity",
                "/identity.pem",
                "-host",
                tls.hostname("observer"),
                "-private-port",
                str(port),
            ],
        ),
        (
            "-edge",
            [
                "--network",
                network,
                "-p",
                f"127.0.0.1:{port}:{port}",
                "-v",
                shared + ":/link:ro",
                *mount(config, "/rpc.cfg", True),
            ],
            ["haproxy", "-db", "-f", "/rpc.cfg"],
        ),
    ):
        name = base + suffix
        info = resource(docker, "container", name, label)
        if info:
            if info["Image"] != image or info["Config"]["Cmd"] != entry:
                raise ValueError(f"Unexpected configuration on saved gateway {name}")
            host = info["HostConfig"]
            if suffix == "-edge":
                permitted = {f"{port}/tcp": [{"HostIp": "127.0.0.1", "HostPort": str(port)}]}
                if host["PortBindings"] != permitted or host["NetworkMode"] != network:
                    raise ValueError("Saved gateway must publish only the localnet TLS port on host loopback.")
            else:
                node_id = docker("inspect", "--format", "{{.Id}}", base)
                if host["NetworkMode"] not in ("container:" + base, "container:" + node_id) or host["PortBindings"]:
                    raise ValueError("Saved TLS origin must share only the isolated node namespace.")
            if not info["State"]["Running"]:
                docker("start", name)
        else:
            docker(
                "run",
                "-d",
                "--pull=never",
                "--name",
                name,
                *named,
                "--read-only",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--restart",
                "unless-stopped",
                *args,
                image,
                *entry,
            )
