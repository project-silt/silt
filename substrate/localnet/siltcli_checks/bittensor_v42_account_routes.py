"""Exercise the stock wallet, configuration and subnet read routes with temporary state and loopback RPC."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
from bittensor_delegated_payout import Reference
from bittensor_reference import official_node

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def exercise(ref, output):
    ref.on_chain(created := ref.command("owner", "subnet", "create"))
    n = ref.n = created["data"]["netuid"]
    ref.on_chain(ref.net("owner", "sudo", "start"))
    tree = json.loads((BASE / "silt42-cli-trees.json").read_bytes())["btcli"]
    handlers = {r["path"]: r["handler"] for r in tree}

    def aliases(name):
        return sorted(p for p in handlers if handlers[p] == handlers[name])

    env = {k: v for k, v in os.environ.items() if not k.startswith(("BT_", "BITTENSOR_"))}
    env.update(
        HOME=str(ref.home),
        XDG_CONFIG_HOME=str(ref.home / "config"),
        XDG_DATA_HOME=str(ref.home / "data"),
    )
    result = {k: ref.report[k] for k in ("spec", "genesis", "runtimeCodeHash", "cli", "image")}
    result.update(netuid=n, commands={})
    rows = result["commands"]
    hot, cold = ref.hot("owner"), ref.keys["owner"][0].ss58_address
    net = ["--netuid", str(n)]

    def run(path, args, kind):
        words = [*path.split(), *args]
        proc = subprocess.run(
            [ref.cli, *words, *ref.base, "--wallet", "owner", "--json"],
            capture_output=True,
            text=True,
            env=env,
            stdin=subprocess.DEVNULL,
            timeout=65,
        )
        val = json.loads(proc.stdout or proc.stderr)
        if proc.returncode or isinstance(val, dict) and val.get("error"):
            assert isinstance(val, dict) and isinstance(val.get("error"), (dict, str)), (path, val)
            return dict(command=words, kind="refusal", reason=str(val["error"])), val
        encoded = json.dumps(val, separators=(",", ":"), sort_keys=True)
        row = dict(command=words, kind=kind, outputSha256=hashlib.sha256(encoded.encode()).hexdigest())
        if len(encoded) < 1900:
            row["result"] = val
        return row, val

    def local(path, args):
        row, val = run(path, args, "local")
        assert row["kind"] == "local", (path, val)
        rows[path] = row
        return val

    def checkpoint():
        output.write_text(json.dumps(result, indent=2) + "\n")

    opts = [
        ("wallet balance", [cold]),
        ("wallet overview", net),
        ("wallet get-identity", ["--coldkey", cold]),
        ("wallet swap-check", ["--coldkey", cold]),
        ("stake list", []),
        ("stake auto", ["--coldkey", cold]),
        ("stake child get", [*net, "--hotkey", hot]),
        ("subnet hparams", [str(n)]),
        ("subnet emission show", net),
        ("sudo get-take", ["--hotkey", hot]),
        ("conviction list", net),
        ("conviction show", net),
        ("root list", ["--mine"]),
        ("gamma show", [*net, "--hotkey", hot]),
        ("gamma list", []),
        ("cr list", []),
        ("commitment price", net),
        ("commitment show", [*net, "--hotkey", hot]),
        ("collateral list", net),
        ("collateral show", [*net, "--hotkey", hot]),
        ("proxy list", ["--coldkey", cold]),
        ("service list", net),
        ("wallet list", []),
        ("config get", []),
        ("config path", []),
        ("multisig list", []),
        ("misc convert", ["1"]),
    ]
    jobs = [
        (
            p,
            a,
            "local"
            if name in ("wallet list", "config path", "config get", "multisig list", "misc convert")
            else "read",
        )
        for name, a in opts
        for p in aliases(name)
    ]
    result["firstFinalized"] = ref.height()
    with ThreadPoolExecutor(max_workers=3) as pool:
        for path, row in pool.map(lambda job: (job[0], run(*job)[0]), jobs):
            rows[path] = row
    checkpoint()
    for setter, getter, unsetter in zip(
        aliases("config set"), aliases("config get"), aliases("config unset"), strict=True
    ):
        endpoint = ref.base[1]
        local(setter, ["network", endpoint])
        assert endpoint in json.dumps(local(getter, ["network"]))
        local(unsetter, ["network"])
    for i, (add, show, ls, remove) in enumerate(
        zip(*[aliases("addr " + v) for v in ("add", "show", "list", "remove")], strict=True)
    ):
        name = "fixture" + str(i)
        local(add, [name, cold])
        assert cold in json.dumps(local(show, [name]))
        assert name in json.dumps(local(ls, []))
        local(remove, [name])
        assert name not in json.dumps(local(ls, []))
    for sign, verify in zip(aliases("wallet sign"), aliases("wallet verify"), strict=True):
        msg = "private spec499 wallet proof"
        signed = local(sign, ["--message", msg])
        signature = signed.get("signature") or signed["signed_message"]
        checked = local(
            verify,
            ["--message", msg, "--signature", signature, "--ss58", cold, "--crypto-type", "sr25519"],
        )
        assert checked["valid"] is True
    for i, path in enumerate(aliases("addr save")):
        name = "saved" + str(i)
        local(path, [name, cold])
        assert cold in json.dumps(local("addresses show", [name]))
    for path in aliases("config clear"):
        local("config set", ["network", ref.base[1]])
        local(path, [])
        assert ref.base[1] not in json.dumps(local("config get", []))
    for path in aliases("stake wizard"):
        assert "move" in local(path, [])
    for path in aliases("wallet history"):
        row, value = run(path, ["--coldkey", cold], "read")
        assert row["kind"] == "refusal" and "only tracks mainnet" in str(value)
        rows[path] = row
    result["lastFinalized"] = ref.height()
    checkpoint()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    with (
        tempfile.TemporaryDirectory() as folder,
        official_node("bt-local-account-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(folder), args.btcli), args.output)
