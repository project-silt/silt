"""Run a disposable Docker chain for the full Talisman wallet browser test."""
import argparse
from contextlib import redirect_stdout
import json
import os
from pathlib import Path
import sys
import tempfile

from sdk_graded_work import practice_node, wait_for
from sdk_wallet import local
from sdk_wallet_fork import ASSET, prepare_market


def respond(message):
    print(json.dumps(message), file=sys.__stdout__, flush=True)


def run(chain, home):
    recipient = local(chain.wallet, "keygen", home / "recipient.key")
    prepare_market(chain, home)
    owner = chain.query({"Subnet": {"asset": ASSET}})["subnet"]["owner"]
    key = home / "wallets/accounts/operator/wallet.key"
    version = chain.call("state_getRuntimeVersion", chain.head()[1])
    respond({"genesis": chain.genesis, "endpoint": chain.endpoint, "recipient": recipient["address"],
             "specName": version["specName"], "specVersion": version["specVersion"]})
    for line in sys.stdin:
        request = json.loads(line)
        if request["op"] == "close":
            return
        actor = chain.account(request["address"])
        if request["op"] == "fund":
            chain.send(key, {"Transfer": {"to": actor, "amount": 100_000_000}})
        elif request["op"] == "alpha":
            wait_for(lambda: chain.query({"Holding": {"asset": ASSET, "account": owner}})["balance"],
                     lambda balance: balance >= 100_000_001, "first spendable GAMMA owner rewards")
            chain.send(key, {"Paid": {"fee": "Native", "call": {"Subnet": {
                "Transfer": {"id": ASSET, "to": actor, "amount": 100_000_001}}}}})
        elif request["op"] == "bid":
            chain.send(key, {"Paid": {"fee": "Native", "call": {"Market": {"Place": {
                "asset": ASSET, "side": "Buy", "quantity": 10_000_000, "price": 100}}}}})
        elif request["op"] == "ask":
            chain.send(key, {"Paid": {"fee": "Native", "call": {"Market": {"Place": {
                "asset": ASSET, "side": "Sell", "quantity": 20_000_000, "price": 200}}}}})
        elif request["op"] not in ("balance", "portfolio"):
            raise ValueError("Unknown fixture step")
        height, block = chain.head()
        account = chain.query({"Account": {"account": actor}}, block)
        alpha = chain.query({"Holding": {"account": actor, "asset": ASSET}}, block)
        result = dict(height=height, block=block, free=account["free"], nonce=account["nonce"], alpha=alpha["balance"])
        if request["op"] == "portfolio":
            position = chain.query({"SubnetPosition": {"asset": ASSET, "holder": actor, "validator": owner}}, block)
            orders = chain.query({"OwnOrdersPage": {"asset": ASSET, "account": actor, "after": None, "limit": 16}}, block)
            plan = chain.query({"RewardBuyPlan": {"account": actor}}, block)
            nomination = account["stake"]["nomination"]
            result.update(alphaStake=position["stake"], alphaDeposited=int(position["deposited"]),
                          alphaWithdrawn=int(position["withdrawn"]), nominated=nomination[0] if nomination else 0,
                          openOrders=len(orders["orders"]), planBps=plan["bps"] if plan else 0)
        respond(result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wallet", required=True, type=Path)
    args = parser.parse_args()
    with redirect_stdout(sys.stderr), tempfile.TemporaryDirectory(prefix="silt-wxt-node-") as folder:
        home = Path(folder).resolve() / "node"
        with practice_node(home, os.environ.get("SILT_WALLET_TEST_IMAGE", "silt:launch-operator"), args.wallet.resolve()) as (chain, _, _meta):
            run(chain, home)
