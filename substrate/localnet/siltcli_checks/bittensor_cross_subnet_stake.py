"""Measure official cross-subnet stake movement and exit on a private spec-499 node."""

import argparse
import json
from pathlib import Path
import tempfile
from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import signed_events
from bittensor_payout import position
from bittensor_preview_inclusion import comparison_node


def exercise(ref):
    ref.config("unfreeze", "sudo_set_admin_freeze_window", window=0)
    ids = []
    for label in ("A", "B"):
        tx = ref.once(
            "create" + label, lambda: ref.command("owner", "subnet", "create")
        )
        ref.n = tx["data"]["netuid"]
        ids.append(ref.n)
        ref.config(
            "trading" + label,
            "sudo_set_subtoken_enabled",
            netuid=ref.n,
            subtoken_enabled=True,
        )
    src, dst = ids
    assert src and dst and src != dst
    for who in ("first", "second", "miner"):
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
    ref.once("enrollDestination", lambda: ref.ensure_uid("miner", 1))
    origin, target = ref.hot("owner"), ref.hot("miner")
    ref.once(
        "fundOriginPosition",
        lambda: ref.command(
            "first",
            "stake",
            "add",
            "--netuid",
            src,
            "--hotkey",
            origin,
            "--amount-tao",
            "4",
            "--no-mev-shield",
        ),
    )
    cases = {}

    def snapshot(height):
        block = ref.rpc("chain_getBlockHash", height)
        rows = {}
        for who in ("first", "second"):
            cold = ref.keys[who][0].ss58_address
            acc = ref.st.query(("System", "Account"), [cold], block=height)
            rows[who] = {
                "free": acc["data"]["free"],
                "nonce": acc["nonce"],
                "source": position(ref.rpc, src, origin, cold, block),
                "targetSameKey": position(ref.rpc, dst, origin, cold, block),
                "targetNewKey": position(ref.rpc, dst, target, cold, block),
                "rootOwnerKey": position(ref.rpc, 0, origin, cold, block),
            }
        return {"height": height, "block": block, "accounts": rows}

    def capture(label, who, args):
        def run():
            h = ref.height()
            tx = ref.command(who, *args, "--no-mev-shield", ok=None)
            if not tx.get("block_hash"):
                return dict(
                    command=args,
                    tx=tx,
                    before=snapshot(h),
                    after=snapshot(ref.height()),
                    feeRao=0,
                )
            at, events, fee = signed_events(ref, tx)
            assert fee > 0
            index = int(tx["extrinsic_id"].split("-")[1])
            block = ref.st._call(
                ref.st._client._substrate.get_block(block_hash=tx["block_hash"])
            )
            call = block["extrinsics"][index]["call"]
            state = dict(
                command=args,
                tx=tx,
                dispatch=call,
                before=snapshot(at - 1),
                after=snapshot(at),
                feeRao=fee,
                events=events,
            )
            assert (
                state["after"]["accounts"][who]["nonce"]
                == state["before"]["accounts"][who]["nonce"] + 1
            )
            return state

        cases[label] = ref.once(label, run)
        return cases[label]

    move = [
        "stake",
        "move",
        "--origin-hotkey",
        origin,
        "--dest-hotkey",
        target,
        "--origin-netuid",
        src,
        "--dest-netuid",
        dst,
        "--amount-alpha",
        "0.2",
    ]
    swap = [
        "stake",
        "swap",
        "--hotkey",
        origin,
        "--origin-netuid",
        src,
        "--dest-netuid",
        dst,
        "--amount-alpha",
        "0.15",
    ]
    transfer = [
        "stake",
        "transfer",
        "--hotkey",
        origin,
        "--dest-coldkey",
        ref.keys["second"][0].ss58_address,
        "--origin-netuid",
        src,
        "--dest-netuid",
        dst,
        "--amount-alpha",
        "0.12",
    ]

    def establish(label, args, amount, who, field):
        row = capture(label, "first", args)
        assert row["tx"]["success"], row["tx"]
        a, b = (row[k]["accounts"] for k in ("before", "after"))
        assert a["first"]["source"] - b["first"]["source"] == amount, (label, a, b)
        assert (
            b[who][field] > a[who][field]
            and a["first"]["free"] - b["first"]["free"] == row["feeRao"]
        )

    failed = capture("unbackedMove", "second", move)
    assert (
        not failed["tx"].get("success")
        and failed["before"]["accounts"]["second"]["source"]
        == failed["after"]["accounts"]["second"]["source"]
        == 0
    )
    establish("crossMove", move, 200_000_000, "first", "targetNewKey")
    establish("crossSwap", swap, 150_000_000, "first", "targetSameKey")
    establish("crossTransfer", transfer, 120_000_000, "second", "targetSameKey")
    exit_args = [
        "stake",
        "remove",
        "--netuid",
        dst,
        "--hotkey",
        origin,
        "--amount-alpha",
        "all",
    ]
    result = capture("recipientExit", "second", exit_args)
    before, after = (result[k]["accounts"]["second"] for k in ("before", "after"))
    assert (
        result["tx"]["success"]
        and before["targetSameKey"] > 0
        and after["targetSameKey"] == 0
        and after["free"] > before["free"]
    )
    empty = capture("recipientEmptyExit", "second", exit_args)
    assert (
        not empty["tx"].get("success")
        and empty["after"]["accounts"]["second"]["targetSameKey"] == 0
    )
    bulk = capture(
        "bulkExit",
        "first",
        ["stake", "remove", "--all", "--all-positions", "--include-small"],
    )
    assert bulk["tx"].get("success") and bulk["feeRao"] > 0, bulk["tx"]
    original, final = (bulk[k]["accounts"]["first"] for k in ("before", "after"))
    assert final["free"] > original["free"] and all(
        original[k] and not final[k]
        for k in ("source", "targetSameKey", "targetNewKey")
    )
    claim = capture(
        "emptyValidatorRootClaim",
        "second",
        ["tx", "claim-root-with-hotkey", "--hotkey", origin],
    )
    assert (
        claim["before"]["accounts"]["second"]["rootOwnerKey"]
        == claim["after"]["accounts"]["second"]["rootOwnerKey"]
        == 0
    )
    expected = {
        "unbackedMove": "move_stake_limit",
        "crossMove": "move_stake_limit",
        "crossSwap": "swap_stake_limit",
        "crossTransfer": "transfer_stake",
        "recipientExit": "remove_stake_limit",
        "bulkExit": "batch_all",
        "emptyValidatorRootClaim": "claim_root_with_hotkey",
    }
    for label, function in expected.items():
        row = cases[label]
        assert row["dispatch"]["call_function"] == function
        assert row["dispatch"]["call_module"] == (
            "Utility" if label == "bulkExit" else "SubtensorModule"
        )
    inner = bulk["dispatch"]["call_args"][0]["value"]
    assert len(inner) == 3 and all(
        call["call_function"] == "remove_stake_limit" for call in inner
    )
    assert claim["tx"]["success"] and claim["feeRao"] > 0
    assert (
        claim["before"]["accounts"]["second"]["free"]
        - claim["after"]["accounts"]["second"]["free"]
        == claim["feeRao"]
    )
    assert (
        empty["feeRao"] == 0
        and empty["before"]["accounts"]["second"]
        == empty["after"]["accounts"]["second"]
    )
    return {
        "scenario": "Private cross-subnet stake movement and recipient exit",
        **{
            k: ref.report[k]
            for k in ("genesis", "image", "spec", "runtimeCodeHash", "cli", "accounts")
        },
        "sourceNetuid": src,
        "targetNetuid": dst,
        "cases": cases,
        "setup": {k: v for k, v in ref.report["operations"].items() if k not in cases},
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("btcli", "output", "home"):
        parser.add_argument("--" + key, type=Path, required=key != "home")
    parser.add_argument("--port", type=int)
    a = parser.parse_args()
    if bool(a.home) != bool(a.port):
        parser.error("resuming a running private node requires both --home and --port")
    if a.port:
        report = exercise(Reference(a.port, a.home, a.btcli))
    else:
        with tempfile.TemporaryDirectory(prefix="silt-bt-cross-") as tmp:
            with comparison_node(Path(tmp)) as port:
                report = exercise(Reference(port, Path(tmp), a.btcli))
    a.output.write_text(json.dumps(report, indent=2) + "\n")
