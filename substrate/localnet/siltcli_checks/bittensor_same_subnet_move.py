"""Capture official local spec-499 metadata and move a backer's stake between two hotkeys."""

import argparse
import gzip
import hashlib
import json
import tempfile
from pathlib import Path

from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import signed_events
from bittensor_payout import position
from bittensor_preview_inclusion import comparison_node


def exercise(ref, metadata):
    h = ref.height()
    b = ref.rpc("chain_getBlockHash", h)
    raw = bytes.fromhex(
        ref.rpc("state_call", "Metadata_metadata_at_version", "0x0f000000", b)[2:]
    )
    metadata.write_bytes(gzip.compress(raw, mtime=0))
    header = {
        "genesis": ref.genesis,
        "block": b,
        "height": h,
        "codeHash": ref.report["runtimeCodeHash"],
        "spec": ref.report["spec"],
        "wrappedMetadataSha256": hashlib.sha256(raw).hexdigest(),
    }
    (metadata.parent / "local499-anchor.json").write_text(
        json.dumps(header, indent=2) + "\n"
    )
    ref.n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))[
        "data"
    ]["netuid"]
    n = ref.n
    ref.config("unfreeze", "sudo_set_admin_freeze_window", window=0)
    ref.config("trading", "sudo_set_subtoken_enabled", netuid=n, subtoken_enabled=True)
    for who in ("first", "miner", "second"):
        ref.once(
            "fund-" + who,
            lambda who=who: ref.command(
                "owner",
                "wallet",
                "transfer",
                "--dest",
                ref.keys[who][0].ss58_address,
                "--amount",
                "100",
            ),
        )
    ref.once("enrollSecondHotkey", lambda: ref.ensure_uid("miner", 1))
    ref.once(
        "seedOriginStake",
        lambda: ref.command(
            "first",
            "stake",
            "add",
            "--netuid",
            n,
            "--hotkey",
            ref.hot("owner"),
            "--amount-tao",
            "2",
            "--no-mev-shield",
        ),
    )

    def snap(who, at):
        block = ref.rpc("chain_getBlockHash", at)
        cold = ref.keys[who][0].ss58_address
        acc = ref.st.query(("System", "Account"), [cold], block=at)
        return {
            "height": at,
            "block": block,
            "free": acc["data"]["free"],
            "nonce": acc["nonce"],
            "originAlpha": position(ref.rpc, n, ref.hot("owner"), cold, block),
            "destinationAlpha": position(ref.rpc, n, ref.hot("miner"), cold, block),
            "spot": ref.st.at(at).read("alpha_price", netuid=n)["price_rao"],
        }

    def move(who, amount):
        args = [
            "stake",
            "move",
            "--origin-hotkey",
            ref.hot("owner"),
            "--dest-hotkey",
            ref.hot("miner"),
            "--netuid",
            n,
            "--amount-alpha",
            amount,
            "--no-mev-shield",
        ]
        before = ref.height()
        tx = ref.command(who, *args, ok=None)
        if not tx.get("block_hash"):
            end = ref.height()
            return {
                "command": args,
                "tx": tx,
                "before": snap(who, before),
                "after": snap(who, end),
                "feeRao": 0,
                "observation": "no inclusion",
            }
        at, events, fee = signed_events(ref, tx)
        return {
            "command": args,
            "tx": tx,
            "events": events,
            "before": snap(who, at - 1),
            "after": snap(who, at),
            "feeRao": fee,
        }

    cases = {}
    for label, who, amount in [
        ("partial", "first", "0.1"),
        ("unbacked", "second", "0.1"),
        ("remainder", "first", "all"),
    ]:
        row = ref.once(label, lambda who=who, amount=amount: move(who, amount))
        cases[label] = row
        if label != "unbacked":
            before, after = row["before"], row["after"]
            expected = 100_000_000 if label == "partial" else before["originAlpha"]
            assert (
                row["tx"]["success"]
                and before["originAlpha"] - after["originAlpha"] == expected
            )
            assert (
                after["destinationAlpha"] - before["destinationAlpha"] == expected
                and row["feeRao"] > 0
            )
        else:
            assert (
                not row["tx"]["success"]
                and row["tx"]["error"]["name"] == "NotEnoughStakeToWithdraw"
            )
            assert (
                row["after"]["destinationAlpha"] == row["before"]["destinationAlpha"]
                and row["feeRao"] > 0
            )
    assert cases["remainder"]["after"]["originAlpha"] == 0
    return {
        "metadata": header,
        "cli": ref.report["cli"],
        "netuid": n,
        "accounts": ref.report["accounts"],
        "cases": cases,
        "setup": ref.report["operations"]["enrollSecondHotkey"],
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--metadata", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-bt-move-") as tmp:
        home = Path(tmp)
        with comparison_node(home) as port:
            r = Reference(port, home, a.btcli)
            result = exercise(r, a.metadata)
            a.output.write_text(json.dumps(result, indent=2) + "\n")
