"""Exercise the packaged subnet staking and epoch clients on five local Docker nodes."""
import argparse
import json
import tempfile
from pathlib import Path
from types import SimpleNamespace

from sdk_cli_nominator import observed_receipt
from sdk_cli_rehearsal import run
from sdk_docker import CLIENTS, REWARD, common_hash, require, wait


def account(node):
    return list(bytes.fromhex(node.account))


def run_mode(operators, observer, mode):
    head = lambda: observer.rpc("chain_getFinalizedHead")
    version = observer.rpc("state_getRuntimeVersion", head())
    require(version["specName"] == "silt-sdk" and version["specVersion"] in (11, 12, 13, 14),
            "expected subnet staking on SDK v11 through v14 at the finalized head")
    initial = head()
    owner, leader, worker, holder = sorted(
        operators, key=lambda n: (-observer.query({"Account": {"account": account(n)}}, initial)["free"], n.account))
    ticker = "SN" + mode.upper()
    asset = list(ticker.encode("ascii"))
    tempo = 8
    receipts = {}

    def signed(label, node, send):
        # A different due subnet can occupy the automatic settlement slot. If this subnet
        # has a completed epoch, it must settle before a stake/score mutation can apply.
        for attempt in range(3):
            try:
                result = send()
                break
            except RuntimeError as error:
                if attempt == 2 or "settle the completed subnet epoch first" not in str(error):
                    raise
        receipts[label] = observed_receipt(observer, result, node.account)
        return receipts[label]

    def cli(label, node, *args):
        return signed(label, node, lambda: node.cli("subnet", *args, timeout=180))

    def economic(label, node, call):
        action = {"Paid": {"fee": "Native", "call": call}}
        return signed(label, node, lambda: json.loads(node.inside(
            "python3", CLIENTS + "/sdk_wallet.py", "--genesis", node.genesis, "send",
            "/silt/cli/accounts/operator/wallet.key", "/dev/stdin", stdin=json.dumps(action), timeout=180)))

    def subnet_tx(label, node, name, **fields):
        return economic(label, node, {"Subnet": {name: dict(id=asset, **fields)}})

    def query(which, block, **fields):
        return observer.query({which: dict(asset=asset, **fields)}, block)

    def stake(node, block):
        return query("SubnetPosition", block, holder=account(holder), validator=account(node))

    def free_tokens(node, block):
        return query("Holding", block, account=account(node))["balance"]

    def validator(node, block):
        page = query("SubnetValidators", block, after=None, limit=32)
        return next((r, rate) for (who, r), rate in zip(page["entries"], page["epoch_takes"])
                    if who == account(node))

    def issued(block):
        return query("Subnet", block)["subnet"]["issued"]

    def verify_empty(block):
        book = query("Book", block)
        require(not book["bids"] and not book["asks"], "isolated subnet has a funded order")

    def stake_funded_fee():
        # The only funds this extra signer receives are subnet tokens. A one-use grant
        # covers its initial stake. Its eventual withdrawal has to pay its own fee.
        def client(*args):
            return json.loads(owner.inside(*owner.cli_args(home="/silt/subnet-fee-holder"), *args, timeout=180))

        fresh = SimpleNamespace(**{k: v for k, v in client("wallet", "create", *owner.disposable_wallet_args(owner.cli_args()[0])).items() if k in ("account", "address")})
        who = account(fresh)
        position = lambda block: query("SubnetPosition", block, holder=who, validator=account(owner))
        native = lambda block: observer.query({"Account": {"account": who}}, block)["free"]
        initial = head()
        require(native(initial) == free_tokens(fresh, initial) == position(initial)["stake"] == 0,
                "expected a fresh staking wallet")
        quantity = 20_000_000
        # The owner serves as a delegate here without registering a scoring UID. This
        # keeps these shares at a known price throughout the fee-accounting drill.
        cli("enable fresh holder delegate", owner, "commission", ticker, "10")
        transfer = subnet_tx("send fresh holder subnet tokens", holder, "Transfer", to=who, amount=quantity)
        terms = {"Delegation": {"Stake": {"asset": asset, "validator": account(owner), "amount": quantity}}}
        digest = json.loads(owner.inside("silt-wallet", "hash-call", stdin=json.dumps(terms)))
        economic("grant initial stake fee", owner, {"Grant": {"worker": who, "nonce": 0,
                 "call_hash": list(bytes.fromhex(digest.removeprefix("0x"))), "expires": transfer["height"] + 50}})
        locked = signed("stake from fresh wallet", fresh, lambda: client(
            "subnet", "stake", ticker, owner.address, "0.02", "--fee-grant", owner.address))
        require(native(locked["block"]) == free_tokens(fresh, locked["block"]) == 0 and
                position(locked["block"])["stake"] == quantity, "wallet needs to hold only delegated tokens")
        fee = observer.query("Supply", locked["block"])["fee"]
        require(0 < fee < quantity, "stake does not cover the transaction fee")
        # Each market lot is one subnet grain. A funded bid at one SILT grain
        # per lot has an exact, change-free fee conversion.
        economic("place fee bid", holder, {"Market": {"Place": {"asset": asset, "side": "Buy",
                                                                "quantity": fee, "price": 1}}})
        max_fee = f"{fee // 10**9}.{fee % 10**9:09d}"
        wallet_quote = {}

        def withdraw():
            result = client("subnet", "withdraw", ticker, owner.address, "all", "--fee-from-stake",
                            "--min-fee-price", "1", "--max-fee-tokens", max_fee)
            wallet_quote.update(result["preflight"]["withdrawal_quote"])
            return result

        exit_tx = signed("withdraw using staked tokens for fee", fresh, withdraw)
        block = exit_tx["block"]
        parent = observer.rpc("chain_getHeader", block)["parentHash"]
        prior = position(parent)
        charged = observer.query({"Receipt": {"tx": list(bytes.fromhex(exit_tx["txId"]))}}, block)
        require(wallet_quote["redeemable"] == wallet_quote["gross_redeemed"] == quantity and
                wallet_quote["fee_tokens"] == charged["asset_sold"] and
                wallet_quote["net_received"] == free_tokens(fresh, block), "wallet withdrawal quote disagreed")
        require(prior["stake"] == quantity and native(parent) == free_tokens(fresh, parent) == 0 and
                native(block) == position(block)["stake"] == int(position(block)["shares"]) == 0 and
                charged["asset_sold"] == charged["fee"] == fee and charged["native_change"] == 0 and
                free_tokens(fresh, block) == quantity - fee and
                free_tokens(holder, block) - free_tokens(holder, parent) == fee,
                "withdrawal, bidder proceeds or stake-funded fee did not reconcile")
        verify_empty(block)
        height = exit_tx["height"]
        wait("all five peers finalized stake-funded fee", lambda: all(node.final() >= height for node in peers))
        require(common_hash(peers, height) == block, "peers disagree about stake-funded withdrawal")
        custody = observer.custody(height)
        require(query("StakingCustody", block)["subnet_staked"] == custody["subnets"][ticker]["staked"] and
                issued(block) == custody["subnets"][ticker]["issued"], "stake-funded withdrawal custody mismatch")
        return dict(account=fresh.address, priorStake=quantity, chargedAsset=charged["asset_sold"],
                    nativeChange=charged["native_change"], nativeBefore=0, nativeAfter=0,
                    netReceived=free_tokens(fresh, block), walletQuote=wallet_quote,
                    custody=custody, agreeingPeers=len(peers), block=block)

    config = {"mode": mode, "tempo": tempo, "permits": 2, "activity_cutoff": 500,
              "bonds_moving_average": 0, "kappa": 32_767, "bonds_penalty": 65_535}
    rule = {"admission": "Open", "policy": "Dot", "split": {"miner": 10000, "owner": 0, "reviewers": 0}}
    reg_price = observer.query("Supply", initial)["next_registration"]
    reg = subnet_tx("register", owner, "Register", fixed=False, max_burn=reg_price,
                    lot_size=1, bootstrap_miner=None, rules=rule)
    subnet_tx("assign seed work", owner, "Open", version=1, worker=account(holder), deadline=reg["height"] + 60,
              bounty=0, fee_per_vote=0, assignment={"Dot": {"left": [2], "right": [2]}})
    seed = subnet_tx("earn seed tokens", holder, "Submit", task=1, output={"Integer": 4})
    require(free_tokens(holder, seed["block"]) == REWARD == issued(seed["block"]), "incorrect seed work payout")
    # Both runs publish the same global take. Repeating it on another subnet does not raise it.
    cli("set leader commission", leader, "commission", ticker, "10")
    cli("register second validator", worker, "commission", ticker, "10")
    cli("route worker earnings", worker, "set-destination", ticker, leader.address)
    locked = cli("delegate", holder, "stake", ticker, leader.address, "0.1")
    require(stake(leader, locked["block"])["stake"] == 100_000_000, "incorrect initial delegation")
    verify_empty(locked["block"])

    split = {"miner": 4_100, "reviewers": 4_100, "owner": 1_800}
    subnet_tx("enable epochs", owner, "Edit", version=1,
              rules={"admission": "Open", "policy": {"Epoch": {"config": config}}, "split": split})
    cli("enroll validator", leader, "enroll", ticker)
    enrolled = cli("enroll miner", worker, "enroll", ticker)
    require(query("Holding", enrolled["block"], account=account(worker))["registered_miner"],
            "holder view omitted the enrolled epoch miner")

    def permitted():
        state = query("SubnetEpoch", head())
        return state if any(row and row["account"] == account(leader) and row["permitted"]
                            for row in state["members"]) else None

    state = wait(f"{mode} staking permit", permitted, 200)
    miner_uid = next(i for i, row in enumerate(state["members"]) if row and row["account"] == account(worker))
    scored = cli("score miner", leader, "weights", ticker, f"{miner_uid}=65535")

    def paid_epoch():
        block = head()
        last = query("SubnetEpoch", block)["last"]
        if last and last["through"] > scored["height"]:
            income = {bytes(who).hex(): (mined, dividend) for who, mined, dividend in last["payouts"]}
            if income.get(worker.account, (0, 0))[0] > 0 and income.get(leader.account, (0, 0))[1] > 0:
                return last, block
        return None

    last, settlement = wait(f"{mode} signed scores produce miner income and validator dividends", paid_epoch, 230)
    # Identify the actual payout block even if this reader first saw it a few blocks later.
    while True:
        parent = observer.rpc("chain_getHeader", settlement)["parentHash"]
        prior = query("SubnetEpoch", parent)["last"]
        if not prior or prior["through"] != last["through"]:
            break
        settlement = parent
    scheduled = tempo * REWARD
    require(last["issued"] == last["scheduled"] == scheduled and
            last["owner_reward"] + sum(m + v for _, m, v in last["payouts"]) == scheduled and
            issued(settlement) - issued(parent) == scheduled, "epoch subsidy or participant sum differs")
    gross = next(d for who, _, d in last["payouts"] if who == account(leader))
    before_pool, take = validator(leader, parent)
    after_pool, _ = validator(leader, settlement)
    commission = after_pool["commission_earned"] - before_pool["commission_earned"]
    require(take == 6553 and commission == (gross * ((take << 32) // 65_535)) >> 32
            and commission > 0, "validator commission mismatch")
    previous, rewarded = stake(leader, parent), stake(leader, settlement)
    require(int(rewarded["earned"]) > int(previous["earned"]) and
            int(rewarded["shares"]) == int(previous["shares"]), "holder earnings did not grow on unchanged shares")

    planned = cli("configure reward buy", holder, "set-buy-plan", ticker, "10", "--max-price", "2",
                  "--max-spend", "0.05")
    plan = observer.query({"RewardBuyPlan": {"account": account(holder)}}, planned["block"])
    require(plan and 0 < plan["pending"] <= 50_000_000, "personal PoS payout was not reserved")
    custody = observer.custody(planned["height"])
    require(custody["custody"]["reward_purchases"] == plan["pending"] and
            custody["subnets"][ticker]["staked"] > 0, "independent custody reconciliation disagreed")
    cancelled = cli("cancel reward buy", holder, "cancel-buy-plan")
    require(observer.query({"RewardBuyPlan": {"account": account(holder)}}, cancelled["block"]) is None,
            "cancelled plan persisted")

    switched = cli("switch validator", holder, "switch", ticker, leader.address, worker.address, "all")
    require(int(stake(leader, switched["block"])["shares"]) == 0 and stake(worker, switched["block"])["stake"] > 0,
            "subnet stake did not move")
    withdrawn = cli("withdraw on empty book", holder, "withdraw", ticker, worker.address, "all")
    block = withdrawn["block"]
    parent = observer.rpc("chain_getHeader", block)["parentHash"]
    released = free_tokens(holder, block) - free_tokens(holder, parent)
    require(released >= stake(worker, parent)["stake"] > 0 and int(stake(worker, block)["shares"]) == 0,
            "redemption failed to release the holder's tokens")
    verify_empty(block)
    peers = [*operators, observer]
    wait("all five peers finalized redemption", lambda: all(n.final() >= withdrawn["height"] for n in peers))
    require(common_hash(peers, withdrawn["height"]) == block, "peers disagree on redemption")
    after = observer.custody(withdrawn["height"])
    require(after["custody"]["reward_purchases"] == 0 and after["subnets"][ticker]["issued"] == issued(block),
            "final independent custody disagreed")
    holder_view = query("StakingCustody", block)
    require(holder_view["subnet_staked"] == after["subnets"][ticker]["staked"] and
            holder_view["silt_reserved_for_purchases"] == after["custody"]["reward_purchases"],
            "holder staking custody totals differ from independent record scans")
    print(f"{mode}: five peers agreed on epoch income, delegation, switch and empty-book redemption.", flush=True)
    extra = {"stakeFundedFee": stake_funded_fee()} if mode == "Null" else {}
    return dict(ticker=ticker, transactions=receipts, epoch=last, settlementBlock=settlement,
                validatorGross=gross, commission=commission, positionBefore=previous, positionAfter=rewarded,
                rewardPurchasePlan=plan, pendingCustody=custody, redeemed=released, finalCustody=after,
                finalHolderCustody=holder_view, enrolledMinerRecognized=True,
                agreeingPeers=len(peers), block=block, stateRoot=observer.rpc("chain_getHeader", block)["stateRoot"], **extra)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True, help="locally built and packaged Silt SDK v11 image")
    parser.add_argument("--output", type=Path, required=True, help="fresh local receipt path")
    parser.add_argument("--mode", choices=["Null", "Yuma", "both"], default="both")
    args = parser.parse_args()
    require(not args.output.exists(), "choose a fresh evidence file")
    modes = ["Null", "Yuma"] if args.mode == "both" else [args.mode]
    with tempfile.TemporaryDirectory(prefix="silt-subnet-staking-") as tmp:
        report = run(args.image, Path(tmp), True, False, False,
                     after_handoff=lambda ops, obs: {m: run_mode(ops, obs, m) for m in modes})
    with args.output.open("x") as output:
        json.dump(report, output, indent=2)
        output.write("\n")


if __name__ == "__main__":
    main()
