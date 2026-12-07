"""Check whether a user can supply competing price ranges on the pinned Subtensor localnet."""

import argparse
import json
from pathlib import Path
import secrets
import tempfile

from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import signed_events, submit
from bittensor_reference import official_node


def exercise(ref):
    created = ref.command("owner", "subnet", "create")
    n = created["data"]["netuid"]
    ref.on_chain(created)
    signer = ref.keys["owner"][0].ss58_address
    rows = {}
    for call, args in (
        ("toggle_user_liquidity", dict(netuid=n, enable=True)),
        (
            "add_liquidity",
            dict(netuid=n, hotkey=ref.hot("owner"), tick_low=-100, tick_high=100, liquidity=10_000_000),
        ),
    ):
        tx = submit(ref, "owner", "Swap." + call, args)
        if not tx.get("extrinsic_id"):
            raise RuntimeError((call, tx))
        height, events, fee = signed_events(ref, tx)
        header = ref.rpc("chain_getHeader", tx["block_hash"])
        assert header["parentHash"] == ref.rpc("chain_getBlockHash", height - 1)

        def acct(block):
            return ref.st.query(("System", "Account"), [signer], block=block)

        before, after = acct(height - 1), acct(height)
        assert tx["success"] is False and tx["error"]["name"] == "Deprecated", tx
        assert int(before["nonce"]) + 1 == int(after["nonce"])
        rows[call] = dict(
            args=args,
            height=height,
            block=tx["block_hash"],
            extrinsic=tx["extrinsic_id"],
            error=tx["error"],
            feeRao=fee,
            nonceBefore=before["nonce"],
            nonceAfter=after["nonce"],
            events=events,
        )
    return dict(
        scope="Owner signed public swap calls on disposable localnet",
        genesis=ref.genesis,
        spec=ref.report["spec"],
        runtimeCode=ref.report["runtimeCodeHash"],
        image=ref.report["image"],
        btcli=ref.report["cli"],
        netuid=n,
        operations=rows,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--btcli", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with (
        tempfile.TemporaryDirectory(prefix="silt-reference-lp-") as directory,
        official_node("silt-range-check-" + secrets.token_hex(5)) as port,
    ):
        receipt = exercise(Reference(port, Path(directory), args.btcli.resolve()))
    args.output.write_text(json.dumps(receipt, indent=2) + "\n")
