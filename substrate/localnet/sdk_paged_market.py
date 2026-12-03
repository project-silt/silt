"""Rehearse v22 admission, FIFO, deep custody and cancellation against disk-backed Silt peers."""
import argparse
import json
from pathlib import Path
import tempfile

from sdk_market_capacity import ASSET, LOT, PRICE, exercise, paid
from sdk_wallet import Chain, local, require


def receipt(tx):
    require(tx["finalized"] and tx["receipt"]["error"] is None, "market transaction did not finalize successfully")
    return {"height": tx["height"], "block": tx["block"], "transaction": tx["tx_id"]}


def pages(chain, block, side):
    cursor = None
    orders = []
    while True:
        page = chain.query({"BookPage": {"asset": ASSET, "side": side, "after": cursor, "limit": 64}}, block)
        require(len(page["orders"]) <= 64, "unbounded market RPC page")
        orders.extend(page["orders"])
        cursor = page["next"]
        if cursor is None:
            require(len(orders) == page["total"], "incomplete paged book")
            return orders
        require(len(page["orders"]) == 64 and cursor == [orders[-1]["price"], orders[-1]["id"]]
                and len(orders) <= 1100, "invalid cursor in the 1,026-order fixture")


def check_priority(chain, case):
    tx = case["priority"]
    bids = pages(chain, tx["block"], "Buy")
    require([o["id"] for o in bids] == [1025, 1026, *range(1, 1025)], "old orders were lost or reprioritized")
    require(all(o["owner"] == (case["newBuyer"] if o["id"] == 1025 else case["maker"])
                and o["price"] == (PRICE+1 if o["id"] >= 1025 else PRICE) and o["remaining"] == LOT for o in bids),
            "incorrect owner, price or order quantity")
    require(not pages(chain, tx["block"], "Sell"), "unexpected asks")
    reserved = chain.query("Supply", tx["block"])["bids"]
    require(reserved == case["previousEscrow"] + 1024 * PRICE + 2 * (PRICE+1), "wrong bid collateral at admission")
    own = chain.query({"OwnOrdersPage": {"asset": ASSET, "account": case["maker"], "after": 1023, "limit": 2}}, tx["block"])
    require([order["id"] for _, order in own["orders"]] == [1024, 1026], "maker cannot locate its deep orders")


