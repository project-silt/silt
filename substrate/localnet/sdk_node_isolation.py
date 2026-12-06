"""Check the packaged node's startup policy on isolated, disposable Docker networks."""

import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import re
import secrets
import subprocess
import time

from sdk_docker import ROOT, docker
from siltcli_checks.common import save_report


INSPECT = """
import json, socket, urllib.request
from pathlib import Path

def rpc(method, *params):
    body = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)).encode()
    req = urllib.request.Request("http://127.0.0.1:9944", data=body,
                                 headers={"Content-Type":"application/json"})
    return json.load(urllib.request.urlopen(req, timeout=2))["result"]

genesis = rpc("chain_getBlockHash", 0)
interfaces = {}
for _, name in socket.if_nameindex():
    path = Path("/sys/class/net") / name
    interfaces[name] = dict(flags=int((path/"flags").read_text(),16),
                            backingLink=int((path/"iflink").read_text()))
print(json.dumps(dict(genesis=genesis, runtime=rpc("state_getRuntimeVersion",genesis)["specVersion"],
                      code=rpc("state_getStorageHash","0x3a636f6465",genesis),
                      peerId=rpc("system_localPeerId"), peers=rpc("system_health")["peers"],
                      interfaces=interfaces)))
"""


def exercise(image, spec_path):
    spec = json.loads(spec_path.read_bytes())
    if spec["id"] != "silt-sdk-testnet" or spec.get("bootNodes") or spec.get("telemetryEndpoints"):
        raise ValueError("supply a disposable testnet spec with no bootnodes or telemetry")
    image_id = docker("image", "inspect", "--format", "{{.Id}}", image)
    files = ["/usr/local/bin/silt-sdk-node", "/usr/local/bin/silt-wallet", "/usr/local/bin/silt-custody",
             "/usr/local/share/silt/runtime.wasm"]
    python_paths = ["substrate/clients/" + filename for filename in
                    ("siltcli", "silt_weights_cli.py", "silt_weight_commits.py", "silt_work.py")]
    files.extend("/opt/silt/" + path for path in python_paths)
    output = docker("run", "--pull=never", "--rm", "--network", "none", image_id, "sha256sum", *files)
    hashes = {path: digest for digest, path in (line.split() for line in output.splitlines())}
    for path in python_paths:
        assert hashlib.sha256((ROOT/path).read_bytes()).hexdigest() == hashes["/opt/silt/" + path], path
    wasm_hash = hashes["/usr/local/share/silt/runtime.wasm"]
    on_chain_wasm = bytes.fromhex(spec["genesis"]["raw"]["top"]["0x3a636f6465"].removeprefix("0x"))
    if hashlib.sha256(on_chain_wasm).hexdigest() != wasm_hash:
        raise ValueError("the practice spec uses different Wasm from the packaged operator")
    prefix = "silt-isolation-" + secrets.token_hex(6)
    with ExitStack() as clean:
        docker("network", "create", "--internal", prefix)
        clean.callback(docker, "network", "rm", prefix)
        assert json.loads(docker("network", "inspect", prefix))[0]["Internal"]

        def start(label, network, *flags):
            name = prefix + "-" + label
            docker("run", "-d", "--pull=never", "--network", network, "--name", name, "--cap-drop=ALL",
                   "-v", f"{spec_path}:/chain:ro", image_id, "silt-sdk-node", "--chain", "/chain",
                   "--base-path", "/tmp/silt-data", "--no-telemetry", "--reserved-only",
                   "--rpc-methods", "safe", *flags)
            clean.callback(docker, "rm", "-f", name)
            assert not json.loads(docker("inspect", name))[0]["HostConfig"]["PortBindings"]
            return name

        local = start("isolated", "none")
        deadline = time.monotonic() + 45
        while True:
            probe = subprocess.run(["docker", "exec", local, "python3", "-c", INSPECT], capture_output=True, text=True)
            if probe.returncode == 0:
                ready = json.loads(probe.stdout)
                break
            if docker("inspect", "--format", "{{.State.Running}}", local) != "true" or time.monotonic() >= deadline:
                raise RuntimeError("isolated node failed to start: " + probe.stderr[-1000:])
            time.sleep(0.4)
        assert ready["peers"] == 0 and ready["runtime"] == 37
        assert ready["code"] == "0x" + hashlib.blake2b(on_chain_wasm, digest_size=32).hexdigest()
        grant_lookup = {"MechWeightDelegate": {"asset": [74], "mechanism": 0, "hotkey": [0] * 32}}
        encoded = json.loads(docker("exec", "-i", local, "silt-wallet", "query-encode",
                                    input_text=json.dumps(grant_lookup)))
        assert isinstance(encoded, str) and re.fullmatch(r"0x[0-9a-f]+", encoded)
        peer_address = f"/ip4/192.0.2.1/tcp/30333/p2p/{ready['peerId']}"
        cases = [
            ("bridge", prefix, [], "non-loopback interface"),
            ("peer-listen4", "none", ["--listen-addr", "/ip4/0.0.0.0/tcp/30333"], "loopback TCP gateway"),
            ("peer-listen6", "none", ["--listen-addr", "/ip6/::/tcp/30333"], "loopback TCP gateway"),
            ("public-address", "none", ["--public-addr", "/ip4/192.0.2.1/tcp/30333"], "loopback TCP gateway"),
            ("bootnode", "none", ["--bootnodes", peer_address], "loopback TCP gateway"),
            ("reserved", "none", ["--reserved-nodes", peer_address], "loopback TCP gateway"),
            ("rpc", "none", ["--rpc-external"], "RPC listeners must use loopback"),
            ("metrics", "none", ["--prometheus-external"], "metrics listeners must use loopback"),
        ]
        rejected = {}
        for label, network, flags, expected in cases:
            container = start(label, network, *flags)
            exit_code = int(docker("wait", container, timeout=20))
            logs = subprocess.run(["docker", "logs", container], capture_output=True, text=True, check=True)
            matches = [line for line in (logs.stdout + logs.stderr).splitlines() if expected in line]
            if not exit_code or not matches:
                raise AssertionError(f"{label} did not reject the startup for the expected reason: {logs.stderr[-1024:]}")
            rejected[label] = {"exitCode": exit_code, "reason": matches[-1]}

    return dict(scope="Disposable v37 startup, internal bridge and network-none containers, no published ports",
                image=image_id, nodeSha256=hashes["/usr/local/bin/silt-sdk-node"], wasmSha256=wasm_hash,
                packagedFileSha256=hashes, encodedGrantLookup=encoded,
                sourceSha256=hashlib.sha256((ROOT/"substrate/sdk-node/src/service.rs").read_bytes()).hexdigest(),
                practiceSpecSha256=hashlib.sha256(spec_path.read_bytes()).hexdigest(), isolated=ready,
                rejected=rejected, passed=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="immutable image ID of the locally built operator")
    parser.add_argument("--raw-spec", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", args.image):
        parser.error("supply an immutable image ID")
    result = exercise(args.image, args.raw_spec.resolve())
    save_report(args.output, result)
    print(f"Isolated v37 RPC ready; {len(result['rejected'])} unsafe startup configurations refused.")
