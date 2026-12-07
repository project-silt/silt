"""Exercise the native two-hotkey move on a dedicated PQ private v37 launcher."""

import argparse
from pathlib import Path

from v37_stake_identity_edges import (
    ASSET,
    finish,
    paid,
    registered_subnet,
    require,
    save,
    wait_for,
)


def exercise(network, home, wallet, cli):
    fx = registered_subnet(
        network,
        home,
        wallet,
        cli,
        "v37 same-subnet stake move between registered hotkeys",
    )
    trader = fx.identity("trader")
    origin = fx.operator
    dest = fx.query("Neurons")[0]["account"]

    def positions(at):
        return {
            k: fx.query("SubnetPosition", at, holder=trader, validator=v)
            for k, v in [("origin", origin), ("destination", dest)]
        }

    wait_for(
        lambda: fx.query("Holding", account=fx.identity("owner"))["balance"],
        lambda b: b >= 20_000_000,
        "owner liquidity",
    )
    fx.signed(
        "fundedAsk",
        "owner",
        paid("Market", "PassiveSell", asset=ASSET, quantity=20_000_000, price=1000),
    )
    fx.command(
        "buyAndStake",
        "trader",
        "stake",
        "add",
        "--netuid",
        fx.uid,
        "--hotkey",
        fx.address("miner/default"),
        "--amount",
        "0.01",
        observe=positions,
    )
    args = [
        "stake",
        "move",
        "--origin-netuid",
        fx.uid,
        "--origin-hotkey",
        fx.address("miner/default"),
        "--dest-netuid",
        fx.uid,
        "--dest-hotkey",
        fx.address("owner/default"),
    ]
    moved = fx.command(
        "partial", "trader", *args, "--amount", "0.004", observe=positions
    )
    fx.refuse("unbacked", "entrant", *args, "--amount", "0.001")
    remainder = fx.command("remainder", "trader", *args, "--all", observe=positions)
    for label, tx in [("partial", moved), ("remainder", remainder)]:
        before, after = tx["stateBefore"], tx["stateAfter"]
        amount = 4_000_000 if label == "partial" else before["origin"]["stake"]
        source, destination = "origin", "destination"
        require(tx["error"] is None, "move dispatch failed")
        require(
            int(after[source]["withdrawn"]) - int(before[source]["withdrawn"])
            == amount,
            "wrong origin debit",
        )
        require(
            int(after[destination]["deposited"]) - int(before[destination]["deposited"])
            == amount,
            "wrong destination credit",
        )
        require(
            0
            <= before[destination]["stake"] + amount - after[destination]["stake"]
            <= 1,
            "unexpected destination pool share rounding",
        )
    require(
        remainder["stateAfter"]["origin"]["stake"] == 0
        and int(remainder["stateAfter"]["origin"]["shares"]) == 0,
        "move all left origin shares",
    )
    return finish(fx, remainder, home)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for k in ["network", "home", "wallet", "cli", "output"]:
        p.add_argument("--" + k, type=Path, required=True)
    a = p.parse_args()
    save(
        a.output,
        exercise(
            a.network.resolve(), a.home.resolve(), a.wallet.resolve(), a.cli.resolve()
        ),
    )
