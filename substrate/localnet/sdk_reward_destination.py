"""Exercise native reward destinations and an alpha order on an isolated Docker node."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def exercise(endpoint, genesis, clients):
    sys.path.insert(0, str(clients))
    from sdk_wallet import Chain, require
    chain = Chain("silt-wallet", endpoint, genesis)
    actor = lambda identity: list(bytes.fromhex(identity["account"]))
    keys = Path("/wallets/accounts")
    prefix = [sys.executable, str(clients / "siltcli"), "--rpc", endpoint, "--genesis", genesis,
              "--home", str(keys.parent), "--json"]

    def cli(role, *args):
        return json.loads(subprocess.check_output([*prefix, "--account", role, *args], text=True, timeout=120))

    def balance(who, block):
        account = chain.query({"Account": {"account": actor(who)}}, block)
        nominated = (account["stake"]["nomination"] or (0, []))[0]
        return account["free"], nominated

    def wait_for(check, description):
        deadline = time.monotonic() + 130
        while time.monotonic() < deadline:
            result = check()
            if result is not None:
                return result
            time.sleep(0.4)
        raise RuntimeError("timed out waiting for " + description)

    def check_reward(who, destination, after):
        height, block = chain.head()
        if height <= after:
            return None
        previous = chain.call("chain_getHeader", block)["parentHash"]
        free, nomination = balance(who, previous)
        new_free, new_nomination = balance(who, block)
        raw = chain.call("state_call", "SiltApi_staking_reward", "0x" + who["account"], block)
        amount = int.from_bytes(bytes.fromhex(raw[2:]), "little")
        if amount == 0:
            return None
        expected = (amount, 0) if destination == "Free" else (0, amount)
        require((new_free-free, new_nomination-nomination) == expected, "staking credit differs from finalized balances")
        return dict(height=height, hash=block, earnedGrains=amount,
                    freeIncrease=new_free-free, stakeIncrease=new_nomination-nomination)

    def paid(role, call):
        result = chain.send(keys / role / "wallet.key", {"Paid": {"fee": "Native", "call": call}})
        require(result["receipt"]["error"] is None and result["finalized"], "transaction failed")
        return result

    def position(who, block):
        return chain.query({"StakePayee": {"account": actor(who)}}, block)

    operator = cli("operator", "wallet", "show")
    backer = cli("backer", "wallet", "create", "--unencrypted")
    version = chain.call("state_getRuntimeVersion", chain.head()[1])["specVersion"]
    require(version in (33, 34), "expected the released control or reward-destination candidate")
    cli("operator", "transfer", "0.5", "--to-account", "backer")
    compounded = None
    if version == 34:
        require(position(backer, chain.head()[1]) == "Free", "a fresh wallet should receive free rewards")
        nomination = cli("backer", "nominate", "0.1", operator["address"], "--reward-destination", "staked")
        require(position(backer, nomination["block"]) == "Staked"
                and balance(backer, nomination["block"])[1] == 100_000_000, "nomination and payee failed to apply together")
        compounded = wait_for(lambda: check_reward(backer, "Staked", nomination["height"]), "compounded reward")
        liquid = cli("backer", "stake", "set-payee", "free")
        require(position(backer, liquid["block"]) == "Free", "failed to change reward destination")
    else:
        nomination = liquid = cli("backer", "nominate", "0.1", operator["address"])
    free_credit = wait_for(lambda: check_reward(backer, "Free", liquid["height"]), "spendable reward")
    exit_receipt = cli("backer", "unstake", "0.02")
    require(exit_receipt["immediate"] and exit_receipt["receipt"]["error"] is None, "partial exit did not settle")
    parent = chain.call("chain_getHeader", exit_receipt["block"])["parentHash"]
    require(balance(backer, parent)[1] - balance(backer, exit_receipt["block"])[1] == 20_000_000,
            "partial unstake released the wrong principal")

    asset = list(b"GAMMA")
    subnet = cli("operator", "subnet", "create", "GAMMA", "--mode", "Null", "--tempo", "8",
                 "--lot-grains", "1000", "--max-burn", "1")
    def holding(who, at):
        return chain.query({"Holding": {"asset": asset, "account": actor(who)}}, at)["balance"]
    cli("operator", "subnet", "enroll", "GAMMA")
    cli("operator", "subnet", "commission", "GAMMA", "5")
    wait_for(lambda: True if holding(operator, chain.head()[1]) >= 10_000_000 else None, "spendable GAMMA owner rewards")
    ask = paid("operator", {"Market": {"PassiveSell": {"asset": asset, "quantity": 10_000_000, "price": 100}}})
    purchase = paid("backer", {"Market": {"Immediate": {"asset": asset, "side": "Buy",
                    "quantity": 10_000_000, "price": 100, "min_fill": 10_000_000}}})
    before = chain.call("chain_getHeader", purchase["block"])["parentHash"]
    received = holding(backer, purchase["block"]) - holding(backer, before)
    require(received == 10_000_000, "buyer did not receive the exact amount of GAMMA")
    reward = chain.call("state_call", "SiltApi_staking_reward", "0x" + backer["account"], purchase["block"])
    reward = int.from_bytes(bytes.fromhex(reward[2:]), "little")
    trade_cost = balance(backer, before)[0] + reward - balance(backer, purchase["block"])[0] - purchase["receipt"]["fee"]
    require(trade_cost == 1_000_000, "buyer paid the wrong SILT consideration")
    bid = paid("operator", {"Market": {"PassiveBuy": {"asset": asset, "quantity": 10_000_000, "price": 90}}})
    quote = paid("operator", {"Market": {"PassiveSell": {"asset": asset, "quantity": 10_000_000, "price": 100}}})
    return dict(bidBlock=bid["height"], askRefreshBlock=quote["height"], genesis=genesis,spec=chain.call("state_getRuntimeVersion", chain.head()[1])["specVersion"],
                nominationBlock=nomination["height"], compounded=compounded, freeCredit=free_credit,
                unstakedGrains=20_000_000, unstakeBlock=exit_receipt["height"], subnetBlock=subnet["height"],
                askBlock=ask["height"], tradeBlock=purchase["height"], boughtGammaGrains=received, paidSiltGrains=trade_cost)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-runtime-payee:upgrade")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--ready-file", type=Path, help="publish fixture coordinates and allow 120 seconds for a browser smoke test")
    parser.add_argument("--inside", nargs=2, metavar=("RPC","GENESIS"), help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.inside:
        print(json.dumps(exercise(*args.inside, Path("/client")), indent=2))
        return
    if args.ready_file and args.ready_file.exists():
        raise ValueError("choose a new ready file for this rehearsal")
    from sdk_graded_work import ROOT, practice_node
    with tempfile.TemporaryDirectory(prefix="silt-payee-") as temp:
        home = Path(temp).resolve()
        with practice_node(home, args.image, ROOT / ".runs/siltcli/bin/silt-wallet") as (chain, _, meta):
            name = "silt-personal-" + hashlib.sha256(os.fsencode(home)).hexdigest()[:12]
            run = ["docker", "run", "--rm", "--network", "container:" + name,
                   "-v", f"{home}/wallets:/wallets", "-v", f"{ROOT}/substrate/clients:/client:ro",
                   "-v", f"{Path(__file__).resolve()}:/rehearse.py:ro", meta["image"], "python3",
                   "/rehearse.py", "--inside", chain.endpoint, chain.genesis]
            result = json.loads(subprocess.check_output(run, text=True, timeout=410))
            if result["spec"] == 34:
                browser = Path(__file__).with_name("reward_destination_browser.mjs")
                result["walletSignatures"] = json.loads(subprocess.check_output(
                    ["node", str(browser), chain.endpoint, chain.genesis, str(home)], text=True, timeout=120))
            if args.ready_file:
                args.ready_file.write_text(json.dumps(dict(endpoint=chain.endpoint, genesis=chain.genesis,
                                                         fixtureHome=str(home), balances=result)))
                deadline = time.monotonic() + 120
                while args.ready_file.exists() and time.monotonic() < deadline:
                    time.sleep(1)
    print(json.dumps(result, indent=2))
    if args.output:
        args.output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
