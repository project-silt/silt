"""Exercise native Silt peer discovery, bootnode loss, and stock Noise incompatibility."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import secrets
import subprocess
import tempfile

from sdk_docker import docker, wait


def rpc(node, method, *params):
    port = {"boot": 19941, "miner": 19942, "fresh": 19943, "classical": 19944}[node.rsplit("-", 1)[1]]
    script = """import sys,urllib.request,json
req=urllib.request.Request('http://127.0.0.1:'+sys.argv[2],data=sys.argv[1].encode(),headers={'Content-Type':'application/json'})
print(json.dumps(json.load(urllib.request.urlopen(req,timeout=3))['result']))"""
    return json.loads(docker("exec", node, "python3", "-c", script,
                             json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)), str(port)))


def run(raw, strict, classical):
    spec = json.loads(raw.read_text())
    if spec["bootNodes"] or spec["id"] != "silt-sdk-testnet":
        raise ValueError("supply the isolated Silt testnet spec with no bootnodes")
    network = "silt-native-pq-" + secrets.token_hex(4)
    with ExitStack() as cleanup, tempfile.TemporaryDirectory() as tmp:
        docker("network", "create", "--internal", network)
        cleanup.callback(docker, "network", "rm", network)

        def start(role, image, boot=None, *args, native=True):
            node = network + "-" + role
            chain = Path(tmp) / (role + ".json")
            chain.write_text(json.dumps(dict(spec, bootNodes=[boot] if boot else [])))
            flags = [] if native else ["--listen-addr", "/ip4/0.0.0.0/tcp/30333"]
            index = ["boot", "miner", "fresh", "classical"].index(role)
            docker("run", "-d", "--name", node, "--network", network, "--pull=never",
                   "-v", f"{chain}:/raw:ro", "-e", "RUST_LOG=silt_peer_tls=debug",
                   image, "silt-sdk-node", "--chain", "/raw", "--base-path", "/tmp/node",
                   "--no-telemetry", "--no-prometheus", "--discover-local", "--allow-private-ip",
                   "--rpc-port", str(19941 + index), "--rpc-methods", "unsafe", *flags, *args)
            cleanup.callback(docker, "rm", "-f", node)
            def ready():
                if docker("inspect", "-f", "{{.State.Running}}", node) != "true":
                    raise AssertionError(logs(node)[-4000:])
                return rpc(node, "system_localPeerId")
            identity = wait(role, ready)
            ip = docker("inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", node)
            return node, identity, f"/ip4/{ip}/tcp/30333/p2p/{identity}"

        def logs(node):
            return subprocess.check_output(["docker", "logs", node], stderr=subprocess.STDOUT, text=True)

        def peers(node):
            return {p["peerId"] for p in rpc(node, "system_peers")}

        boot, boot_id, seed = start("boot", strict)
        docker("restart", boot)
        wait("boot retains its peer identity", lambda: rpc(boot, "system_localPeerId") == boot_id)
        miner, miner_id, _ = start("miner", strict, seed, "--mine-to",
                                   "5GwWXehDKRCMM2cG8CfvZyYpsqXzcrdqF8vir7d7HKhWHTpT")
        wait("boot learns miner", lambda: miner_id in peers(boot))
        follower, _, follower_addr = start("fresh", strict, seed)
        wait("fresh node discovers miner", lambda: miner_id in peers(follower), 180)
        docker("stop", boot)
        after = int(rpc(miner, "chain_getHeader")["number"], 16)
        height = after + 3
        block = wait("new work after bootnode shutdown", lambda: rpc(miner, "chain_getBlockHash", height), 180)
        wait("fresh node imports new work", lambda: rpc(follower, "chain_getBlockHash", height) == block)
        assert peers(follower) == {miner_id}
        stock, stock_id, stock_addr = start("classical", classical, follower_addr, native=False)
        stock_ip = stock_addr.split("/")[2] + ":"
        wait("incoming classical negotiation rejected", lambda: any("Listener" in line and stock_ip in line and "TLS peer rejected" in line
             for line in logs(follower).splitlines()))
        rpc(follower, "system_addReservedPeer", stock_addr)
        wait("outgoing classical negotiation rejected", lambda: any("Dialer" in line and stock_ip in line and "TLS peer rejected" in line
             for line in logs(follower).splitlines()))
        assert stock_id not in peers(follower) and not peers(stock)
        return dict(network="isolated Docker bridge",
                    nodeImage=docker("image", "inspect", "-f", "{{.Id}}", strict),
                    classicalImage=docker("image", "inspect", "-f", "{{.Id}}", classical),
                    genesis=rpc(follower, "chain_getBlockHash", 0),
                    bootPeerId=boot_id, bootIdentitySurvivedRestart=True,
                    heightAtShutdown=after, verifiedHeight=height, blockHash=block,
                    minerPeerId=miner_id, freshDiscoveredMiner=True, classicalInboundRejected=True, classicalOutboundRejected=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("--image", required=True)
    parser.add_argument("--classical-image", required=True)
    args = parser.parse_args()
    print(json.dumps(run(args.raw, args.image, args.classical_image), indent=2))
