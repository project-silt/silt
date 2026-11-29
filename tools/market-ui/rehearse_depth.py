"""Place funded orders on the disposable Silt SDK rehearsal and check a two-level fill."""
import argparse
import json
import sys
import time
from pathlib import Path

from sdk_market import NativeMarkets, levels
from sdk_wallet import Chain, local, require
from sdk_custody import finalized_ancestor


MARKETS = (("VEC", 1000), ("SCI", 2000))
LOT = 1000
SIZES = (1_000_000, 3_000_000, 2_000_000)
BUY_SIZE = 2_000_000


def holding(chain, actor, symbol, block):
    query = {"Holding": {"asset": list(symbol.encode()), "account": actor}}
    return chain.query(query, block)["balance"]


def sides(chain, symbol, block):
    asset = {"asset": list(symbol.encode())}
    lot = chain.query({"Subnet": asset}, block)["subnet"]["lot_size"]
    require(lot == LOT, "unexpected market lot size")
    book = chain.query({"Book": asset}, block)
    return levels(book["bids"], lot, True), levels(book["asks"], lot, False)


def expected_depth(base):
    bids, asks = [], []
    for index, quantity in enumerate(SIZES, 1):
        gap = index * 20
        bids.append({"price": base - gap, "remaining": quantity})
        asks.append({"price": base + gap, "remaining": quantity})
    return levels(bids, LOT, True), levels(asks, LOT, False)


def exercise(chain, owner_key, keys_dir):
    view = NativeMarkets(chain)
    start = view.state()
    require({m["symbol"] for m in start["markets"]} == {"SCI", "VEC"} and
            all(m["lotSize"] == "0.000001" and not m["bids"] and not m["asks"]
                for m in start["markets"]), "expected the two empty post-workload markets")

    workers = [keys_dir / name for name in ("worker1.key", "worker2.key")]
    addresses = {key: local(chain.wallet, "address", key) for key in [owner_key, *workers]}

    def send(key, call):
        start_time = time.monotonic()
        record = chain.send(key, {"Paid": {"fee": "Native", "call": call}})
        elapsed = round(time.monotonic() - start_time, 3)
        require(record["finalized"] and record["receipt"]["error"] is None, "order action failed")
        result = {k: record[k] for k in ("height", "block", "extrinsic_hash", "tx_id")}
        result["walletToFinalSeconds"] = elapsed
        return result

    def place(key, symbol, side, quantity, price):
        order = {"asset": list(symbol.encode()), "side": side, "quantity": quantity, "price": price}
        return send(key, {"Market": {"Place": order}})

    for key in workers:
        send(owner_key, {"Transfer": {"to": list(bytes.fromhex(addresses[key]["account"])),
                                     "amount": 60_000_000}})
    placements = []
    for symbol, base in MARKETS:
        for index, quantity in enumerate(SIZES):
            distance = (index + 1) * 20
            placements.append(place(workers[index % 2], symbol, "Buy", quantity, base - distance))
            placements.append(place(workers[(index + 1) % 2], symbol, "Sell", quantity, base + distance))

    funded = view.state()
    for market in funded["markets"]:
        require((market["bids"], market["asks"]) == expected_depth(dict(MARKETS)[market["symbol"]]),
                "unexpected funded book depth")
    owner = list(bytes.fromhex(addresses[owner_key]["account"]))
    before = holding(chain, owner, "VEC", funded["finalizedHash"])
    purchase = place(owner_key, "VEC", "Buy", BUY_SIZE, 1040)
    _, remaining = sides(chain, "VEC", purchase["block"])
    require([r["price"] for r in remaining] == ["1.04", "1.06"] and
            [r["quantity"] for r in remaining] == ["0.002", "0.002"],
            "expected the first ask filled and the second ask partially filled")
    require(holding(chain, owner, "VEC", purchase["block"]) - before == BUY_SIZE,
            "buyer did not receive exactly 0.002 VEC")
    funded["network"] = "Recorded localnet"
    funded["evidence"] = {
        "genesis": chain.genesis,
        "scope": "Five-node local Docker SDK rehearsal with disposable funds. Depth immediately before the crossing order.",
        "makers": [addresses[key]["address"] for key in workers],
        "restingPlacements": placements, "buyThenFinalized": purchase,
        "submitterFlowSeconds": purchase["walletToFinalSeconds"],
        "elapsedIncludes": "local preflight, signing, submission and observed finalized receipt",
        "baseAsset": "VEC", "receivedGrains": BUY_SIZE, "remainingAsks": remaining,
    }
    return funded


def verify_snapshot(chain, report):
    evidence = report["evidence"]
    require(evidence["genesis"] == chain.genesis, "observer follows a different genesis")
    purchase = evidence["buyThenFinalized"]
    height, funded, header = finalized_ancestor(chain.endpoint, report["finalizedHeight"])
    end, crossed, crossed_header = finalized_ancestor(chain.endpoint, purchase["height"])
    require(funded == report["finalizedHash"] and crossed == purchase["block"] and height < end,
            "observer disagrees on the funded or crossing checkpoint")
    require(len(evidence["restingPlacements"]) == 12 and len(set(evidence["makers"])) == 2,
            "incomplete maker order receipts")
    require([m["symbol"] for m in report["markets"]] == ["SCI", "VEC"],
            "incomplete funded market inventory")
    for market in report["markets"]:
        symbol = market["symbol"]
        bids, asks = sides(chain, symbol, funded)
        require((bids, asks) == (market["bids"], market["asks"]) == expected_depth(dict(MARKETS)[symbol]),
                "observer disagrees with recorded funded depth")
        after_bids, after_asks = sides(chain, symbol, crossed)
        require(after_bids == bids and after_asks == (evidence["remainingAsks"] if symbol == "VEC" else asks),
                "observer disagrees with the recorded two-level fill")
    receipt = chain.query({"Receipt": {"tx": list(bytes.fromhex(purchase["tx_id"]))}}, crossed)
    require(receipt and receipt["error"] is None, "buyer transaction absent or unsuccessful on observer")
    buyer = receipt["account"]
    require(holding(chain, buyer, "VEC", crossed) - holding(chain, buyer, "VEC", funded)
            == evidence["receivedGrains"] == BUY_SIZE, "observer disagrees on buyer's token credit")
    return {"fundedHash": funded, "fundedStateRoot": header["stateRoot"], "crossingHash": crossed,
            "crossingStateRoot": crossed_header["stateRoot"], "receivedGrains": BUY_SIZE}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--genesis", required=True)
    parser.add_argument("--rpc", default="http://127.0.0.1:9944")
    parser.add_argument("--wallet", default="silt-wallet")
    parser.add_argument("--owner-key", type=Path, default=Path("/silt/operator.key"))
    parser.add_argument("--keys-dir", type=Path, default=Path("/silt/holders"))
    parser.add_argument("--verify-stdin", action="store_true", help="independently read finalized depth; no keys required")
    args = parser.parse_args()
    chain = Chain(args.wallet, args.rpc, args.genesis)
    result = verify_snapshot(chain, json.load(sys.stdin)) if args.verify_stdin else exercise(chain, args.owner_key, args.keys_dir)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
