"""Verify each installed grade and delegate command spelling on the private stock chain."""

import argparse
import json
from pathlib import Path
import secrets
import tempfile
import time

from bittensor_delegated_payout import Reference
from bittensor_reference import official_node
from bittensor_v42_partials import receipt, setup

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def exercise(ref, out):
    n = setup(ref)
    tree = json.loads((BASE / "silt42-cli-trees.json").read_bytes())["btcli"]

    def aliases(canon):
        h = next(r["handler"] for r in tree if r["path"] == canon)
        return [r["path"] for r in tree if r["handler"] == h]

    report = {k: ref.report[k] for k in ("spec", "genesis", "runtimeCodeHash", "image", "cli")}
    report.update(netuid=n, commands={})

    def send(path, args, probe, want):
        for _ in range(10):
            tx = ref.command("owner", *path.split(), *args, ok=None)
            err = tx.get("error", {})
            if (
                tx.get("extrinsic_id")
                or not isinstance(err, dict)
                or err.get("name") not in ("BadProof", "AncientBirthBlock")
            ):
                break
            time.sleep(0.5)
        if not tx.get("extrinsic_id"):
            raise ValueError((path, tx))
        row = receipt(ref, tx)
        after = probe(row["height"])
        assert row["success"] and after == want, (path, tx, after, want)
        report["commands"][path] = dict(command=[*path.split(), *args], after=after, **row)
        out.write_text(json.dumps(report, indent=2) + "\n")

    net = ["--netuid", str(n)]

    def grant(h):
        return ref.st.at(h).read(
            "mech_weight_delegate", netuid=n, mechid=0, hotkey_ss58=ref.hot("owner")
        )

    setters = aliases("weights delegate set")
    clears = aliases("weights delegate clear")
    for i, path in enumerate(setters + aliases("tx set-mech-weight-delegate")):
        delegate = ref.hot("miner" if i % 2 == 0 else "validator")
        send(path, [*net, "--delegate", delegate], grant, delegate)
    for i, path in enumerate(clears):
        if i:
            delegate = ref.hot("validator")
            tx = ref.net("owner", "weights", "delegate", "set", "--delegate", delegate)
            ref.on_chain(tx)
        send(path, net, grant, None)
    for path in aliases("weights set") + aliases("tx set-weights"):
        args = [
            *net,
            "--uids",
            "[0]" if path.startswith("tx ") else "0",
            "--weights",
            "[1]" if path.startswith("tx ") else "1",
        ]
        send(path, args, lambda h: [list(x) for x in ref.read("Weights", n, 0, at=h)], [[0, 65535]])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    with (
        tempfile.TemporaryDirectory() as tmp,
        official_node("bt-v42-grade-alias-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(tmp), a.btcli), a.output)
