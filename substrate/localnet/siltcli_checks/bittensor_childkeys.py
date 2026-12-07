"""Measure delegated child weight, child take and finalized payouts on local spec 499."""

import argparse
import json
import time
from pathlib import Path

from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import signed_events
from bittensor_payout import position
from bittensor_reference import wait_until


def run(ref):
    ref.n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))[
        "data"
    ]["netuid"]
    n = ref.n
    ref.config("unfreeze", "sudo_set_admin_freeze_window", window=0)
    ref.config(
        "publicWeights",
        "sudo_set_commit_reveal_weights_enabled",
        netuid=n,
        enabled=False,
    )
    ref.config(
        "noRateLimit",
        "sudo_set_weights_set_rate_limit",
        netuid=n,
        weights_set_rate_limit=0,
    )
    ref.config("trading", "sudo_set_subtoken_enabled", netuid=n, subtoken_enabled=True)
    for who, uid in (("miner", 1), ("validator", 2)):
        ref.once(
            "fund-" + who,
            lambda who=who: ref.command(
                "owner",
                "wallet",
                "transfer",
                "--dest",
                ref.keys[who][0].ss58_address,
                "--amount",
                "200",
            ),
        )
        ref.once("enroll-" + who, lambda who=who, uid=uid: ref.ensure_uid(who, uid))
    ref.once("activate", lambda: ref.net("owner", "sudo", "start"))
    ref.once(
        "shortCooldown",
        lambda: ref.raw(
            "owner",
            "SubtensorModule.set_pending_childkey_cooldown",
            {"cooldown": 5},
            sudo=True,
            hot=False,
        ),
    )
    ref.once(
        "noTakeRate",
        lambda: ref.raw(
            "owner",
            "SubtensorModule.sudo_set_tx_childkey_take_rate_limit",
            {"tx_rate_limit": 0},
            sudo=True,
            hot=False,
        ),
    )
    ref.config("minimumStake", "sudo_set_stake_threshold", min_stake=0)
    ref.once(
        "minerSigningFunds",
        lambda: ref.command(
            "owner", "wallet", "transfer", "--dest", ref.hot("miner"), "--amount", "2"
        ),
    )
    for who, amount in (("owner", "6"), ("miner", "1")):
        ref.once(
            who + "Stake",
            lambda who=who, amount=amount: ref.net(
                who,
                "stake",
                "add",
                "--hotkey",
                ref.hot(who),
                "--amount-tao",
                amount,
                "--no-mev-shield",
            ),
        )
    parent, child = ref.hot("owner"), ref.hot("miner")

    def family(h):
        return dict(
            children=[list(x) for x in ref.read("ChildKeys", parent, n, at=h)],
            parents=[list(x) for x in ref.read("ParentKeys", child, n, at=h)],
            pending=ref.read("PendingChildKeys", n, parent, at=h),
            take=ref.read("ChildkeyTake", child, n, at=h),
        )

    def transact(label, who, args, should_pass=True):
        def capture():
            tx = ref.net(who, *args, ok=None)
            h, events, fee = signed_events(ref, tx)
            assert tx["success"] == should_pass
            cold = ref.keys[who][0].ss58_address
            balances = [
                ref.st.query(("System", "Account"), [cold], block=i) for i in (h - 1, h)
            ]
            assert balances[1]["nonce"] == balances[0]["nonce"] + 1
            return dict(
                command=args,
                height=h,
                block=tx["block_hash"],
                tx=tx,
                feeRao=fee,
                events=events,
                before=family(h - 1),
                after=family(h),
                accounts=[
                    dict(free=x["data"]["free"], nonce=x["nonce"]) for x in balances
                ],
            )

        return ref.once(label, capture)

    take = ["stake", "child", "take", "--hotkey", child, "--take", 6553]
    wrong = transact("foreignTake", "validator", take, False)
    assert wrong["before"] == wrong["after"]
    transact(
        "setChildren",
        "owner",
        [
            "stake",
            "child",
            "set",
            "--hotkey",
            parent,
            "--children",
            json.dumps([[2**64 - 1, child]]),
        ],
    )
    take_receipt = transact("setTake", "miner", take)
    assert take_receipt["after"]["take"] == 6553

    def active(h):
        f = family(h)
        return f["children"] == [[2**64 - 1, child]] and f["parents"] == [
            [2**64 - 1, parent]
        ]

    def permit(h):
        permits = ref.read("ValidatorPermit", n, at=h)
        return len(permits) > 1 and bool(permits[1]) and active(h)

    if "childGrade" not in ref.report["operations"]:
        wait_until(
            ref.height,
            permit,
            "finalized active family and validator permit",
            timeout=240,
        )
    get_args = ["stake", "child", "get", "--hotkey", parent]
    ref.once("readChildren", lambda: ref.net("owner", *get_args, sign=False))

    def grade():
        tx = ref.net("miner", "weights", "set", "--uids", "2", "--weights", "65535")
        h, events, fee = signed_events(ref, tx)
        assert ref.read("Weights", n, 1, at=h) == [(2, 65535)] or ref.read(
            "Weights", n, 1, at=h
        ) == [[2, 65535]]
        return dict(tx=tx, height=h, events=events, feeRao=fee)

    submitted = ref.once("childGrade", grade)["height"]

    def account_state(h):
        block = ref.rpc("chain_getBlockHash", h)
        return {
            who: dict(
                position=position(
                    ref.rpc, n, ref.hot(who), ref.keys[who][0].ss58_address, block
                ),
                localDividend=ref.read(
                    "AlphaDividendsPerSubnet", n, ref.hot(who), at=h
                ),
            )
            for who in ("owner", "miner", "validator")
        }

    def payout():
        deadline = time.monotonic() + 240
        seen = submitted
        while time.monotonic() < deadline:
            tip = ref.height()
            epoch = ref.read("LastMechansimStepBlock", n, at=tip)
            if epoch and seen < epoch <= tip:
                seen = epoch
                before, after = account_state(epoch - 1), account_state(epoch)
                changes = {
                    who: after[who]["position"] - before[who]["position"]
                    for who in before
                }
                if (
                    all(v > 0 for v in changes.values())
                    and after["owner"]["localDividend"] > 0
                    and after["miner"]["localDividend"] > 0
                ):
                    assert active(epoch - 1) and family(epoch - 1)["take"] == 6553
                    return dict(
                        height=epoch,
                        block=ref.rpc("chain_getBlockHash", epoch),
                        before=before,
                        after=after,
                        creditedAlphaAtomic=changes,
                        active=family(epoch - 1),
                        weights=ref.read("Weights", n, 1, at=epoch),
                    )
            time.sleep(0.4)
        raise RuntimeError("no settlement with child, parent and scored miner credits")

    ref.once("childSettlement", payout)
    closed = transact(
        "clearChildren", "owner", ["stake", "child", "revoke", "--hotkey", parent]
    )
    last = wait_until(
        ref.height,
        lambda h: not family(h)["children"],
        "cleared finalized family",
        timeout=180,
    )
    # The configured delay is a lower bound. Locate the first actual active/cleared
    # finalized states instead of assigning the observation tip as a transition.
    enabled = next(
        h
        for h in range(ref.report["operations"]["setChildren"]["height"], submitted + 1)
        if active(h)
    )
    final = next(
        h for h in range(closed["height"], last + 1) if not family(h)["children"]
    )
    assert not active(enabled - 1) and active(final - 1)
    return dict(
        **{
            k: ref.report[k]
            for k in ("genesis", "image", "spec", "runtimeCodeHash", "cli", "accounts")
        },
        netuid=n,
        explicitCooldown=5,
        activeAt=enabled,
        clearedAt=final,
        clearedState=family(final),
        operations=ref.report["operations"],
        passed=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for k in ("home", "btcli", "output"):
        parser.add_argument("--" + k, required=True, type=Path)
    parser.add_argument("--port", type=int, required=True)
    a = parser.parse_args()
    ref = Reference(a.port, a.home, a.btcli)
    a.output.write_text(json.dumps(run(ref), indent=2) + "\n")
