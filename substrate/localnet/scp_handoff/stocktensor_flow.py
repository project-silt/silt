"""Run the pinned Stocktensor miner and validator against the isolated SCP node."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from unittest.mock import patch
import os
import shlex
import subprocess
import time

from docker_handoff import docker
from private_launcher_tls import DEFAULTS
from sdk_wallet import Chain
from stocktensor_pq import run_round


def forecasts(node, tools, work, wallet, genesis, asset, keys, rpc, step):
    area = work / "stocktensor"
    area.mkdir(mode=0o700)
    name = node + "-stock"
    host = "stock-rpc.silt-private.test"
    port = 18443
    endpoint = f"https://{host}:{port}/"
    image = "silt-test:transport"
    cert, key = area / "rpc.pem", area / "rpc.key"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ML-DSA-65", "-noenc", "-days", "1",
                    "-subj", f"/CN={host}", "-addext", f"subjectAltName=DNS:{host}", "-addext",
                    "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature",
                    "-keyout", key, "-out", cert], capture_output=True, check=True)
    identity = area / "identity.pem"
    seed_key = subprocess.check_output(["openssl", "pkey", "-in", key, "-provparam", "ml-dsa.output_formats=seed-only"])
    identity.write_bytes(cert.read_bytes() + seed_key)
    identity.chmod(0o600)
    edge = area / "edge.cfg"
    edge.write_text(DEFAULTS + f"listen workers\n    bind :{port}\n    server origin /link/rpc.sock\n")
    client = (tools / "silt-pq-rpc").resolve(strict=True)
    with ExitStack() as cleanup:
        docker("network", "create", "--internal", name)
        cleanup.callback(docker, "network", "rm", name)
        docker("volume", "create", name)
        cleanup.callback(docker, "volume", "rm", name)

        inside = name + "-inside"
        docker("run", "-d", "--pull=never", "--read-only", "--cap-drop", "ALL", "--name", inside,
               "--network", "container:" + node, "-v", f"{name}:/link", "-v", f"{identity}:/identity:ro",
               "-v", f"{tools / 'silt-pq-origin'}:/origin:ro", "--entrypoint", "/origin", image,
               "-listen", "/link/rpc.sock", "-host", host, "-private-port", str(port), "-identity", "/identity")
        cleanup.callback(docker, "rm", "-f", inside)
        gateway = name + "-edge"
        docker("run", "-d", "--pull=never", "--read-only", "--cap-drop", "ALL", "--name", gateway,
               "--network", name, "--network-alias", host, "-v", f"{name}:/link:ro", "-v", f"{edge}:/config:ro",
               "-v", f"{cert}:/rpc.pem:ro", "-v", f"{client}:/client:ro", image, "haproxy", "-db", "-f", "/config")
        cleanup.callback(docker, "rm", "-f", gateway)
        # The host SDK uses the identical pinned TLS client in the private namespace.
        helper = area / "rpc-client"
        helper.write_text("#!/bin/sh\nexec docker exec -i " + shlex.quote(gateway) + ' /client "$@"\n')
        helper.chmod(0o700)
        with patch.dict(os.environ, SILT_RPC_CERT="/rpc.pem", SILT_PQ_RPC_BIN=str(helper)):
            chain = Chain(str(wallet), endpoint, genesis)
            if chain.call("chain_getBlockHash", 0) != genesis:
                raise ValueError("Stocktensor RPC has the wrong genesis")
            profile = dict(network=name, endpoint=endpoint, certificate=cert, client=client, gateway_image=image)
            with ThreadPoolExecutor(1) as pool:
                future = pool.submit(run_round, chain, area, asset, keys / "validator-hot", keys / "miner-hot",
                                     worker_rpc=profile)
                while not future.done():
                    if rpc("author_pendingExtrinsics"):
                        step()
                    else:
                        time.sleep(0.25)
                return future.result()
