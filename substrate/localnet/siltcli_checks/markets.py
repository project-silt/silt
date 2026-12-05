"""Exercise finalized alpha balances, market paging, delegations and reward purchase plans."""
from common import run_scenario
from personal_rehearsal import wait_for
from sdk_wallet import local, require
from subnet_output import amount as display_amount, text_receipt_block

SYMBOL = "GAMMA"
ASSET = list(SYMBOL.encode("ascii"))
LOT = 1000
MILLION = 1_000_000


def exercise(s):
    owner = s.operator
    holder, first, second = [
        s.cli(name, "wallet", "create", "--unencrypted") for name in ("holder", "delegate1", "delegate2")
    ]
    for role in ("holder", "delegate1", "delegate2"):
        s.cli("operator", "transfer", "0.1", "--to-account", role)

    def subnet(role, action, *args):
        return s.cli(role, "subnet", action, SYMBOL, *args)

    def actor(wallet):
        return list(bytes.fromhex(wallet["account"]))

    def amount(wallet, block):
        return s.chain.query({"Holding": {"asset": ASSET, "account": actor(wallet)}}, block)["balance"]

    def free(wallet, block):
        return s.chain.query({"Account": {"account": actor(wallet)}}, block)["free"]

    def parent(block):
        return s.chain.call("chain_getHeader", block)["parentHash"]

    def stake(delegate, block):
        query = {"SubnetPosition": {"asset": ASSET, "validator": actor(delegate), "holder": actor(holder)}}
        return s.chain.query(query, block)["stake"]

    def offer(kind, quantity, price):
        order = {"Market": {kind: {"asset": ASSET, "quantity": quantity, "price": price}}}
        key = s.home / "wallets/accounts/operator/wallet.key"
        result = s.chain.send(key, {"Paid": {"fee": "Native", "call": order}})
        require(result["finalized"] and result["receipt"]["error"] is None, "fixture order failed")

    subnet("operator", "create", "--mode", "Null", "--tempo", "8", "--lot-grains", str(LOT), "--max-burn", "1")
    listing = s.cli("operator", "subnets", "list")
    netuid = next(entry["netuid"] for entry in listing["subnets"] if entry["symbol"] == SYMBOL)
    require(s.chain.query({"SubnetSymbol": {"netuid": netuid}}, listing["block"]) == ASSET,
            "listed netuid does not resolve to the registered ticker")
    require(SYMBOL in s.text("holder", "subnets", "list"), "human subnet listing omitted the registered ticker")
    subnet("operator", "enroll")
    commission = subnet("operator", "commission", "5", "--dry-run")
    require(commission["state"] == "preview" and commission["operation"] == "Commission", "wrong commission preview")
    subnet("operator", "commission", "5")
    subnet("delegate1", "commission", "6")
    subnet("delegate2", "commission", "7")
    registered = subnet("holder", "validators")
    takes = {bytes(who).hex(): terms["take"] for who, terms in registered["entries"]}
    for wallet, percent in ((owner, 5), (first, 6), (second, 7)):
        require(takes[wallet["account"]] == percent * 65535 // 100, "validator commission differs")
    displayed = s.text("holder", "subnet", "validators", SYMBOL)
    require(all(w["address"] in displayed for w in (owner, first, second)), "human validators omitted a payout address")
    s.note("registeredDelegates", {"netuid": netuid, "commissionsPerU16": takes})
    wait_for(lambda: amount(owner, s.chain.head()[1]), lambda n: n >= 100 * MILLION, "100 million owner alpha grains")

    send_alpha = ("transfer-alpha", "0.05", "--to", holder["address"])
    quote = s.cli("operator", "subnet", send_alpha[0], SYMBOL, *send_alpha[1:], "--dry-run")
    require(quote["quantity"] == "0.05 GAMMA" and quote["recipient"] == holder["address"], "wrong alpha transfer preview")
    paid = subnet("operator", *send_alpha, "--yes")
    require(amount(holder, paid["block"]) - amount(holder, parent(paid["block"])) == 50 * MILLION,
            "alpha transfer failed to credit the recipient")
    balance = s.cli("holder", "subnet", "balance", "--netuid", str(netuid))
    require(balance["balance"] == amount(holder, balance["block"]) == 50 * MILLION, "balance report disagrees")
    require("0.05 GAMMA" in s.text("holder", "subnet", "balance", "--netuid", str(netuid)),
            "human balance omitted the quantity or ticker")
    original = subnet("holder", "destination")
    require(original == actor(holder), "default reward destination differs from the wallet")
    routed = subnet("holder", "set-destination", first["address"])
    require(s.chain.query({"RewardDestination": {"asset": ASSET, "account": actor(holder)}}, routed["block"])
            == subnet("holder", "destination") == actor(first), "reward destination differs from selected delegate")
    require(s.text("holder", "subnet", "destination", SYMBOL).strip() == first["address"], "human reward address differs")
    subnet("holder", "set-destination", "self")
    require(subnet("operator", "destination", "--address", holder["address"]) == actor(holder), "self route failed")

    # The delegates have registered commission terms but no scoring UID. Their pools receive
    # no validator dividends, so every liquid/staked grain can be reconciled exactly.
    locked = subnet("holder", "stake", first["address"], "0.03")
    require(stake(first, locked["block"]) == 30 * MILLION and amount(holder, locked["block"]) == 20 * MILLION,
            "delegation did not move the stated principal")
    require(subnet("holder", "position", first["address"])["stake"] == 30 * MILLION, "incorrect position report")
    require("Redeemable 0.03 GAMMA" in s.text("holder", "subnet", "position", SYMBOL, first["address"]),
            "human position differs from delegated principal")
    moved = subnet("holder", "switch", first["address"], second["address"], "0.015")
    require(stake(first, moved["block"]) == stake(second, moved["block"]) == 15 * MILLION,
            "partial switch failed to conserve principal")
    released = subnet("holder", "withdraw", second["address"], "0.005")
    require(stake(second, released["block"]) == 10 * MILLION and amount(holder, released["block"]) == 25 * MILLION,
            "partial withdrawal failed")
    closed = subnet("holder", "unstake", second["address"], "all")
    require(stake(second, closed["block"]) == 0 and amount(holder, closed["block"]) == 35 * MILLION,
            "unstake alias did not close the selected position")
    s.note("delegation", {"transferredGrains": 50 * MILLION, "firstPoolGrains": stake(first, closed["block"]),
                          "secondPoolGrains": 0, "liquidGrains": amount(holder, closed["block"])})

    offer("PassiveBuy", 10 * MILLION, 90)
    offer("PassiveSell", 10 * MILLION, 100)
    offer("PassiveSell", 10 * MILLION, 110)
    asks = s.cli("holder", "market", "book", SYMBOL, "--side", "ask", "--limit", "1")
    prices = [asks["orders"][0][1]["price"]]
    require(asks["next"] and asks["total"] == 2, "two standing asks must produce a continuation cursor")
    rest = s.cli("holder", "market", "book", SYMBOL, "--side", "ask", "--limit", "1", "--at", asks["block"],
                 "--after", *map(str, asks["next"]))
    prices.append(rest["orders"][0][1]["price"])
    require(rest["next"] is None and prices == [100, 110], "ask paging failed price-time priority")
    bids = s.cli("holder", "market", "book", SYMBOL, "--side", "bid", "--at", asks["block"])
    require(len(bids["orders"]) == 1 and bids["orders"][0][1]["price"] == 90, "funded bid missing")
    own = s.cli("operator", "market", "orders", SYMBOL, "--limit", "2", "--at", asks["block"])
    tail = s.cli("holder", "market", "orders", SYMBOL, "--address", owner["address"], "--limit", "2",
                 "--at", asks["block"], "--after", str(own["next"]))
    rows = own["orders"] + tail["orders"]
    ids = [row["id"] for _, row in rows]
    require(len(ids) == 3 and ids == sorted(set(ids)) and all(row["owner"] == actor(owner) for _, row in rows)
            and tail["next"] is None, "owner order pages disagree")
    ask_text = s.text("holder", "market", "book", SYMBOL, "--side", "ask", "--limit", "1", "--at", asks["block"])
    require("Standing orders on this side: 2" in ask_text and f"--at {asks['block']} --after 100 " in ask_text,
            "human market output omitted the funded size or pinned cursor")
    orders_text = s.text("holder", "market", "orders", SYMBOL, "--address", owner["address"], "--at", asks["block"])
    require("Buy" in orders_text and "Sell" in orders_text, "human maker orders omitted a funded side")
    s.note("marketPages", {"block": asks["block"], "orderIDs": ids, "asks": prices, "bid": 90})

    buy = ("buy-stake", first["address"], "0.004", "--max-price", "100", "--max-spend", "0.001")
    quote = s.cli("holder", "subnet", buy[0], SYMBOL, *buy[1:], "--dry-run")
    require(quote["quantity"] == "0.004 GAMMA" and "100 SILT grains per lot" in quote["limit"], "wrong purchase preview")
    bought = subnet("holder", *buy, "--yes")
    after = bought["block"]
    before = parent(after)
    cost = 4 * MILLION // LOT * 100
    require(stake(first, after) - stake(first, before) == 4 * MILLION and amount(holder, after) == amount(holder, before)
            and free(holder, before) - free(holder, after) == cost + bought["receipt"]["fee"],
            "buy-stake did not consume the quoted SILT and stake the purchased alpha")
    sold = subnet("holder", "withdraw-sell", first["address"], "0.004", "--min-price", "90")
    after = sold["block"]
    before = parent(after)
    proceeds = 4 * MILLION // LOT * 90
    require(stake(first, before) - stake(first, after) == 4 * MILLION and amount(holder, before) == amount(holder, after)
            and free(holder, after) - free(holder, before) == proceeds - sold["receipt"]["fee"],
            "withdraw-sell did not credit SILT from the funded bid")
    s.note("atomicFills", {"alphaGrainsPerFill": 4 * MILLION, "buySiltGrains": cost, "sellSiltGrains": proceeds,
                           "buyBlock": bought["height"], "sellBlock": sold["height"]})

    offer("PassiveBuy", 40 * MILLION, 99)
    limits = ["--max-fee-tokens", "0.014", "--min-fee-price", "99"]
    special = subnet("holder", "withdraw", first["address"], "0.001", "--fee-from-stake", *limits)
    after = special["block"]
    before = parent(after)
    receipt = special["receipt"]
    require(0 < receipt["asset_sold"] <= 14 * MILLION
            and free(holder, after) - free(holder, before) == receipt["native_change"]
            and amount(holder, after) - amount(holder, before) == MILLION
            and stake(first, before) - stake(first, after) == MILLION + receipt["asset_sold"],
            "staked-book fee did not leave the holder the exact requested withdrawal")
    liquid = subnet("holder", "set-destination", first["address"], "--fee-book", SYMBOL, *limits)
    after = liquid["block"]
    before = parent(after)
    require(0 < liquid["receipt"]["asset_sold"] == amount(holder, before) - amount(holder, after)
            and free(holder, after) - free(holder, before) == liquid["receipt"]["native_change"],
            "liquid-book fee did not reconcile to the receipt")
    height, block = s.chain.head()
    worker = actor(holder)
    nonce = s.chain.query({"Account": {"account": worker}}, block)["nonce"]
    terms = {"Delegation": {"SetRewardDestination": {"asset": ASSET, "validator": None}}}
    digest = local(s.chain.wallet, "hash-call", data=terms)
    grant = {"Grant": {"worker": worker, "nonce": nonce, "call_hash": list(bytes.fromhex(digest.removeprefix("0x"))),
                       "expires": height + 100}}
    s.chain.send(s.home / "wallets/accounts/operator/wallet.key", {"Paid": {"fee": "Native", "call": grant}})
    sponsored = subnet("holder", "set-destination", "self", "--fee-grant", owner["address"])
    after = sponsored["block"]
    require(free(holder, after) == free(holder, parent(after)) and subnet("holder", "destination") == worker,
            "sponsored call charged the worker or failed to change the destination")
    s.note("alternateFees", {"stakedAlphaSold": receipt["asset_sold"], "liquidAlphaSold": liquid["receipt"]["asset_sold"],
                             "sponsorPaidGrains": sponsored["receipt"]["fee"], "workerNonce": nonce})

    subnet("holder", "stake", first["address"], "0.015")
    display = s.text("holder", "subnet", "withdraw", SYMBOL, first["address"], "all", "--fee-from-stake", *limits)
    after = text_receipt_block(s.chain, display)
    before = parent(after)
    received = amount(holder, after) - amount(holder, before)
    fee_alpha = stake(first, before) - received
    change = free(holder, after) - free(holder, before)
    require(stake(first, after) == 0 and received > 0 and 0 < fee_alpha <= 14 * MILLION
            and f"Sold {display_amount(fee_alpha)} GAMMA from the staked position for the fee" in display
            and "Closed the position and returned its remaining GAMMA to your liquid balance" in display
            and (change == 0 or f"Change {display_amount(change)} SILT" in display),
            "displayed position close, fee sale or change disagrees with finalized balances")
    s.note("textFeeFromStake", {"block": after, "returnedGrains": received, "soldAlphaGrains": fee_alpha,
                                "nativeChangeGrains": change})

    configured = subnet("operator", "set-buy-plan", "10", "--max-price", "1", "--max-spend", "0.05")
    plan = s.cli("holder", "subnet", "buy-plan", "--address", owner["address"])
    require(plan["asset"] == ASSET and plan["bps"] == 1000 and plan["max_price"] == 1
            and plan["max_spend"] == 50 * MILLION, "buy-plan terms differ from configuration")
    require("Buy GAMMA with 10% of chain staking earnings" in s.text("operator", "subnet", "buy-plan"),
            "human buy-plan terms differ")
    plan_query = {"RewardBuyPlan": {"account": actor(owner)}}
    wait_for(lambda: s.chain.query(plan_query, s.chain.head()[1]), lambda p: p["pending"] > 0,
             "positive mining validator staking reward reserved for purchase")
    cancelled = s.cli("operator", "subnet", "cancel-buy-plan")
    after = cancelled["block"]
    before = parent(after)
    reserved = s.chain.query(plan_query, before)["pending"]
    reward = s.chain.call("state_call", "SiltApi_staking_reward", "0x" + owner["account"], after)
    earned = int.from_bytes(bytes.fromhex(reward[2:]), "little")
    require(reserved > 0 and s.chain.query(plan_query, after) is None and s.cli("operator", "subnet", "buy-plan") is None,
            "cancellation did not remove the reserved plan")
    require(free(owner, after) - free(owner, before) == reserved + earned - cancelled["receipt"]["fee"],
            "cancel-buy-plan did not return the exact reserved balance")
    s.note("rewardPlan", {"configuredAt": configured["height"], "cancelledAt": cancelled["height"],
                          "returnedGrains": reserved, "stakingRewardGrainsAtCancellation": earned})


if __name__ == "__main__":
    run_scenario("markets", exercise)
