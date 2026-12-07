"""Verify the packaged nominator commands against an independent archival node."""

import json

from sdk_docker import CLIENTS, RPC, common_hash, docker, require, wait


def observed_receipt(observer, result, signer):
    height, block = result["height"], result["block"]
    wait("observer finalized transaction", lambda: observer.final() >= height)
    require(result["finalized"] and observer.rpc("chain_getBlockHash", height) == block,
            "transaction is outside the observer's finalized chain")
    receipt = observer.query({"Receipt": {"tx": list(bytes.fromhex(result["tx_id"]))}}, block)
    require(receipt == result["receipt"] and receipt["error"] is None
            and receipt["account"] == list(bytes.fromhex(signer)), "observer disagrees with receipt or payer")
    return {"height": height, "block": block, "txId": result["tx_id"], "extrinsicHash": result["extrinsic_hash"],
            "feeGrains": receipt["fee"], "nonce": receipt["nonce"]}


def verify_nominator(stack, label, image, operators, observer):
    source, peer = operators[:2]
    name = peer.name + "-holder"
    # Share just the RPC loopback. The client has no node process, data volume or validator keys.
    docker("run", "-d", "--name", name, "--label", label, "--network", "container:" + peer.name,
           image, "sleep", "infinity")
    stack.callback(docker, "rm", "-f", name)

    def cli(*args):
        response = docker("exec", name, "siltcli", "--home", "/wallet", "--account", "nominator",
                          "--genesis", peer.genesis, "--rpc", RPC, "--json", *args, timeout=240)
        return json.loads(response)

    wallet = cli("wallet", "create", *peer.disposable_wallet_args())
    account = wallet["account"]
    actor = list(bytes.fromhex(account))
    require(account not in {v.account for v in operators}, "holder is already a validator")

    def ledger_at(block):
        return observer.query({"Account": {"account": actor}}, block)

    def held(block):
        funds = ledger_at(block)
        stake = funds["stake"]
        nominated, _ = stake["nomination"] or (0, [])
        return funds["free"] + stake["bonded"] + nominated + sum(n for _, n in stake["unlocking"])

    def transfer(amount):
        action = {"Transfer": {"to": actor, "amount": amount}}
        raw = source.inside("python3", CLIENTS + "/sdk_wallet.py", "--genesis", source.genesis, "send",
                            "/silt/cli/accounts/operator/wallet.key", "/dev/stdin", stdin=json.dumps(action), timeout=200)
        return {**observed_receipt(observer, json.loads(raw), source.account), "amountGrains": amount}

    def signed(*args, nonce):
        result = cli(*args)
        receipt = observed_receipt(observer, result, account)
        require(result["state"] == "finalized" and result["fee_grains"] == receipt["feeGrains"] > 0
                and receipt["nonce"] == nonce, "unexpected signed stake transaction")
        return result, receipt

    def check_rejection(expected_nonce):
        try:
            cli("withdraw")
        except RuntimeError as err:
            require("nothing withdrawable" in str(err).lower(), f"unexpected withdrawal refusal: {err}")
        else:
            raise AssertionError("empty or immature withdrawal succeeded")
        block = observer.rpc("chain_getFinalizedHead")
        require(ledger_at(block)["nonce"] == expected_nonce, "rejected withdrawal consumed a nonce")
        return {"reason": "nothing withdrawable", "nonce": expected_nonce, "observerBlock": block}

    validators = cli("validators")["validators"]
    eligible = [v for v in validators if v["canNominate"]]
    require({v["address"] for v in eligible} == {n.address for n in operators}, "elected stash list is incorrect")
    target = next(v for v in eligible if v["address"] == source.address)
    initial = ledger_at(observer.rpc("chain_getFinalizedHead"))
    require(initial["nonce"] == initial["free"] == initial["stake"]["active_exposure"] == 0, "wallet is not fresh")
    funding = transfer(500_000_000)
    require(ledger_at(funding["block"])["free"] == funding["amountGrains"], "initial funding is incorrect")

    principal = 50_000_000
    result, nomination = signed("nominate", "0.05", target["address"], nonce=0)
    require(result["amount_grains"] == principal, "unexpected CLI nomination amount")
    state = ledger_at(nomination["block"])
    require(state["stake"]["nomination"] == [principal, [list(bytes.fromhex(source.account))]]
            and state["stake"]["bonded"] == 0, "nomination did not reserve the right principal for the elected stash")

    def active_position():
        position = cli("stake")
        return position if position["activeBackingGrains"] == principal else None

    active = wait("election allocated nominator funds", active_position, 180)
    require(active["nominatedGrains"] == principal and active["targets"] == [target["address"]]
            and [(a["address"], a["backingGrains"]) for a in active["allocations"]] == [(target["address"], principal)],
            "CLI stake position differs from the intended backing")
    wait("first credit for the active nomination", lambda:
         ledger_at(observer.rpc("chain_getFinalizedHead"))["free"] > state["free"])
    # Incoming cash and its sender's fee are both present in a rewarding block.
    # Only the nominator's actual share of subsidy and fees should appear as earnings.
    gift = transfer(7_000_001)
    shared = ledger_at(gift["block"])
    earnings = cli("rewards", "--from-block", str(funding["height"]), "--to-block", str(gift["height"]))
    deposits = funding["amountGrains"] + gift["amountGrains"]
    accounted = shared["free"] + principal + nomination["feeGrains"] - deposits
    require(earnings["fromHeight"] == funding["height"] and earnings["throughHeight"] == gift["height"]
            and earnings["earnedGrains"] == accounted > 0 and earnings["creditedBlocks"] > 0,
            "reward report did not match finalized holder funds after removing deposits and fees")
    print("Elected target, active nomination and positive rewards independently verified.", flush=True)

    result, unbond = signed("unbond", "0.05", nonce=1)
    require(result["amount_grains"] == principal, "unexpected CLI unbond amount")
    unbonded = ledger_at(unbond["block"])["stake"]
    require(unbonded["nomination"] is None and len(unbonded["unlocking"]) == 1,
            "fully unbonded stake did not enter unlocking custody")
    unlock, amount = unbonded["unlocking"][0]
    require(amount == principal and unlock == unbond["height"] + 32, "unexpected unlocking amount or block")
    queued = cli("stake")
    require(queued["nominatedGrains"] == queued["withdrawableGrains"] == 0 and queued["unlocking"],
            "CLI did not show the pending withdrawal")
    early = check_rejection(2)
    wait("unlock block finalized on both nodes", lambda: min(peer.final(), observer.final()) >= unlock, 250)
    mature = cli("stake")
    require(mature["activeBackingGrains"] == 0 and mature["withdrawableGrains"] == principal,
            "mature principal is not available after turnover")
    result, withdrawal = signed("withdraw", nonce=2)
    require(result["withdrawn_grains"] == principal, "withdraw did not report the observed principal")
    pre_block = observer.rpc("chain_getHeader", withdrawal["block"])["parentHash"]
    before, after = ledger_at(pre_block), ledger_at(withdrawal["block"])
    require(before["stake"]["unlocking"] == [[unlock, principal]] and before["stake"]["active_exposure"] == 0
            and not after["stake"]["unlocking"] and after["stake"]["nomination"] is None
            and after["nonce"] == 3 and after["free"] - before["free"] == principal - withdrawal["feeGrains"],
            "withdrawal changed the wrong balance, queue or nonce")
    repeated = check_rejection(3)
    wait("two finalized blocks after repeat withdrawal", lambda: observer.final() >= withdrawal["height"] + 2)
    repeat_block = observer.rpc("chain_getFinalizedHead")
    repeat_state = ledger_at(repeat_block)
    require(repeat_state["nonce"] == 3 and repeat_state["free"] == after["free"],
            "repeat withdrawal changed the holder's nonce or spendable balance")
    repeated["observerBlockAfterTwoMoreHeights"] = repeat_block
    empty = cli("stake")
    require(empty["nominatedGrains"] == empty["activeBackingGrains"] == empty["withdrawableGrains"] == 0
            and not empty["unlocking"], "position did not close")

    explicit = cli("rewards", "--from-block", str(funding["height"]), "--to-block", str(withdrawal["height"]))
    default = cli("rewards")
    # The observer has no named CLI wallet or copy of the nominator's key.
    lifetime = json.loads(observer.inside("siltcli", "--json", "--genesis", observer.genesis, "--rpc", RPC,
                                          "rewards", "--address", wallet["address"], "--all",
                                          "--to-block", str(withdrawal["height"]), timeout=240))
    fees = sum(tx["feeGrains"] for tx in (nomination, unbond, withdrawal))
    gross = after["free"] + fees - deposits
    require(explicit["fromHeight"] == funding["height"] and explicit["throughHeight"] == withdrawal["height"]
            and lifetime["fromHeight"] == 0 and lifetime["throughHash"] == withdrawal["block"]
            and lifetime["coversAllStakingThroughEnd"] and lifetime["account"] == account
            and lifetime["earnedGrains"] == explicit["earnedGrains"] == gross >= accounted > 0,
            "earnings include transfers, returned principal or the holder's own fee debits")
    # The unqualified command is a recent window; on a long run it can start after the first payout.
    start, end = default["fromHeight"], default["throughHeight"]
    require(0 <= start <= end and end >= withdrawal["height"], "default rewards returned an invalid window")
    wait("observer finalized the default report endpoint", lambda: observer.final() >= end)
    end_block = observer.rpc("chain_getBlockHash", end)
    require(default["throughHash"] == end_block, "default rewards used another chain")
    opening = held(observer.rpc("chain_getBlockHash", start - 1)) if start else 0
    in_window = sum(t["amountGrains"] for t in (funding, gift) if start <= t["height"] <= end)
    fees_in_window = sum(t["feeGrains"] for t in (nomination, unbond, withdrawal) if start <= t["height"] <= end)
    expected_recent = held(end_block) - opening - in_window + fees_in_window
    require(default["earnedGrains"] == expected_recent, "recent earnings disagree with observed custody for its window")
    wait("all nodes finalized withdrawal", lambda: all(n.final() >= withdrawal["height"] for n in [*operators, observer]))
    require(common_hash([*operators, observer], withdrawal["height"]) == withdrawal["block"],
            "nodes disagree on the finalized withdrawal")
    print("Mature principal withdrawn once. Final balance reconciles to deposits plus rewards less three fees.", flush=True)
    return {"holderAddress": wallet["address"], "electedAddresses": [v["address"] for v in eligible],
            "target": target["address"], "principalGrains": principal, "funding": funding, "nomination": nomination,
            "activePosition": active, "unrelatedTransfer": gift, "earningsWhileActive": earnings, "unbond": unbond,
            "queuedPosition": queued, "unlockHeight": unlock, "earlyWithdrawal": early, "maturePosition": mature,
            "withdrawal": {**withdrawal, "withdrawnGrains": result["withdrawn_grains"],
                           "beforeFreeGrains": before["free"], "afterFreeGrains": after["free"]},
            "repeatWithdrawal": repeated, "closedPosition": empty, "explicitRewards": explicit, "defaultRewards": default,
            "observerLifetimeRewards": lifetime,
            "reconciliation": {"depositsGrains": deposits, "feesPaidGrains": fees, "grossRewardsGrains": gross,
                               "expectedDefaultWindowGrains": expected_recent,
                               "endingFreeGrains": after["free"], "endingNonce": after["nonce"]},
            "independentObserverPeerId": observer.id, "agreeingNodesAtWithdrawal": len(operators) + 1}
