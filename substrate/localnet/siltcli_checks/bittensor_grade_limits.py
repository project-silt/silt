"""Verify which grading limits a subnet owner can read or set with released Bittensor CLIs."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen

from bittensor_reference import IMAGE, SDK, command, official_node


def exercise(args, wallet_dir, port):
    ws = "ws://127.0.0.1:" + port
    http = "http://127.0.0.1:" + port
    base = ["--network", ws, "--fallback-endpoints", "none", "--archive-endpoints", "none",
            "--wallet-path", str(wallet_dir), "--wallet", "owner", "--json"]

    def rpc(method, *params):
        req = Request(http, json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)).encode(),
                      {"Content-Type": "application/json"})
        with urlopen(req, timeout=5) as response:
            return json.load(response)["result"]

    def query(field, netuid, at=None):
        return json.loads(command(args.sdk_python, "-c", SDK, "query", ws, field, json.dumps([netuid]), json.dumps(at)))

    def cli(executable, *words, succeed=True):
        flags = [] if words[:2] == ("sudo", "get") else ["--yes"]
        proc = subprocess.run([executable, *map(str, words), *base, *flags], capture_output=True, text=True, timeout=100)
        assert (proc.returncode == 0) == succeed, (words, proc.stdout, proc.stderr)
        return json.loads(proc.stdout or proc.stderr)

    for _ in range(120):
        try:
            if int(rpc("chain_getHeader")["number"], 16) > 20:
                break
        except (KeyError, OSError, TypeError):
            pass
        time.sleep(1)
    else:
        raise RuntimeError("official chain did not author")
    owner, _ = json.loads(command(args.sdk_python, "-c", SDK, "wallet", wallet_dir, "owner", "Alice", "Charlie"))
    created = cli(args.btcli[0], "subnet", "create")
    n = created["data"]["netuid"]
    print("Verifying published owner reads and refusals on upstream subnet", n, flush=True)
    fields = {"max_weights_limit": "MaxWeightsLimit", "weights_rate_limit": "WeightsSetRateLimit"}
    observed = []
    for exe in args.btcli:
        v = command(exe, "--version")
        for name, field in fields.items():
            read = cli(exe, "sudo", "get", "--netuid", n, "--name", name)
            assert read["owner_settable"] is False and read["value"] == query(field, n), read
            nonce = rpc("system_accountNextIndex", owner)
            refused = cli(exe, "sudo", "set", "--netuid", n, "--name", name, "--value", 7, succeed=False)
            assert "owner-unsettable" in json.dumps(refused) or "not owner" in json.dumps(refused), refused
            assert rpc("system_accountNextIndex", owner) == nonce
            observed.append(dict(cli=v, name=name, read=read, refused=refused, unchangedNonce=nonce))
    setter = "AdminUtils.sudo_set_weights_set_rate_limit"

    def set_rate(value, sudo=False, succeed=True):
        opts = ["--sudo"] if sudo else []
        return cli(args.btcli[0], "call", setter, "--args",
                   json.dumps(dict(netuid=n, weights_set_rate_limit=value)), *opts, succeed=succeed)

    old = query(fields["weights_rate_limit"], n)
    denied = set_rate(7, succeed=False)
    assert "badorigin" in json.dumps(denied).lower().replace(" ", "") and query(fields["weights_rate_limit"], n) == old, denied
    extremes = []
    for target in (2**64 - 1, 0):
        tx = set_rate(target, sudo=True)
        index = tx.get("extrinsic_id") or tx.get("data", {}).get("extrinsic_id")
        height = int(index.split("-")[0])
        before = query(fields["weights_rate_limit"], n, height-1)
        actual = query(fields["weights_rate_limit"], n, height)
        assert actual == target and before == old
        extremes.append(dict(value=target, before=before, atInclusion=actual, receipt=tx, height=height))
        old = actual
    head = rpc("chain_getFinalizedHead")
    return dict(image=IMAGE, runtimeCodeHash=rpc("state_getStorageHash", "0x3a636f6465", head),
                spec=rpc("state_getRuntimeVersion", head)["specVersion"], netuid=n,
                ownerRegistered=created, readsAndRefusals=observed, ownerRawRateRejection=denied, rootRawRate=extremes)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--btcli", action="append", required=True, help="Repeat to compare released clients")
    parser.add_argument("--sdk-python", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-bt-limits-") as tmp:
        with official_node(Path(tmp).name) as port:
            result = exercise(args, Path(tmp) / "wallets", port)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(f"Verified {len(result['readsAndRefusals'])} owner checks and two root writes. {args.output}")
