"""Launch a fresh Docker-only Silt market rehearsal with a loopback RPC and private P2P bridge."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import time
from urllib.error import URLError

from sdk_graded_work import ROOT
from sdk_wallet import Chain, local, require, rpc


def docker(*args, binary=False):
    return subprocess.check_output(["docker", *map(str, args)], text=not binary, timeout=180)


def eventually(read, seconds=240):
    until = time.monotonic() + seconds
    last_error = None
    while time.monotonic() < until:
        try:
            result = read()
            if result:
                return result
        except (OSError, URLError) as error:
            last_error = error
        time.sleep(0.4)
    raise TimeoutError("disposable node did not reach the required state") from last_error


def launch(path, image, wallet, upgrade, successor_version=24, *, release_stewards=None):
    require(not (upgrade and release_stewards), "choose one source of upgrade authority")
    path = path.resolve()
    path.mkdir(mode=0o700, parents=True, exist_ok=False)
    (path / "node").mkdir(mode=0o700)
    image = docker("image", "inspect", "--format", "{{.Id}}", image).strip()
    key = path / "operator.key"
    owner = local(str(wallet), "keygen", key)
    network = "silt-soak-" + secrets.token_hex(5)
    container = network + "-validator"
    label = f"org.silt.market-soak={network}"
    params = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
    params.update(
        seats=1,
        min_signers=1,
        min_signing_stake=params["min_self_bond"],
        mining_start_ms=int(time.time() * 1000),
    )
    wasm = "/usr/local/share/silt/runtime.wasm"
    if release_stewards is not None:
        params["release_stewards"] = release_stewards
        wasm = "/usr/local/share/silt/pre-upgrade.wasm"
    if upgrade:
        code = docker("run", "--rm", "--network", "none", image, "cat", wasm, binary=True)
        digest = hashlib.blake2b(code, digest_size=32).hexdigest()
        params["scheduled_upgrade"] = {
            "code_hash": "0x" + digest,
            "spec_version": successor_version,
            "earliest_height": 36,
        }
        wasm = "/usr/local/share/silt/pre-upgrade.wasm"
    (path / "parameters.json").write_text(json.dumps(params) + "\n")
    raw = docker(
        "run",
        "--rm",
        "--network",
        "none",
        "-v",
        f"{path}/parameters.json:/params.json:ro",
        image,
        "silt-sdk-node",
        "build-spec",
        "--parameters",
        "/params.json",
        "--runtime-wasm",
        wasm,
    )
    (path / "chain.json").write_text(raw)
    # Docker Desktop cannot publish loopback RPC from an internal-only bridge.
    # Peers share a dedicated bridge. No public bootnodes are configured.
    docker("network", "create", "--label", label, network)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])

    def start(anchor=None):
        flags = ["--mine-to", owner["address"]]
        if anchor:
            flags += ["--election-anchor", anchor, "--validator-key", "/key/wallet.key"]
        docker(
            "run",
            "-d",
            "--name",
            container,
            "--label",
            label,
            "--network",
            network,
            "--network-alias",
            "validator",
            "-p",
            f"127.0.0.1:{port}:{port}",
            "--stop-timeout",
            "45",
            "--user",
            f"{os.getuid()}:{os.getgid()}",
            "-e",
            "HOME=/tmp",
            "-v",
            f"{path}/node:/data",
            "-v",
            f"{path}/chain.json:/chain.json:ro",
            "-v",
            f"{key}:/key/wallet.key:ro",
            image,
            "silt-sdk-node",
            "--chain",
            "/chain.json",
            "--base-path",
            "/data",
            "--database",
            "paritydb",
            "--sync",
            "full",
            "--blocks-pruning",
            "archive",
            "--state-pruning",
            "archive",
            "--no-mdns",
            "--no-telemetry",
            "--allow-private-ip",
            "--listen-addr",
            "/ip4/0.0.0.0/tcp/30333",
            "--rpc-external",
            "--rpc-methods",
            "safe",
            "--rpc-port",
            port,
            "--rpc-cors",
            f"http://127.0.0.1:{port},http://localhost:{port}",
            *flags,
        )
        endpoint = "http://" + docker("port", container, port + "/tcp").strip()
        genesis = eventually(lambda: rpc(endpoint, "chain_getBlockHash", [0]), 60)
        return Chain(str(wallet), endpoint, genesis, timeout=300)

    try:
        chain = start()
        who = list(bytes.fromhex(owner["account"]))
        eventually(lambda: chain.head(False)[0] >= 4)
        tx = local(
            str(wallet),
            "sign",
            key,
            data={"genesis": chain.genesis, "nonce": 0, "action": {"Bond": {"amount": 150_000_000}}},
        )
        chain.submit(tx)
        manifest = eventually(lambda: chain.call("silt_electionManifest"))
        require(
            len(manifest["committee"]) == 1 and manifest["committee"][0][0] == who,
            "missing funded election",
        )
        anchor = f"{manifest['height']}:{manifest['hash']}"
        docker("stop", "--time", "45", container)
        docker("rm", container)
        signer = start(anchor)
        require(chain.genesis == signer.genesis, "genesis changed between mining and signing")
        meta = dict(
            container=container,
            network=network,
            image=image,
            validator=owner["account"],
            genesis=signer.genesis,
            endpoint=signer.endpoint,
            peer=signer.call("system_localPeerId"),
            anchor=anchor,
        )
        (path / "connection.json").write_text(json.dumps(meta, indent=2) + "\n")
        print(json.dumps(meta), flush=True)
        eventually(lambda: signer.head()[0] >= 34)
        print("Finalized NPoS", flush=True)
    except BaseException:
        subprocess.run(["docker", "logs", "--tail", "30", container], check=False)
        if (
            container
            in docker("ps", "-a", "--filter", f"label={label}", "--format", "{{.Names}}").splitlines()
        ):
            docker("stop", "--time", "45", container)
            docker("rm", container)
        docker("network", "rm", network)
        raise


def stop(home):
    home = home.resolve()
    meta = json.loads((home / "connection.json").read_text())
    name, network = meta["container"], meta["network"]
    label = "org.silt.market-soak"
    info = json.loads(docker("inspect", name))[0]
    require(
        info["Config"]["Labels"].get(label) == network
        and any(
            mount["Destination"] == "/data" and Path(mount["Source"]) == home / "node"
            for mount in info["Mounts"]
        ),
        "container does not belong to this market rehearsal",
    )
    docker("stop", "--time", "45", name)
    docker("rm", name)
    net = json.loads(docker("network", "inspect", network))[0]
    require(net["Labels"].get(label) == network, "unexpected market network")
    if not net["Containers"]:
        docker("network", "rm", network)
    print("Stopped the market rehearsal validator. Chain data retained.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home", type=Path, required=True)
    parser.add_argument("--image")
    parser.add_argument("--wallet", type=Path)
    parser.add_argument("--stop", action="store_true", help="gracefully stop this disposable validator")
    parser.add_argument("--with-scheduled-upgrade", action="store_true")
    parser.add_argument("--successor-version", type=int, default=24,
                        help="spec version committed with --with-scheduled-upgrade")
    args = parser.parse_args()
    os.umask(0o077)
    if args.stop:
        stop(args.home)
    else:
        if not args.image or not args.wallet:
            parser.error("supply --image and --wallet to launch a new network")
        if not 1 <= args.successor_version < 2**32:
            parser.error("successor version must be a positive u32")
        launch(args.home, args.image, args.wallet.resolve(), args.with_scheduled_upgrade, args.successor_version)
