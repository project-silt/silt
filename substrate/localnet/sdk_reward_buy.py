"""Rehearse simultaneous, unattended purchases and refunds on five local SDK nodes."""
import argparse
import json
import tempfile
from pathlib import Path

from sdk_cli_nominator import observed_receipt
from sdk_cli_rehearsal import run
from sdk_docker import CLIENTS, REWARD, RPC, common_hash, parallel, require, wait

TEST_WASM = "/usr/local/share/silt/reward-buy-localnet-12.wasm"
INTERVAL = 12
TICKER = "VEC"
ASSET = list(TICKER.encode("ascii"))
CAP = 10_000_000           # 0.01 SILT per plan
ASK = CAP + CAP // 2       # 0.015 VEC at 1 SILT per VEC
NOMINATION = 50_000_000


def account(hex_id):
    return list(bytes.fromhex(hex_id))


def queue_at(observer, block):
    """Read the raw FIFO links at the given state before observing which wallets fill."""
    script = """
import json,sys
from sdk_custody import rows
from sdk_wallet import local, rpc
endpoint,block = sys.argv[1:]
version = rpc(endpoint, "state_getRuntimeVersion", [block])["specVersion"]
prefixes = local("silt-custody", "prefixes")
def read(field):
    store = "SiltRewardBuy."+field
    return list(rows(endpoint, block, "silt-custody", store, prefixes[store], version))
head, = read("Head")
tail, = read("Tail")
print(json.dumps([head,tail,read("Queue")]))
"""
    head, tail, entries = json.loads(observer.inside(
        "env", "PYTHONPATH=" + CLIENTS, "python3", "-c", script, RPC, block))
    links = {who: (prev, nxt) for who, prev, nxt in entries}
    order, previous = [], None
    while head is not None:
        require(head not in order and head in links and links[head][0] == previous, "broken purchase FIFO")
        order.append(head)
        previous, head = head, links[head][1]
    require(previous == tail and len(order) == len(links), "unreachable purchase FIFO entry")
    return order


