"""Check public btcli spellings with real private money, stake and subnet identity changes."""

import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

from bittensor_delegated_payout import Reference
from bittensor_payout import position
from bittensor_reference import official_node
from bittensor_v42_partials import receipt

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def exercise(ref, output):
    tree = json.loads((BASE / "silt42-cli-trees.json").read_text())["btcli"]
    bypath = {r["path"]: r for r in tree}

    def aliases(name):
        return [r["path"] for r in tree if r["handler"] == bypath[name]["handler"]]

    report = {k: ref.report[k] for k in ("spec", "genesis", "image", "runtimeCodeHash", "cli")}
    rows = report["commands"] = {}

    def write(path, words, check):
        for _ in range(10):
            tx = ref.command("owner", *path.split(), *words, ok=None)
            error = tx.get("error", {})
            if (
                tx.get("extrinsic_id")
                or not isinstance(error, dict)
                or error.get("name") not in ("BadProof", "AncientBirthBlock")
            ):
                break
            time.sleep(0.4)
        assert tx.get("success"), (path, tx)
        row = receipt(ref, tx)
        before, after = check(row["height"])
        rows[path] = dict(command=[*path.split(), *words], before=before, after=after, **row)
        output.write_text(json.dumps(report, indent=2) + "\n")
        return tx

    recipient = ref.keys["first"][0].ss58_address

    def free(h):
        a, b = [
            ref.st.query(("System", "Account"), [recipient], block=i)["data"]["free"] for i in (h - 1, h)
        ]
        assert b - a == 10**8
        return a, b

    for path in aliases("wallet transfer") + ["tx transfer"]:
        write(path, ["--dest", recipient, "--amount-tao", "0.1"], free)

    tx = ref.command("owner", "subnet", "create")
    ref.on_chain(tx)
    ref.n = n = tx["data"]["netuid"]
    ref.on_chain(ref.net("owner", "sudo", "start"))
    report["netuid"] = n
    net = ["--netuid", str(n)]
    for i, path in enumerate(aliases("sudo set-identity") + aliases("tx set-subnet-identity")):
        name = "Flow" + str(i)

        def identity(h):
            a, b = [ref.st.at(j).read("subnet_identity", netuid=n) for j in (h - 1, h)]
            assert b["subnet_name"] == name and (not a or a["subnet_name"] != name)
            return a, b

        write(path, [*net, "--subnet-name" if path.startswith("tx ") else "--name", name], identity)
    hot, cold = ref.hot("owner"), ref.keys["owner"][0].ss58_address

    def stake(h):
        return [position(ref.rpc, n, hot, cold, ref.rpc("chain_getBlockHash", i)) for i in (h - 1, h)]

    for path in aliases("stake add"):
        write(path, [*net, "--hotkey", hot, "--amount-tao", "1", "--no-mev-shield"], stake)
        assert rows[path]["after"] > rows[path]["before"]
    for path in aliases("tx remove-stake"):
        write(path, [*net, "--hotkey", hot, "--amount-alpha", "0.01", "--no-mev-shield"], stake)
        assert rows[path]["before"] > rows[path]["after"]

    # Wallet and subnet reads with positional netuid flags where the real handler requires them.
    for canonical, args in (
        ("subnet show", [str(n)]),
        ("subnet burn-cost", [str(n)]),
        ("subnet create-cost", []),
        ("subnet price", net),
        ("wallet show", ["--offline"]),
        ("wallet registrations", []),
        ("wallet inspect", []),
        ("stake show", [*net, "--hotkey", hot, "--coldkey", cold]),
        ("sudo get", net),
        ("sudo mech count", net),
        ("sudo mech emissions", net),
    ):
        for path in aliases(canonical):
            cmd = [ref.cli, *path.split(), *args, *ref.base, "--wallet", "owner", "--json"]
            proc = subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=60,
                env={k: v for k, v in os.environ.items() if not k.startswith("BT_")},
            )
            data = json.loads(proc.stdout or proc.stderr)
            assert proc.returncode == 0 and not (isinstance(data, dict) and "error" in data), (
                path,
                data,
            )
            rows[path] = dict(
                command=[*path.split(), *args],
                kind="local" if "--offline" in args else "read",
                result=data,
            )
    output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    with (
        tempfile.TemporaryDirectory() as tmp,
        official_node("bt-v42-alias-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(tmp), a.btcli), a.output)
