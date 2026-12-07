"""Check the release peer's actual listener addresses through loopback RPC."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import secrets
import subprocess

from docker_handoff import docker


GET_LISTENERS = """import json, time, urllib.request
request = urllib.request.Request('http://127.0.0.1:9944',
    json.dumps(dict(jsonrpc='2.0', id=1, method='system_localListenAddresses', params=[])).encode(),
    {'Content-Type': 'application/json'})
for attempt in range(60):
    try:
        with urllib.request.urlopen(request, timeout=2) as response:
            result = json.load(response)
        if 'error' in result: raise ValueError(result['error'])
        if result['result']:
            print(json.dumps(result['result']))
            break
    except OSError:
        pass
    time.sleep(.5)
else:
    raise RuntimeError('no listener addresses from RPC')
"""


def check(peer, toolbox, chain):
    prefix = "silt-listeners-" + secrets.token_hex(4)
    mount = f"type=bind,source={chain.resolve()},target=/chain.json,readonly"
    common = ["--read-only", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
              "--tmpfs", "/tmp:rw,nosuid,nodev", "--mount", mount]
    args = ["--tmp", "--no-mdns", "--no-telemetry", "--chain", "/chain.json",
            "--database", "paritydb", "--rpc-methods", "safe"]
    record = {"peerImage": docker("image", "inspect", "-f", "{{.Id}}", peer),
              "operatorImage": docker("image", "inspect", "-f", "{{.Id}}", toolbox),
              "listeners": {}, "rejections": {}}
    cases = [
        ("observer", [], "/tcp/30333", False),
        # Each process has a fresh, disposable base path, including its peer identity.
        ("validator", ["--validator", "--unsafe-force-node-key-generation", "--port", "30334"],
         "/tcp/30334", False),
        ("explicitTCP", ["--listen-addr", "/ip4/127.0.0.1/tcp/30335"], "/tcp/30335", False),
        ("explicitWebSocket", ["--listen-addr", "/ip4/127.0.0.1/tcp/30336/ws"], "/tcp/30336/ws", True),
    ]
    with ExitStack() as stack:
        # Isolate the network from both host and internet. The toolbox only provides an RPC client.
        helper = docker("run", "-d", "--network", "none", "--name", prefix,
                        toolbox, "sleep", "infinity")
        stack.callback(docker, "rm", "-f", helper)
        for name, options, expected, websocket in cases:
            with ExitStack() as process:
                node = docker("run", "-d", "--network", "container:" + helper,
                              *common, peer, *args, *options)
                process.callback(docker, "rm", "-f", node)
                try:
                    addresses = json.loads(docker("exec", helper, "python3", "-c", GET_LISTENERS))
                except RuntimeError as error:
                    log = subprocess.run(["docker", "logs", "--tail", "20", node],
                                         capture_output=True, text=True)
                    raise RuntimeError(f"{name}: {log.stderr}{log.stdout}") from error
                if any(expected not in addr or "/udp/" in addr or ("/ws" in addr) != websocket
                       for addr in addresses):
                    raise ValueError(f"{name}: unexpected advertised listeners {addresses}")
                record["listeners"][name] = addresses
        for name, options in [
            ("explicitWebRTC", ["--listen-addr", "/ip4/0.0.0.0/udp/30333/webrtc-direct"]),
            ("forceWebRTC", ["--force-enable-webrtc"]),
        ]:
            with ExitStack() as process:
                node = docker("create", "--network", "none", *common, peer, *args, *options)
                process.callback(docker, "rm", "-f", node)
                proc = subprocess.run(["docker", "start", "-a", node], capture_output=True,
                                      text=True, timeout=15)
                code = int(docker("inspect", "-f", "{{.State.ExitCode}}", node))
                if code == 0 or "WebRTC/DTLS is disabled" not in proc.stderr + proc.stdout:
                    raise AssertionError(f"{name}: expected explicit refusal, got {proc.stderr}")
                record["rejections"][name] = code
    return record


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--peer", required=True)
    parser.add_argument("--toolbox", required=True)
    parser.add_argument("--chain", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    opts = parser.parse_args()
    result = check(opts.peer, opts.toolbox, opts.chain)
    with opts.output.open("x") as out:
        json.dump(result, out, indent=2)
        out.write("\n")
    print(json.dumps(result))