def exercise(operators, observer):
    peers = [*operators, observer]
    initial = observer.rpc("chain_getFinalizedHead")
    require(observer.query("RewardBuyInterval", initial) == INTERVAL, "expected the 12-block localnet runtime")

    def query(name, block, **args):
        return observer.query({name: args}, block)

    def wallet_at(who, block):
        return query("Account", block, account=account(who))

    def alpha_at(who, block):
        return query("Holding", block, asset=ASSET, account=account(who))["balance"]

    def plan_at(who, block):
        return query("RewardBuyPlan", block, account=account(who))

    def rewards(address, start, end, block):
        result = json.loads(observer.inside(
            "siltcli", "--json", "--genesis", observer.genesis, "--rpc", RPC, "rewards",
            "--address", address, "--from-block", str(start), "--to-block", str(end)))
        require(result["throughHash"] == block, "reward replay used another block")
        return result["earnedGrains"]

    def send(node, action):
        result = json.loads(node.inside(
            "python3", CLIENTS + "/sdk_wallet.py", "--genesis", node.genesis, "send",
            "/silt/cli/accounts/operator/wallet.key", "/dev/stdin", stdin=json.dumps(action), timeout=180))
        return observed_receipt(observer, result, node.account)

    seller = max(operators, key=lambda n: wallet_at(n.account, initial)["free"])

    def paid(call):
        return send(seller, {"Paid": {"fee": "Native", "call": call}})

    def subnet(call, **fields):
        return paid({"Subnet": {call: dict(id=ASSET, **fields)}})

    rules = {"admission": "Open", "policy": "Dot", "split": {"miner": 10_000, "reviewers": 0, "owner": 0}}
    setup = {}
    setup["registration"] = subnet("Register", fixed=True, max_burn=observer.query("Supply", initial)["next_registration"],
                                   lot_size=1, bootstrap_miner=None, rules=rules)
    setup["assignment"] = subnet("Open", version=1, worker=account(seller.account),
                                 deadline=setup["registration"]["height"] + 80, bounty=0, fee_per_vote=0,
                                 assignment={"Dot": {"left": [2], "right": [2]}})
    setup["earnedAlpha"] = subnet("Submit", task=1, output={"Integer": 4})
    require(alpha_at(seller.account, setup["earnedAlpha"]["block"]) == REWARD, "unexpected miner payout")
    setup["ask"] = paid({"Market": {"Place": {"asset": ASSET, "side": "Sell", "quantity": ASK, "price": 1}}})
    bid_book = query("Book", setup["ask"]["block"], asset=ASSET)
    require(not bid_book["bids"] and len(bid_book["asks"]) == 1 and
            bid_book["asks"][0]["remaining"] == ASK and bid_book["asks"][0]["price"] == 1 and
            bid_book["asks"][0]["owner"] == account(seller.account), "funded ask differs from intended depth")

    def holder_cli(node, *args):
        return json.loads(node.inside(*node.cli_args(home="/silt/reward-buy-holder"), *args, timeout=180))

    def prepare_holder(node):
        ident = holder_cli(node, "wallet", "create", *node.disposable_wallet_args(node.cli_args()[0]))
        who = ident["account"]
        funding = send(node, {"Transfer": {"to": account(who), "amount": 80_000_000}})
        plan = observed_receipt(observer, holder_cli(node, "subnet", "set-buy-plan", TICKER, "10",
                                "--max-price", "1", "--max-spend", "0.01"), who)
        state = plan_at(who, plan["block"])
        require(state["bps"] == 1000 and state["asset"] == ASSET and state["max_spend"] == CAP and
                state["max_price"] == 1 and state["pending"] == 0 and state["next_execution"] is None and
                state["last"] is None, "a fresh holder reserved money before earning staking income")
        return dict(account=who, address=ident["address"], funding=funding, plan=plan)

    # Each wallet is an independent, previously unfunded nominator. Submitting nominations in
    # the same election session makes all three start earning on precisely the same height.
    nodes = [n for n in operators if n is not seller]
    buyers = parallel(nodes, prepare_holder)
    target = seller.address

    # The rehearsal's first NPoS height is 33 and it installs new backing every 16 blocks at
    # 48, 64, ... . Start near the beginning of a session to leave ample inclusion time.
    wait("early in the localnet's election session", lambda: observer.final() % 16 <= 6)

    def nominate(item):
        node, buyer = item
        result = holder_cli(node, "nominate", "0.05", target)
        tx = observed_receipt(observer, result, buyer["account"])
        require(result["amount_grains"] == NOMINATION and tx["nonce"] == 1, "wrong signed nomination")
        buyer["nomination"] = tx

    parallel(list(zip(nodes, buyers)), nominate)
    # All wallet processes used for authorization have exited. Everything below is read-only.
    activation = ((min(b["nomination"]["height"] for b in buyers) + 15) // 16) * 16
    require(all(b["nomination"]["height"] <= activation for b in buyers), "nominations crossed an election")
    # v12 pays for the parent checkpoint. The new backing first signs after
    # the election, and that signature can earn a credit in the following child.
    version = observer.rpc("state_getRuntimeVersion", initial)["specVersion"]
    require(version in (11, 12, 13, 14), "expected an automatic-purchase runtime")
    earliest = activation + (2 if version in (12, 13, 14) else 1)
    by_id = {b["account"]: b for b in buyers}

    def at(height):
        wait(f"archive finalized purchase test block {height}", lambda: observer.final() >= height)
        return observer.rpc("chain_getBlockHash", height)

    for first in range(earliest, earliest + 4 * INTERVAL):
        opening = at(first)
        if plan_at(buyers[0]["account"], opening)["next_execution"] is not None:
            break
    else:
        raise RuntimeError("the nominated validator earned no plan funding in the observation window")
    due = first + INTERVAL - 1
    previous = observer.rpc("chain_getHeader", opening)["parentHash"]
    for buyer in buyers:
        who = buyer["account"]
        pre, post = plan_at(who, previous), plan_at(who, opening)
        gross = rewards(buyer["address"], first, first, opening)
        require(pre["pending"] == 0 and pre["next_execution"] is None and
                post["next_execution"] == due and 0 < post["pending"] == min(CAP, gross // 10) and
                wallet_at(who, opening)["stake"]["active_exposure"] == NOMINATION,
                "the three nominators did not enter the same purchase interval with their actual earnings")
    order = queue_at(observer, opening)
    require(len(order) == 3 and set(order) == set(by_id), "unexpected initial purchase queue")
    print(f"Three newly active nominators queued at {first}, all due at {due}.", flush=True)

    def next_due(start):
        # When a validator misses a parent commit, an empty plan can enter the next
        # cycle later. Read the persisted FIFO head and its due date before seeing a fill.
        for parent_height in range(start, start + 4 * INTERVAL):
            snapshot = at(parent_height)
            queue = queue_at(observer, snapshot)
            if queue:
                planned = plan_at(queue[0], snapshot)["next_execution"]
                require(planned is not None, "queued purchase lacks an execution height")
                return max(parent_height + 1, planned), queue[0]
        raise RuntimeError("no funded plan entered the purchase FIFO in the observation window")

    def verify_cycle(number, start):
        head = start
        initial_ask = ASK if number == 1 else 0
        unfilled_ask = initial_ask
        seen, outcomes = set(), []
        for offset in range(len(order)):
            height, who = next_due(head)
            require(who in by_id and who not in seen, "unexpected account in the funded cycle")
            if number == 1:
                require(height == due + offset and who == order[offset], "first due wallets lost FIFO priority")
            seen.add(who)
            wait("all five peers finalized purchase", lambda: min(n.final() for n in peers) >= height)
            parent, block = common_hash(peers, height - 1), common_hash(peers, height)
            require(parent and block and observer.rpc("chain_getHeader", block)["parentHash"] == parent and
                    queue_at(observer, parent)[0] == who, "peers or FIFO disagree on execution ancestry")
            if not outcomes:
                first_height, before = height, parent
                before_custody = observer.custody(height - 1)
                held = sum(plan_at(owner, parent)["pending"] for owner in by_id)
                require(before_custody["block"] == before and before_custody["custody"]["reward_purchases"] == held and
                        before_custody["subnets"][TICKER]["asks"] == initial_ask, "opening custody disagrees with funded plans")
            prior, after = plan_at(who, parent), plan_at(who, block)
            gross = rewards(by_id[who]["address"], height, height, block)
            whole, carry = divmod(gross * prior["bps"] + prior["carry"], 10_000)
            budget = min(prior["max_spend"], prior["pending"] + whole)
            spend = min(unfilled_ask, budget)
            require(0 < prior["pending"] <= CAP and prior["next_execution"] <= height and
                    after["pending"] == 0 and after["next_execution"] is None and after["carry"] == carry and
                    after["last"] == dict(height=height, bought=spend, spent=spend, refunded=budget-spend),
                    "scheduled settlement differs from signed limits, actual earnings or remaining funded ask")
            cash0, cash1 = wallet_at(who, parent), wallet_at(who, block)
            alpha0, alpha1 = alpha_at(who, parent), alpha_at(who, block)
            require(cash0["nonce"] == cash1["nonce"] == 2 and cash0["stake"]["nomination"][0] == NOMINATION and
                    cash1["stake"]["nomination"][0] == NOMINATION and
                    cash1["free"] - cash0["free"] == gross + prior["pending"] - spend and alpha1-alpha0 == spend,
                    "buy, refund, wallet nonce or alpha balance did not reconcile")
            body = observer.rpc("chain_getBlock", block)["block"]
            require(len(body["extrinsics"]) == 1, "the purchase block contains a signed transaction")
            unfilled_ask -= spend
            book = query("Book", block, asset=ASSET)
            require(not book["bids"] and sum(o["remaining"] for o in book["asks"]) == unfilled_ask,
                    "remaining funded asks differ from purchased alpha")
            outcomes.append(dict(account=who, address=by_id[who]["address"], block=block, scheduled=prior["next_execution"],
                                 reserved=budget, pendingBefore=prior["pending"], freeSiltBefore=cash0["free"], freeSiltAfter=cash1["free"],
                                 stakingReward=gross, alphaBefore=alpha0, alphaAfter=alpha1, nonce=cash1["nonce"],
                                 asksRemaining=unfilled_ask, blockExtrinsics=len(body["extrinsics"]), **after["last"]))
            head = height
        if number == 1:
            a, b, c = outcomes
            require(a["spent"] == a["reserved"] > 0 and 0 < b["spent"] < b["reserved"] and
                    c["spent"] == 0 and c["refunded"] == c["reserved"] > 0,
                    "expected a full fill, a partial fill and a fully refunded third buyer")
        else:
            require(all(o["spent"] == 0 and o["refunded"] == o["reserved"] > 0 for o in outcomes),
                    "every empty-book purchase should refund its funded balance")
        end_custody = observer.custody(head)
        seller_reward = rewards(seller.address, first_height, head, block)
        seller_increase = wallet_at(seller.account, block)["free"] - wallet_at(seller.account, before)["free"]
        require(end_custody["block"] == block and end_custody["subnets"][TICKER]["asks"] == 0 and
                end_custody["subnets"][TICKER]["issued"] == REWARD and
                seller_increase == seller_reward + initial_ask, "seller proceeds or ending custody mismatch")
        print(f"Cycle {number}: finalized fills {[o['spent'] for o in outcomes]} and refunds {[o['refunded'] for o in outcomes]}.", flush=True)
        return dict(firstExecutionHeight=first_height, startingHash=before, agreeingPeers=len(peers), outcomes=outcomes,
                    startingCustody=before_custody, endingCustody=end_custody,
                    sellerStakingReward=seller_reward, sellerFreeSiltIncrease=seller_increase)

    filled = verify_cycle(1, due - 1)
    cycles = [filled, verify_cycle(2, filled["outcomes"][-1]["height"])]
    return dict(intervalBlocks=INTERVAL, firstFundingHeight=first, firstFundingBlock=opening, sharedFirstDue=due,
                amountUnit="one billionth of the named token", alpha=TICKER, askGrains=ASK, siltGrainsPerLot=1,
                alphaGrainsPerLot=1, percent=10, capGrains=CAP, seller=seller.address, setup=setup, holders=buyers,
                firstFundingQueue=order, cycles=cycles)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="local image built with SILT_BUILD_SHORT_REWARD_BUY=true")
    parser.add_argument("--output", type=Path, required=True, help="fresh path for finalized public evidence")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh receipt path")
    with tempfile.TemporaryDirectory(prefix="silt-reward-buy-") as temp:
        report = run(args.image, Path(temp), True, False, False, after_handoff=exercise, runtime_wasm=TEST_WASM)
    report["automaticPurchases"] = report.pop("subnetStaking")
    with args.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")


if __name__ == "__main__":
    main()
