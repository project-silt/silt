"""Compare private v38 cross-subnet CLI admissions, funded conversion and coldkey handoff."""

import argparse
from decimal import Decimal
import json
import os
from pathlib import Path
import subprocess

from private_worker_payout import connect, ROOT, V38_CODE
from v37_stake_identity_edges import (
    ASSET,
    SYMBOL,
    finish,
    paid,
    registered_subnet,
    require,
    save,
    wait_for,
)
from worker_recovery.run import activate_candidate

DEST = "BRIDGE"
TARGET = list(DEST.encode())
FEE = 100_000


def exercise(network, home, wallet, executable, wasm):
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    meta, chain = connect(network, wallet)
    upgrade = activate_candidate(chain, meta, wasm, home)
    fx = registered_subnet(
        network,
        home,
        wallet,
        executable,
        "v38 cross-subnet stake route",
        expected_versions=(38,),
    )
    _, at = chain.head()
    require(
        chain.call("state_getStorageHash", "0x3a636f6465", at) == V38_CODE
        and chain.query("Supply", at)["fee"] == FEE,
        "expected the pinned private v38 fee candidate",
    )
    fx.report.setdefault(
        "genesisRuntimeCode",
        chain.call("state_getStorageHash", "0x3a636f6465", chain.genesis),
    )
    fx.report.update(runtimeCode=V38_CODE, upgrade=upgrade)
    cases = fx.report["cases"]
    if "destinationOwner" not in fx.report["funding"]:
        amount = (
            int(fx.cli("owner", "subnet", "create-cost")["burn_grains"]) + 100_000_000
        )

        def budgets():
            block = chain.head()[1]
            return {
                v: chain.query(
                    {
                        "Account": {
                            "account": list(bytes.fromhex(meta["nodes"][v]["account"]))
                        }
                    },
                    block,
                )["free"]
                for v in ("v1", "v2", "v3", "v4")
            }

        available = wait_for(
            budgets,
            lambda rows: max(rows.values()) >= amount + FEE,
            "fund second subnet",
        )
        role = max(available, key=available.get)
        value = subprocess.check_output(
            [
                ROOT / "silt-testnet",
                "cli",
                "--node",
                role,
                "--",
                "--json",
                "transfer",
                str(Decimal(amount) / 10**9),
                "--to",
                fx.address("owner"),
                "--yes",
            ],
            env=dict(os.environ, SILT_TESTNET_HOME=str(network)),
            timeout=180,
        )
        sent = json.loads(value)
        require(
            sent["finalized"] and sent["receipt"]["error"] is None,
            "destination funding failed",
        )
        fx.report["funding"]["destinationOwner"] = {
            "amount": amount,
            "sponsor": role,
            "block": sent["block"],
            "extrinsicHash": sent["extrinsic_hash"],
        }
        save(fx.checkpoint, fx.report)
    fx.command(
        "createDestination",
        "owner",
        "subnet",
        "create",
        DEST,
        "--mode",
        "Yuma",
        "--tempo",
        12,
        "--permits",
        1,
        "--lot-grains",
        1000,
    )
    dest = chain.query({"Netuid": {"asset": TARGET}})
    require(dest == 2 and fx.uid == 1, "two distinct subnets required")
    fx.command(
        "registerDestinationMiner", "miner", "subnet", "register", "--netuid", dest
    )
    fx.command("activateDestination", "owner", "sudo", "start", "--netuid", dest)
    op = chain.query({"Neurons": {"asset": TARGET}})[1]["account"]

    def snapshot(at):
        positions = {}
        for label, asset, validator in (
            ("source", ASSET, fx.operator),
            ("destination", TARGET, op),
        ):
            item = {}
            for role in ("trader", "entrant"):
                pos = chain.query(
                    {
                        "SubnetPosition": {
                            "asset": asset,
                            "validator": validator,
                            "holder": fx.identity(role),
                        }
                    },
                    at,
                )
                holding = chain.query(
                    {"Holding": {"asset": asset, "account": fx.identity(role)}}, at
                )
                item[role] = {
                    "redeemable": pos["stake"],
                    "shares": pos["shares"],
                    "deposited": pos["deposited"],
                    "withdrawn": pos["withdrawn"],
                    "liquid": holding["balance"],
                }
            positions[label] = item
        return positions

    def balance(asset):
        return chain.query(
            {"Holding": {"asset": asset, "account": fx.identity("owner")}}
        )["balance"]

    hot = fx.address("miner/default")
    wait_for(
        lambda: balance(ASSET), lambda v: v >= 8_000_000, "origin alpha for funded ask"
    )
    fx.signed(
        "fundOriginAsk",
        "owner",
        paid("Market", "PassiveSell", asset=ASSET, quantity=8_000_000, price=1000),
    )
    fx.command(
        "buyOrigin",
        "trader",
        "stake",
        "add",
        "--netuid",
        fx.uid,
        "--hotkey",
        hot,
        "--amount",
        "0.008",
        observe=snapshot,
    )

    def missing(label, role, args, expected):
        if label in cases:
            return
        before_h, before_b = chain.head()
        before = fx.native(role, before_b)
        run = subprocess.run(
            [
                str(x)
                for x in (
                    executable,
                    "--json",
                    "--home",
                    home / "wallets",
                    "--rpc",
                    meta["endpoint"],
                    "--genesis",
                    chain.genesis,
                    "--wallet-bin",
                    wallet,
                    "--account",
                    role,
                    *args,
                    "--yes",
                )
            ],
            capture_output=True,
            text=True,
            timeout=80,
        )
        height, block = chain.head()
        after = fx.native(role, block)
        message = (run.stderr or run.stdout).strip().splitlines()[-1]
        require(
            run.returncode == 2
            and expected in message
            and all(before[k] == after[k] for k in ("free", "nonce")),
            "unexpected command disposition: " + message,
        )
        cases[label] = dict(
            command=args,
            stage="parser refusal",
            reason=message,
            exit=run.returncode,
            signer=role,
            fee=0,
            before={k: before[k] for k in ("free", "nonce")},
            after={k: after[k] for k in ("free", "nonce")},
            beforeHeight=before_h,
            beforeBlock=before_b,
            afterHeight=height,
            afterBlock=block,
        )
        save(fx.checkpoint, fx.report)

    missing(
        "crossMove",
        "trader",
        [
            "stake",
            "move",
            "--origin-netuid",
            fx.uid,
            "--dest-netuid",
            dest,
            "--origin-hotkey",
            hot,
            "--dest-hotkey",
            hot,
            "--amount-alpha",
            "0.002",
        ],
        "same subnet",
    )
    missing(
        "crossSwap",
        "trader",
        [
            "stake",
            "swap",
            "--origin-netuid",
            fx.uid,
            "--dest-netuid",
            dest,
            "--hotkey",
            hot,
            "--amount-alpha",
            "0.002",
        ],
        "invalid choice",
    )
    missing(
        "crossTransfer",
        "trader",
        [
            "stake",
            "transfer",
            "--origin-netuid",
            fx.uid,
            "--dest-netuid",
            dest,
            "--hotkey",
            hot,
            "--dest-coldkey",
            fx.address("entrant"),
            "--amount-alpha",
            "0.002",
        ],
        "invalid choice",
    )
    fx.signed(
        "fundOriginBid",
        "owner",
        paid("Market", "PassiveBuy", asset=ASSET, quantity=4_000_000, price=1000),
    )
    sold = fx.command(
        "sellSource",
        "trader",
        "subnet",
        "withdraw-sell",
        SYMBOL,
        hot,
        "0.004",
        "--min-price",
        "1000",
        observe=snapshot,
    )
    require(
        sold["after"]["free"] - sold["before"]["free"] == 4_000_000 - FEE
        and int(sold["stateAfter"]["source"]["trader"]["withdrawn"])
        - int(sold["stateBefore"]["source"]["trader"]["withdrawn"])
        == 4_000_000,
        "source sale did not release the expected net proceeds",
    )
    fx.refuse(
        "missingDestinationAsk",
        "trader",
        "stake",
        "add",
        "--netuid",
        dest,
        "--hotkey",
        hot,
        "--amount",
        "0.003",
    )
    wait_for(
        lambda: balance(TARGET),
        lambda v: v >= 3_000_000,
        "destination alpha for funded ask",
    )
    fx.signed(
        "fundDestinationAsk",
        "owner",
        paid("Market", "PassiveSell", asset=TARGET, quantity=3_000_000, price=1000),
    )
    bought = fx.command(
        "buyDestination",
        "trader",
        "stake",
        "add",
        "--netuid",
        dest,
        "--hotkey",
        hot,
        "--amount",
        "0.003",
        observe=snapshot,
    )
    require(
        bought["before"]["free"] - bought["after"]["free"] == 3_000_000 + FEE
        and int(bought["stateAfter"]["destination"]["trader"]["deposited"])
        == 3_000_000,
        "bad destination purchase",
    )
    withdrew = fx.command(
        "withdrawForHandoff",
        "trader",
        "subnet",
        "withdraw",
        DEST,
        hot,
        "0.001",
        observe=snapshot,
    )
    moved = fx.command(
        "sendAlpha",
        "trader",
        "subnet",
        "transfer-alpha",
        DEST,
        "0.001",
        "--to",
        fx.address("entrant"),
        observe=snapshot,
    )
    require(
        withdrew["stateAfter"]["destination"]["trader"]["liquid"]
        - withdrew["stateBefore"]["destination"]["trader"]["liquid"]
        == 1_000_000
        and moved["stateAfter"]["destination"]["entrant"]["liquid"]
        - moved["stateBefore"]["destination"]["entrant"]["liquid"]
        == 1_000_000,
        "wrong holder transfer",
    )
    fx.command(
        "recipientRestake",
        "entrant",
        "subnet",
        "stake",
        DEST,
        hot,
        "0.001",
        observe=snapshot,
    )
    fx.signed(
        "fundDestinationBid",
        "owner",
        paid("Market", "PassiveBuy", asset=TARGET, quantity=2_000_000, price=1000),
    )
    sold = fx.command(
        "recipientSale",
        "entrant",
        "stake",
        "remove",
        "--netuid",
        dest,
        "--hotkey",
        hot,
        "--all",
        observe=snapshot,
    )
    delta = int(sold["stateAfter"]["destination"]["entrant"]["withdrawn"]) - int(
        sold["stateBefore"]["destination"]["entrant"]["withdrawn"]
    )
    require(
        delta > 0 and sold["after"]["free"] - sold["before"]["free"] == delta - FEE,
        "bad receiving wallet net proceeds",
    )
    last = sold
    if sold["stateAfter"]["destination"]["entrant"]["redeemable"]:
        last = fx.command(
            "recipientDust",
            "entrant",
            "subnet",
            "withdraw",
            DEST,
            hot,
            "all",
            observe=snapshot,
        )
    require(
        last["stateAfter"]["destination"]["entrant"]["redeemable"] == 0,
        "recipient source not exhausted",
    )
    fx.refuse(
        "recipientEmptyExit",
        "entrant",
        "stake",
        "remove",
        "--netuid",
        dest,
        "--hotkey",
        hot,
        "--all",
    )
    missing(
        "bulkExit",
        "trader",
        ["stake", "remove", "--all", "--all-positions"],
        "unrecognized arguments",
    )
    fx.command(
        "exitOriginInKind",
        "trader",
        "subnet",
        "withdraw",
        SYMBOL,
        hot,
        "all",
        observe=snapshot,
    )
    last = fx.command(
        "exitDestinationInKind",
        "trader",
        "subnet",
        "withdraw",
        DEST,
        hot,
        "all",
        observe=snapshot,
    )
    require(
        all(
            last["stateAfter"][k]["trader"]["redeemable"] == 0
            and last["stateAfter"][k]["trader"]["liquid"] > 0
            for k in ("source", "destination")
        ),
        "both separately settled positions should be liquid in their own unit",
    )
    fx.refuse("emptyNativeClaim", "trader", "stake", "withdraw")
    require(
        all(
            v.get("fee") == FEE
            for v in cases.values()
            if v["stage"] == "finalized dispatch"
        ),
        "unexpected per-leg fee",
    )
    fx.report.update(sourceNetuid=fx.uid, targetNetuid=dest)
    return finish(fx, last, home)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for k in ("network", "home", "wallet", "cli", "private-fee-v38", "output"):
        p.add_argument("--" + k, type=Path, required=True)
    a = p.parse_args()
    save(
        a.output,
        exercise(
            a.network.resolve(),
            a.home.resolve(),
            a.wallet.resolve(),
            a.cli.resolve(),
            a.private_fee_v38.resolve(),
        ),
    )
