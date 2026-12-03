"""Check a shell-free peer and a full SDK node on an internal Docker network."""
import argparse
import json
from contextlib import ExitStack
from pathlib import Path
import secrets
import subprocess

from docker_handoff import docker, parallel
from handoff import require
from sdk_docker import Node, boot_network, common_hash, wait


class Peer:
    # RPC runs inside a separate toolbox that owns the network namespace. The
    # node can restart with its original /data volume and no published ports.
    rpc = Node.rpc

    def __init__(self, name, network, label, spec, image, toolbox, stack):
        self.name = name
        self.label = label
        self.spec = spec
        self.image = image
        self.helper = name + "-rpc"
        self.volume = name + "-state"
        self.id = None
        self.boot_peer = None

        docker("volume", "create", "--label", label, self.volume)
        stack.callback(docker, "volume", "rm", self.volume)
        docker("run", "-d", "--name", self.helper, "--label", label, "--network",
               network, toolbox, "sleep", "infinity")
        stack.callback(docker, "rm", "-f", self.helper)
        # Startup may fail before Docker creates the node container.
        stack.callback(subprocess.run, ["docker", "rm", "-f", self.name],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.address = json.loads(self.inside("silt-wallet", "keygen", "/tmp/miner-account"))["address"]

    def inside(self, *args, stdin=None, timeout=60):
        return docker("exec", *(["-i"] if stdin is not None else []), self.helper, *args,
                      input_text=stdin, timeout=timeout)

    def start(self, mining_until=None):
        args = [
            "--chain", "/chain.json", "--base-path", "/data/state", "--database", "paritydb",
            "--state-pruning", "archive", "--blocks-pruning", "archive", "--no-mdns",
            "--no-telemetry", "--name", self.name, "--allow-private-ip", "--sync", "full",
            "--listen-addr", "/ip4/0.0.0.0/tcp/30333", "--rpc-port", "9944",
        ]
        if self.boot_peer:
            args += ["--reserved-nodes", f"/dns4/{self.boot_peer.name}/tcp/30333/p2p/{self.boot_peer.id}"]
        if mining_until is not None:
            args += ["--mine-to", self.address, "--mine-until", str(mining_until)]
        docker("run", "-d", "--name", self.name, "--label", self.label, "--network",
               "container:" + self.helper, "--read-only", "--cap-drop", "ALL", "--security-opt",
               "no-new-privileges", "--tmpfs", "/tmp:rw,nosuid,nodev", "--mount",
               f"type=bind,source={self.spec},target=/chain.json,readonly", "--mount",
               f"type=volume,source={self.volume},target=/data", self.image, *args)
        try:
            peer_id = wait("peer RPC in shared toolbox namespace", lambda: self.rpc("system_localPeerId"), 60)
        except TimeoutError:
            subprocess.run(["docker", "logs", "--tail", "24", self.name])
            raise
        require(self.id is None or self.id == peer_id, "peer identity changed across restart")
        self.id = peer_id

    def restart(self, mining_until=None):
        docker("stop", "-t", "15", self.name)
        require(docker("inspect", "--format", "{{.State.ExitCode}}", self.name) == "0",
                "shell-free peer failed to stop cleanly")
        docker("rm", self.name)
        self.start(mining_until)


def run(args):
    spec = args.spec.resolve(strict=True)
    require(json.loads(spec.read_text())["bootNodes"] == [], "use an unseeded rehearsal spec")
    require(not args.output.exists(), "the output file already exists")
    name = "silt-dns-check-" + secrets.token_hex(5)
    label = "org.silt.localnet.run=" + name
    images = [docker("image", "inspect", "--format", "{{.Id}}", tag)
              for tag in (args.baseline, args.peer, args.toolbox)]
    with ExitStack() as stack:
        networks, subnets = boot_network(stack, name, label)
        old = Node(0, name, images[0], stack, networks, subnets, spec, label)
        new = Peer(name + "-candidate", networks[0], label, spec, images[1], images[2], stack)
        peers = [old, new]
        parallel(peers, lambda p: p.start())
        require(not any(parallel(peers, lambda p: p.rpc("system_peers"))), "unexpected initial peers")
        genesis = common_hash(peers, 0)
        require(genesis == args.genesis, "unexpected genesis")
        new.boot_peer = old
        new.restart()

        def connected():
            reports = parallel(peers, lambda p: p.rpc("system_peers"))
            return all(any(row["peerId"] == peer.id for row in rows)
                       for rows, peer in zip(reports, (new, old)))

        wait("candidate authenticates named peer and both report each other", connected, 90)
        old.restart(1)
        wait("baseline reconnected after restart", connected, 90)
        first = wait("candidate imported block 1 from baseline", lambda: common_hash(peers, 1), 120)
        new.restart(2)
        wait("candidate reconnected after restart", connected, 90)
        second = wait("baseline imported block 2 from candidate", lambda: common_hash(peers, 2), 120)
        require(first != second, "expected two distinct block hashes")
        containers = [json.loads(docker("inspect", n))[0] for n in (old.name, new.name, new.helper)]
        require(all(not c["HostConfig"]["PortBindings"] for c in containers), "unexpected published host port")
        require(containers[1]["Config"]["User"] == "65532:65532", "unexpected public peer user")
        require(any(m["Type"] == "volume" and m["Destination"] == "/data" and m["Name"] == new.volume
                    for m in containers[1]["Mounts"]), "expected the original /data volume")
        record = {
            "baselineImage": images[0], "candidateImage": images[1], "toolboxImage": images[2],
            "genesis": genesis, "bootMultiaddrProtocol": "dns4", "peerUser": "65532:65532",
            "noPeersBeforeNamedDial": True, "bothReportedCounterpart": True, "publishedHostPorts": 0,
            "peerDataVolumeSurvivedRestarts": True, "bothRestartedAndReconnected": True,
            "baselineMinedCandidateImportedHeight1": first, "candidateMinedBaselineImportedHeight2": second,
        }
    with args.output.open("x") as result:
        json.dump(record, result, indent=2)
        result.write("\n")
    print(json.dumps(record))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--peer", required=True, help="reviewed shell-free peer image")
    parser.add_argument("--toolbox", required=True, help="corresponding full operator image")
    parser.add_argument("--baseline", required=True, help="full SDK baseline image for the other peer")
    parser.add_argument("--spec", type=Path, required=True, help="short, unseeded mining rehearsal JSON")
    parser.add_argument("--genesis", required=True, help="independently pinned hash of that spec")
    parser.add_argument("--output", type=Path, required=True, help="new JSON receipt file")
    run(parser.parse_args())