def market_storage(chain, block):
    # This fixture is the first pair on the chain. Count raw keys and encoded values,
    # excluding trie overhead, history and stores shared with non-market activity.
    prefixes = local("silt-custody", "prefixes")
    result = {}
    for name in ("Books", "BookState", "OrderPages", "ById", "ByOwner"):
        prefix = prefixes["SiltMarket." + name]
        cursor, keys_seen, key_bytes, value_bytes = None, 0, 0, 0
        while True:
            keys = chain.call("state_getKeysPaged", prefix, 64, cursor, block)
            require(len(keys) <= 64 and keys == sorted(set(keys)) and all(
                k.startswith(prefix) and (cursor is None or cursor < k) for k in keys), "invalid storage cursor")
            if not keys:
                break
            changes = chain.call("state_queryStorageAt", keys, block)
            require(len(changes) == 1 and changes[0]["block"] == block, "market storage height changed")
            values = dict(changes[0]["changes"])
            require(set(values) == set(keys) and None not in values.values(), "missing market storage")
            key_bytes += sum((len(k)-2)//2 for k in keys)
            value_bytes += sum((len(v)-2)//2 for v in values.values())
            keys_seen += len(keys)
            cursor = keys[-1]
        result[name] = {"records": keys_seen, "keyBytes": key_bytes, "valueBytes": value_bytes}
    require(result["ById"]["records"] == result["ByOwner"]["records"] == 1026, "index size mismatch")
    return result


def verify(chain, case):
    require(chain.call("state_getRuntimeVersion", case["priority"]["block"])["specVersion"] == 22, "wrong runtime")
    for label in ("before", "better", "priority", "fill", "cancel"):
        tx = case[label]
        require(chain.call("chain_getBlockHash", tx["height"]) == tx["block"], "observer disagrees at " + label)
    check_priority(chain, case)
    filled = pages(chain, case["fill"]["block"], "Buy")
    require([o["id"] for o in filled] == [1026, *range(1, 1025)], "wrong same-price maker filled first")
    final = pages(chain, case["cancel"]["block"], "Buy")
    require([o["id"] for o in final] == [1026, *range(1, 1024)], "deep cancellation affected another order")
    buyer = chain.query({"Holding": {"asset": ASSET, "account": case["newBuyer"]}}, case["cancel"]["block"])
    require(buyer["balance"] == LOT and chain.query("Supply", case["cancel"]["block"])["bids"]
            == case["previousEscrow"] + PRICE*1023 + PRICE+1, "final alpha or native custody mismatch")
    return {"firstMakerAtNewPrice": 1025, "preservedOldOrders": 1024,
            "simultaneousBids": 1026, "pageSize": 64, "verifiedCheckpoints": 5,
            "buyerAlphaGrains": buyer["balance"], "finalBidCollateralGrains": 1023*PRICE + PRICE+1}


def run(chain, owner):
    seeded = exercise(chain, owner, 1024)
    require(seeded["runtime"] == 22, "paged market requires v22")
    result = {"maker": seeded["maker"], "previousEscrow": seeded["previousEscrow"], "genesis": chain.genesis,
              "cadenceWhilePlacing": seeded["cadence"], "seedTransactionsSha256": seeded["transactionIdsSha256"],
              "before": {"height": seeded["height"], "block": seeded["block"]}}
    def market(key, op, **data):
        return receipt(chain.send(key, paid("Market", op, {"asset": ASSET, **data})))
    def fund(key):
        account = list(bytes.fromhex(local(chain.wallet, "keygen", key)["account"]))
        receipt(chain.send(owner, {"Transfer": {"to": account, "amount": 8_000_000}}))
        return account
    with tempfile.TemporaryDirectory(prefix="silt-paged-orders-") as tmp:
        buyer_key, miner_key = Path(tmp)/"buyer.key", Path(tmp)/"miner.key"
        result["newBuyer"], miner = fund(buyer_key), fund(miner_key)
        result["better"] = market(buyer_key, "Place", side="Buy", quantity=LOT, price=PRICE+1)
        result["priority"] = market(owner, "Place", side="Buy", quantity=LOT, price=PRICE+1)
        check_priority(chain, result)
        receipt(chain.send(owner, paid("Subnet", "Open", {"id": ASSET, "version": 1, "worker": miner,
            "deadline": chain.head()[0]+32, "assignment": {"Dot": {"left": [2], "right": [3]}},
            "bounty": 0, "fee_per_vote": 0})))
        receipt(chain.send(miner_key, paid("Subnet", "Submit", {"id": ASSET, "task": 1, "output": {"Integer": 6}})))
        result["fill"] = market(miner_key, "Immediate", side="Sell", quantity=LOT, price=PRICE+1, min_fill=LOT)
        result["cancel"] = market(owner, "Cancel", id=1024)
    result["marketStorageAtPeak"] = market_storage(chain, result["priority"]["block"])
    result["verified"] = verify(chain, result)
    return result


if __name__ == "__main__":
    import sys
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--rpc", required=True)
    p.add_argument("--genesis", required=True)
    p.add_argument("--maker-key", type=Path)
    args = p.parse_args()
    chain = Chain("silt-wallet", args.rpc, args.genesis)
    if args.maker_key:
        output = run(chain, args.maker_key)
    else:
        from wallet_paged_capture import capture_wallet_pages
        case = json.load(sys.stdin)
        output = {"verified": verify(chain, case), "wallet": capture_wallet_pages(chain, case)}
    print(json.dumps(output))
