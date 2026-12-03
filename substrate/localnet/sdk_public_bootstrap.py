"""Sync a fresh v32 node via a server-authenticated PQ bootstrap gateway on an isolated bridge."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import secrets
import subprocess
import tempfile

from sdk_docker import Node, ROOT, boot_network, common_hash, docker, require, wait
from sdk_private_peer_tls import credentials

NAME = "boot.silt.test"
TEMPLATES = ROOT / "packages/silt-testnet"


class BootstrapNode(Node):
    def network_options(self):
        args = super().network_options()
        args[args.index("--listen-addr") + 1] = "/ip4/127.0.0.1/tcp/30333"
        if self.validator:
            return args  # The bootnode has no list of enrolled client identities.
        args[args.index("--reserved-nodes") + 1] = f"/ip4/127.0.0.1/tcp/30335/p2p/{self.peers[0].id}"
        return args + ["--reserved-only"]


def start_gateway(stack, node, proxy, label, folder):
    name = node.name + "-tls"
    docker("run", "--pull=never", "-d", "--name", name, "--label", label, "--network", "container:" + node.name,
           "--cap-drop", "ALL", "--read-only", "--security-opt", "no-new-privileges",
           "--mount", f"type=bind,source={folder},target=/link,readonly", proxy,
           "haproxy", "-db", "-f", "/link/haproxy.cfg")
    stack.callback(docker, "rm", "-f", name)
    require(docker("inspect", "--format", "{{.State.Running}}", name) == "true", docker("logs", name))
    return name


def tls_check(client, server, *, ca="bootnode-ca.pem", hostname=NAME, group="X25519MLKEM768", expect=None):
    cmd = ["docker", "exec", client, "openssl", "s_client", "-connect", server.transit + ":30334", "-tls1_3",
           "-groups", group, "-sigalgs", "mldsa65", "-CAfile", "/link/" + ca, "-verify_hostname", hostname,
           "-verify_return_error", "-brief"]
    proc = subprocess.run(cmd, input=b"", capture_output=True, timeout=10)
    details = proc.stderr.decode().lower()
    if expect is None:
        require(proc.returncode == 0 and "verification: ok" in details and "x25519mlkem768" in details
                and "mldsa65" in details.replace("-", ""), "expected authenticated hybrid TLS negotiation: " + details)
    else:
        require(proc.returncode != 0 and expect in details, "unexpected TLS control result: " + details)


def run(home, args):
    run_name = "silt-public-boot-" + secrets.token_hex(5)
    label = "org.silt.localnet.run=" + run_name
    operator = docker("image", "inspect", "--format", "{{.Id}}", args.image)
    proxy = docker("image", "inspect", "--format", "{{.Id}}", args.proxy_image)
    params = json.loads((TEMPLATES / "sdk-testnet-spec.json").read_text())
    params["difficulty"] = 600_000
    spec = home / "chain.json"
    spec.write_text(docker("run", "--pull=never", "--rm", "--network", "none", "-i", operator, "silt-sdk-node",
                           "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm", "/usr/local/share/silt/runtime.wasm",
                           input_text=json.dumps(params)))
    listen, dial = home / "listen", home / "dial"
    for folder in (listen, dial):
        folder.mkdir(mode=0o700)
    identity = listen / "identity.pem"
    identity.write_bytes(credentials(home, NAME))
    identity.chmod(0o600)
    (dial / "bootnode-ca.pem").write_bytes((home / (NAME + "-ca.pem")).read_bytes())
    credentials(home, "wrong.silt.test")
    (dial / "wrong-ca.pem").write_bytes((home / "wrong.silt.test-ca.pem").read_bytes())

    with ExitStack() as stack:
        networks, subnets = boot_network(stack, run_name, label)
        seed, follower = [BootstrapNode(i, run_name, operator, stack, networks, subnets, spec, label,
                                        validator=(i == 0)) for i in range(2)]
        seed.start(4)
        follower.peers = [seed]
        follower.start()
        genesis = common_hash([seed, follower], 0)
        version = seed.rpc("state_getRuntimeVersion", genesis)
        require(genesis and version["specName"] == "silt-pq" and version["specVersion"] == 32, "expected fresh v32 genesis")
        (listen / "haproxy.cfg").write_text((TEMPLATES / "public-bootnode-listen.cfg.in").read_text()
                                            .replace("@LISTEN_IP@", seed.transit))
        (dial / "haproxy.cfg").write_text((TEMPLATES / "public-bootnode-dial.cfg.in").read_text()
                                          .replace("@REMOTE_IP@", seed.transit).replace("@BOOTNODE_NAME@", NAME))
        start_gateway(stack, seed, proxy, label, listen)
        client = start_gateway(stack, follower, proxy, label, dial)
        tls_check(client, seed)
        tls_check(client, seed, ca="wrong-ca.pem", expect="certificate verify failed")
        tls_check(client, seed, hostname="elsewhere.silt.test", expect="hostname mismatch")
        tls_check(client, seed, group="X25519", expect="handshake failure")
        for address in (seed.local, seed.transit):
            follower.inside("python3", "-c", "import socket,sys; s=socket.socket(); s.settimeout(2); "
                            "assert s.connect_ex((sys.argv[1],30333)) != 0", address)
        follower.restart()
        wait("unregistered follower synced from the bootnode", lambda: common_hash([seed, follower], 4), 90)
        require([p["peerId"] for p in follower.rpc("system_peers")] == [seed.id], "unexpected native bootnode")
        docker("stop", client)
        wait("gateway offline", lambda: follower.rpc("system_health")["peers"] == 0, 45)
        seed.restart(8)
        wait("seed mined past stopped follower", lambda: seed.best() == 8, 75)
        require(follower.best() == 4, "follower found a fallback path")
        docker("start", client)
        follower.restart()
        block = wait("restored bootstrap path", lambda: common_hash([seed, follower], 8), 90)
        return dict(scope="One host, isolated Docker bridges, PoW sync, no internet-facing listener",
                    runtime=version["specVersion"], genesis=genesis, operatorImage=operator, gatewayImage=proxy,
                    bootnodePeerId=seed.id, bootstrapClientCertificate=False, serverAuthentication="ML-DSA-65",
                    negotiatedGroup="X25519MLKEM768", tlsVersion="1.3", untrustedCARejected=True,
                    wrongHostnameRejected=True, classicalOnlyKeyExchangeRejected=True,
                    directNativePortReachable=False, disconnectedHeight=4, restoredHeight=8, restoredHash=block)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:quantum-accounts-v32")
    parser.add_argument("--proxy-image", default="silt-test:transport")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        receipt = run(Path(tmp), args)
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
    print("New follower synced to block 8 using the authenticated bootstrap endpoint.", flush=True)
