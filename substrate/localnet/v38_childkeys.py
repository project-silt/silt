"""Compare child-list and child-take changes through a paid private v38 epoch."""

import argparse
from pathlib import Path

from private_worker_payout import connect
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


def exercise(network, home, wallet, cli, wasm):
    home.mkdir(mode=0o700, parents=True, exist_ok=True)
    meta, chain = connect(network, wallet)
    upgrade = activate_candidate(chain, meta, wasm, home)
    fx = registered_subnet(
        network,
        home,
        wallet,
        cli,
        "v38 childkey policy and dividend",
        expected_versions=(38,),
    )
    fx.report["upgrade"] = upgrade
    fx.report["runtimeCode"] = chain.call(
        "state_getStorageHash", "0x3a636f6465", chain.head()[1]
    )
    owner, miner = (fx.address(who + "/default") for who in ("owner", "miner"))
    parent_op, child_op = [m["account"] for m in fx.query("Neurons")[:2]]

    def family(at):
        return {
            label: fx.query("ChildKeys", at, operator=op)
            for label, op in (("parent", parent_op), ("child", child_op))
        }

    def write(label, role, *args):
        return fx.command(label, role, "subnet", *args, observe=family)

    fx.command(
        "thirdSeat",
        "owner",
        "subnet",
        "set-roster-policy",
        SYMBOL,
        "--capacity",
        "3",
        "--when-full",
        "replace",
        "--immunity-blocks",
        "0",
        "--protect-owner-uids",
        "1",
    )
    fx.command(
        "registerScoredMiner", "entrant", "subnet", "register", "--netuid", fx.uid
    )
    wait_for(
        lambda: fx.query("Holding", account=fx.identity("owner"))["balance"],
        lambda b: b >= 100_000_000,
        "owner alpha",
    )
    fx.command("parentStake", "owner", "subnet", "stake", SYMBOL, owner, "0.1")
    wrong = fx.signed(
        "foreignTake",
        "trader",
        paid("Epoch", "SetChildTake", asset=ASSET, operator=child_op, take=6553),
        family,
    )
    require(
        wrong["error"] and wrong["stateBefore"] == wrong["stateAfter"],
        "foreign change must fail",
    )
    write("setChildren", "owner", "set-children", SYMBOL, owner, miner + "=100")
    write("setTake", "miner", "child-take", SYMBOL, miner, "10")

    def active(at):
        f = family(at)
        return (
            f["parent"]["active"]["children"] == [[2**64 - 1, child_op]]
            and f["child"]["active"]["take"] == 6553
        )

    if "childGrade" not in fx.report["cases"]:
        wait_for(
            lambda: chain.head()[1],
            lambda at: (
                active(at) and fx.query("SubnetEpoch", at)["members"][1]["permitted"]
            ),
            "child's active incoming weight, take and permit",
        )
    grade = fx.signed(
        "childGrade",
        "miner/default",
        paid("Epoch", "SetWeights", asset=ASSET, weights=[[2, 65535]]),
    )
    require(grade["error"] is None, "child grade must succeed")
    epoch = fx.query("SubnetEpoch", grade["block"])
    height = epoch["through"] + epoch["config"]["tempo"]
    wait_for(lambda: chain.head()[0], lambda h: h >= height, "settlement")
    block = chain.call("chain_getBlockHash", height)
    before = chain.call("chain_getHeader", block)["parentHash"]
    last = fx.query("SubnetEpoch", block)["last"]
    require(last["through"] == height and active(before), "settled under wrong policy")
    pools = fx.query("Neurons", before)
    roles = ("owner", "miner", "entrant")
    accounts = [fx.identity(who) for who in roles]
    own = [row["stake"] for row in pools]
    gross = sum(row[2] for row in last["payouts"])
    # Only the child grades. Its full dividend is apportioned to itself and its single parent.
    returned = ((gross * own[0] // (own[0] + own[1])) * (65535 - 6553)) // 65535
    require(gross > 0 and 0 < returned < gross, "need both economic legs")
    receipts = {}
    for uid, (who, cold, row) in enumerate(zip(roles, accounts, pools)):
        op = row["account"]
        mining, dividend = next((p[1], p[2]) for p in last["payouts"] if p[0] == op)

        def balance(at):
            return (
                fx.query("Holding", at, account=cold)["balance"]
                + fx.query("SubnetPosition", at, holder=cold, validator=op)["stake"]
            )

        opening, closing = balance(before), balance(block)
        owner_income = last["owner_reward"] if uid == 0 else 0
        require(
            closing - opening == owner_income + mining + dividend,
            "participant balance did not reconcile",
        )
        receipts[who] = dict(
            mining=mining,
            dividend=dividend,
            ownerReward=owner_income,
            before=opening,
            after=closing,
        )
    require(
        receipts["owner"]["dividend"] == returned
        and receipts["miner"]["dividend"] == gross - returned
        and receipts["entrant"]["mining"] > 0,
        "child return or miner credit differs",
    )
    fx.report["childSettlement"] = dict(
        block=block,
        height=height,
        parent=before,
        priorOwnStake=own,
        grossChildDividend=gross,
        parentReturn=returned,
        childRetained=gross - returned,
        participants=receipts,
        activePolicy=family(before),
        issued=last["issued"],
    )
    closed = write("clearChildren", "owner", "set-children", SYMBOL, owner)
    wait_for(
        lambda: family(chain.head()[1]),
        lambda f: not f["parent"]["active"]["children"],
        "cleared active family",
    )

    # Use archived states to locate each actual boundary. Sampling the tip may skip a block.
    def first_height(start, end, predicate):
        for h in range(start, end + 1):
            block_hash = chain.call("chain_getBlockHash", h)
            if predicate(block_hash):
                return [h, block_hash]
        raise ValueError("could not locate child-policy boundary in finalized history")

    fx.report["activatedAt"] = first_height(
        fx.report["cases"]["setChildren"]["height"], grade["height"], active
    )
    fx.report["clearedAt"] = first_height(
        closed["height"],
        chain.head()[0],
        lambda at: not family(at)["parent"]["active"]["children"],
    )
    fx.report["clearedState"] = family(fx.report["clearedAt"][1])
    return finish(fx, closed, home)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("network", "home", "wallet", "cli", "wasm", "output"):
        p.add_argument("--" + key, type=lambda s: Path(s).resolve(), required=True)
    a = p.parse_args()
    save(a.output, exercise(a.network, a.home, a.wallet, a.cli, a.wasm))
